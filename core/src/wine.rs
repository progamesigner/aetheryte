use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::runtime::{self, MacArch, Reports, VerifyError};

const RELEASE_BASE: &str = "https://github.com/PlusoneChiang/ffxiv-wine/releases/download";
const RUNTIME_MARKER: &str = ".aetheryte-runtime";
const PREFIX_MARKER: &str = ".aetheryte-prefix";
const MIN_ARM64EC_MACOS: u32 = 27;

const GAME_APP_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleExecutable</key>
	<string>wine</string>
	<key>CFBundleIdentifier</key>
	<string>com.progamesigner.Aetheryte.game</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>FINAL FANTASY XIV</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>1.0</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>GCSupportsGameMode</key>
	<true/>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.games</string>
	<key>LSSupportsGameMode</key>
	<true/>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
"#;

/// A pinned Wine build; `sha256` and `size` come from the GitHub release metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineBuild {
    pub tag: &'static str,
    pub archive: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub windows_dir: &'static str,
}

const X86_64_BUILD: WineBuild = WineBuild {
    tag: "v2026.12.27-1",
    archive: "ffxiv-wine-12.0-rc3-x86_64-v2026.12.27-1.tar.xz",
    sha256: "bddb3081a5ca81aa46a2de48a57288c7e3deec7814fd0bcbfae9b8c6411a7366",
    size: 97_652_328,
    windows_dir: "lib/wine/x86_64-windows",
};

const ARM64EC_BUILD: WineBuild = WineBuild {
    tag: "v2026.12.27-1",
    archive: "ffxiv-wine-12.0-rc3-ARM64EC-v2026.12.27-1.tar.xz",
    sha256: "8454dedec3a81e72726493c8831dfc49a48114466c7f7d2ef60159e8382e2536",
    size: 83_521_320,
    windows_dir: "lib/wine/aarch64-windows",
};

impl WineBuild {
    pub fn for_arch(arch: MacArch) -> &'static WineBuild {
        match arch {
            MacArch::X86_64Rosetta => &X86_64_BUILD,
            MacArch::Arm64Fex => &ARM64EC_BUILD,
        }
    }

    fn has_runtime_files(&self, root: &Path) -> bool {
        root.join("bin/wine").is_file() && root.join(self.windows_dir).join("ntdll.dll").is_file()
    }

    pub fn url(&self) -> String {
        format!("{RELEASE_BASE}/{}/{}", self.tag, self.archive)
    }
}

/// Where one installation keeps its runtime and prefix under the app data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineLayout {
    pub root: PathBuf,
    pub prefix: PathBuf,
    staging: PathBuf,
}

impl WineLayout {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("wine"),
            prefix: data_dir.join("wineprefix"),
            staging: data_dir.join(".staging"),
        }
    }

    pub fn runtime_ready(&self, build: &WineBuild) -> bool {
        build.has_runtime_files(&self.root)
            && self.root.join("bin/wineserver").is_file()
            && read_marker(&self.root.join(RUNTIME_MARKER)) == Some(build.archive)
    }

    pub fn prefix_ready(&self, build: &WineBuild) -> bool {
        self.prefix.join("drive_c/windows/system32").is_dir()
            && read_marker(&self.prefix.join(PREFIX_MARKER)) == Some(build.archive)
    }

    /// A command for a program inside the runtime with the environment the game needs.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        self.command_with_loader(self.root.join("bin/wine"), program)
    }

    /// Launches via a minimal game .app bundle so macOS can activate Game Mode in full-screen.
    pub fn game_mode_command(
        &self,
        arch: MacArch,
        program: impl AsRef<std::ffi::OsStr>,
    ) -> Result<Command, WineError> {
        // The ARM64EC loader is a game bundle already, and re-signing it drops its entitlements.
        if arch == MacArch::Arm64Fex {
            return Ok(self.command(program));
        }
        // bin/wine would exec the Unix loader outside the bundle and lose the game identity.
        let unix = self.root.join("lib/wine/x86_64-unix");
        if !unix.join("ntdll.so").is_file() {
            return Err(WineError::NotReady);
        }
        let loader = self.prepare_game_app(&unix.join("wine"))?;
        let mut cmd = self.command_with_loader(loader, program);
        // ntdll resolves Wine's data files relative to its original directory.
        cmd.env("WINELOADERNOEXEC", "1")
            .env("DYLD_LIBRARY_PATH", unix);
        Ok(cmd)
    }

    pub fn game_app_dir(&self) -> PathBuf {
        self.root.join("FINAL FANTASY XIV.app")
    }

    fn prepare_game_app(&self, source: &Path) -> Result<PathBuf, WineError> {
        let bundle = self.game_app_dir();
        let contents = bundle.join("Contents");
        let macos = contents.join("MacOS");
        fs::create_dir_all(&macos)?;

        let plist_path = contents.join("Info.plist");
        let plist_changed = fs::read_to_string(&plist_path).ok().as_deref() != Some(GAME_APP_PLIST);
        if plist_changed {
            fs::write(&plist_path, GAME_APP_PLIST)?;
        }

        let target = macos.join("wine");
        // Older bundles can share an inode with bin/wine. Never overwrite or sign that file.
        match fs::remove_file(&target) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        fs::copy(source, &target)?;

        #[cfg(target_os = "macos")]
        {
            let result = Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&bundle)
                .output()?;
            if !result.status.success() {
                return Err(WineError::Command(
                    "codesign",
                    String::from_utf8_lossy(&result.stderr).into_owned(),
                ));
            }
        }

        Ok(target)
    }

    fn command_with_loader(
        &self,
        loader: PathBuf,
        program: impl AsRef<std::ffi::OsStr>,
    ) -> Command {
        let lib = self.root.join("lib");
        let mut cmd = Command::new(loader);
        cmd.arg(program)
            .env("WINEPREFIX", &self.prefix)
            .env("WINESERVER", self.root.join("bin/wineserver"))
            .env("WINEDLLPATH", lib.join("wine"))
            .env("DYLD_FALLBACK_LIBRARY_PATH", &lib)
            .env("GST_PLUGIN_PATH", lib.join("gstreamer-1.0"))
            .env("GST_PLUGIN_SYSTEM_PATH_1_0", "")
            .env("GST_PLUGIN_SCANNER_1_0", "")
            .env("GST_REGISTRY_FORK", "no")
            .env("WINEMSYNC", "1")
            .env("WINEDEBUG", "-all")
            .env("LANG", "en_US")
            .env("MVK_ALLOW_METAL_FENCES", "1")
            .env("MVK_CONFIG_FULL_IMAGE_VIEW_SWIZZLE", "1")
            .env("MVK_CONFIG_RESUME_LOST_DEVICE", "1")
            .env("MVK_CONFIG_USE_METAL_ARGUMENT_BUFFERS", "1")
            .env("MVK_CONFIG_LOG_LEVEL", "mvk_error")
            .env("DXMT_ENABLE_NVEXT", "1");
        cmd
    }

    /// Syncs Wine's Mac Driver registry values (Retina, Option/Command mapping) when changed.
    pub fn apply_mac_driver(
        &self,
        retina_on: Option<bool>,
        left_option_is_alt: bool,
        right_option_is_alt: bool,
        left_command_is_ctrl: bool,
        right_command_is_ctrl: bool,
    ) -> Result<(), WineError> {
        let registry = fs::read(self.prefix.join("user.reg")).unwrap_or_default();
        let text = String::from_utf8_lossy(&registry);
        // The last column is what the pinned Wine does when the value is absent.
        let desired = [
            ("RetinaMode", retina_on, false),
            ("LeftOptionIsAlt", Some(left_option_is_alt), true),
            ("RightOptionIsAlt", Some(right_option_is_alt), true),
            ("LeftCommandIsCtrl", Some(left_command_is_ctrl), true),
            ("RightCommandIsCtrl", Some(right_command_is_ctrl), true),
        ];
        let mut changed = false;
        for (name, on, default) in desired {
            let Some(on) = on else { continue };
            if mac_driver_bool(&text, name).unwrap_or(default) == on {
                continue;
            }
            let mut cmd = self.command("reg");
            cmd.args(["add", r"HKCU\Software\Wine\Mac Driver", "/v", name])
                .args(["/d", if on { "y" } else { "n" }, "/f"]);
            run_with_timeout(&mut cmd, Duration::from_secs(60), "reg add")?;
            changed = true;
        }
        if changed {
            self.wait_server(Duration::from_secs(60))?;
        }
        Ok(())
    }

    /// Blocks until every Wine process in the prefix has exited and the registry is saved.
    pub fn wait_server(&self, timeout: Duration) -> Result<(), WineError> {
        let mut cmd = Command::new(self.root.join("bin/wineserver"));
        cmd.arg("-w").env("WINEPREFIX", &self.prefix);
        run_with_timeout(&mut cmd, timeout, "wineserver -w")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostSupport {
    Supported,
    RosettaMissing,
    MacosTooOld,
    UnsupportedHost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WineStatus {
    pub host: HostSupport,
    /// The build to use on this Mac until the player picks one.
    pub recommended: MacArch,
    pub runtime_ready: bool,
    pub prefix_ready: bool,
    pub archive: &'static str,
    pub download_bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WineRequest {
    pub data_dir: PathBuf,
    #[serde(default)]
    pub arch: MacArch,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum InstallProgress {
    Downloading { downloaded: u64, total: u64 },
    Extracting,
    BootingPrefix,
}

#[derive(Debug, Error)]
pub enum WineError {
    #[error("Rosetta 2 is required for the x86_64 runtime")]
    RosettaMissing,
    #[error("the ARM64EC runtime requires macOS {MIN_ARM64EC_MACOS} or later")]
    MacosTooOld,
    #[error("Wine runtimes are only supported on macOS")]
    UnsupportedHost,
    #[error("Wine runtime is not installed")]
    NotReady,
    #[error("download failed: {0}")]
    Download(String),
    #[error("archive checksum mismatch (expected {expected}, got {actual})")]
    Checksum { expected: String, actual: String },
    #[error("archive size mismatch (expected {expected} bytes, got {actual})")]
    Size { expected: u64, actual: u64 },
    #[error("archive does not contain a usable Wine runtime")]
    InvalidArchive,
    #[error("{0} failed: {1}")]
    Command(&'static str, String),
    #[error("{0} timed out")]
    Timeout(&'static str),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub fn host_support(arch: MacArch) -> HostSupport {
    if !cfg!(target_os = "macos") {
        return HostSupport::UnsupportedHost;
    }
    let apple_silicon = cfg!(target_arch = "aarch64");
    mac_support(arch, apple_silicon, rosetta_available, macos_major)
}

fn mac_support(
    arch: MacArch,
    apple_silicon: bool,
    rosetta: impl Fn() -> bool,
    macos: impl Fn() -> Option<u32>,
) -> HostSupport {
    match arch {
        MacArch::X86_64Rosetta if apple_silicon && !rosetta() => HostSupport::RosettaMissing,
        MacArch::X86_64Rosetta => HostSupport::Supported,
        MacArch::Arm64Fex if !apple_silicon => HostSupport::UnsupportedHost,
        MacArch::Arm64Fex => match macos() {
            Some(major) if major >= MIN_ARM64EC_MACOS => HostSupport::Supported,
            _ => HostSupport::MacosTooOld,
        },
    }
}

/// Rosetta stays the default; ARM64EC takes over only where it is the one that runs.
fn recommended_arch(support: impl Fn(MacArch) -> HostSupport) -> MacArch {
    if support(MacArch::X86_64Rosetta) != HostSupport::Supported
        && support(MacArch::Arm64Fex) == HostSupport::Supported
    {
        MacArch::Arm64Fex
    } else {
        MacArch::X86_64Rosetta
    }
}

fn rosetta_available() -> bool {
    // Running an x86_64 slice is the only check that proves translation works.
    Command::new("/usr/bin/arch")
        .args(["-x86_64", "/usr/bin/true"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn macos_major() -> Option<u32> {
    let out = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()?;
    parse_major(&String::from_utf8_lossy(&out.stdout))
}

fn parse_major(version: &str) -> Option<u32> {
    version.trim().split('.').next()?.parse().ok()
}

pub fn status(req: &WineRequest) -> WineStatus {
    let build = WineBuild::for_arch(req.arch);
    let layout = WineLayout::new(&req.data_dir);
    WineStatus {
        host: host_support(req.arch),
        recommended: recommended_arch(host_support),
        runtime_ready: layout.runtime_ready(build),
        prefix_ready: layout.prefix_ready(build),
        archive: build.archive,
        download_bytes: build.size,
    }
}

/// Downloads, verifies and unpacks the pinned runtime, then boots the prefix.
pub fn install(
    req: &WineRequest,
    progress: &mut dyn FnMut(InstallProgress),
) -> Result<(), WineError> {
    match host_support(req.arch) {
        HostSupport::Supported => {}
        HostSupport::RosettaMissing => return Err(WineError::RosettaMissing),
        HostSupport::MacosTooOld => return Err(WineError::MacosTooOld),
        HostSupport::UnsupportedHost => return Err(WineError::UnsupportedHost),
    }
    let build = WineBuild::for_arch(req.arch);
    let layout = WineLayout::new(&req.data_dir);

    if !layout.runtime_ready(build) {
        if layout.root.join("bin/wineserver").is_file() && layout.prefix.is_dir() {
            // Never swap the runtime under a running game.
            layout.wait_server(Duration::from_secs(30))?;
        }
        fs::create_dir_all(&layout.staging)?;
        let archive = layout.staging.join(build.archive);
        let response = runtime::download(&build.url(), false)
            .map_err(|e| WineError::Download(e.to_string()))?;
        write_verified(build, response, &archive, progress)?;
        progress(InstallProgress::Extracting);
        install_archive(&layout, build, &archive)?;
        let _ = fs::remove_dir_all(&layout.staging);
    }

    if !layout.prefix_ready(build) {
        progress(InstallProgress::BootingPrefix);
        boot_prefix(&layout, build)?;
    }
    Ok(())
}

fn write_verified(
    build: &WineBuild,
    source: impl Read,
    dest: &Path,
    progress: &mut dyn FnMut(InstallProgress),
) -> Result<(), WineError> {
    runtime::write_verified(
        source,
        dest,
        build.size,
        build.sha256,
        Reports::EveryMiBAndEnd,
        &mut |downloaded, total| progress(InstallProgress::Downloading { downloaded, total }),
    )
    .map_err(|error| match error {
        VerifyError::Io(e) => WineError::Io(e),
        VerifyError::Size(actual) => WineError::Size {
            expected: build.size,
            actual,
        },
        VerifyError::Checksum(actual) => WineError::Checksum {
            expected: build.sha256.into(),
            actual,
        },
    })
}

fn install_archive(
    layout: &WineLayout,
    build: &WineBuild,
    archive: &Path,
) -> Result<(), WineError> {
    let unpack = layout.staging.join("unpack");
    let _ = fs::remove_dir_all(&unpack);
    fs::create_dir_all(&unpack)?;
    let mut tar = Command::new("tar");
    tar.arg("-xJf").arg(archive).arg("-C").arg(&unpack);
    run_with_timeout(&mut tar, Duration::from_secs(600), "tar")?;

    let extracted = unpack.join("wine");
    if !build.has_runtime_files(&extracted) {
        return Err(WineError::InvalidArchive);
    }
    fs::write(extracted.join(RUNTIME_MARKER), build.archive)?;

    let old = layout.staging.join("previous");
    if layout.root.exists() {
        fs::rename(&layout.root, &old)?;
    }
    fs::rename(&extracted, &layout.root)?;
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

fn boot_prefix(layout: &WineLayout, build: &WineBuild) -> Result<(), WineError> {
    fs::create_dir_all(&layout.prefix)?;
    let mut boot = layout.command("wineboot");
    boot.arg("-u");
    run_with_timeout(&mut boot, Duration::from_secs(600), "wineboot")?;
    // wineboot can return before wineserver has flushed the registry.
    layout.wait_server(Duration::from_secs(60))?;
    if !layout.prefix.join("drive_c/windows/system32").is_dir() {
        return Err(WineError::Command(
            "wineboot",
            "prefix has no system32".into(),
        ));
    }
    fs::write(layout.prefix.join(PREFIX_MARKER), build.archive)?;
    Ok(())
}

fn run_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
    name: &'static str,
) -> Result<(), WineError> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| WineError::Command(name, e.to_string()))?;
    let mut stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.read_to_string(&mut text);
        }
        text
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(WineError::Timeout(name));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stderr = reader.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        let tail: String = stderr.lines().rev().take(5).collect::<Vec<_>>().join(" | ");
        Err(WineError::Command(name, format!("{status}: {tail}")))
    }
}

/// A Mac driver boolean in a prefix's `user.reg`, or `None` when it was never saved.
fn mac_driver_bool(registry: &str, name: &str) -> Option<bool> {
    let prefix = format!("\"{name}\"=\"");
    registry
        .lines()
        .skip_while(|line| !line.starts_with(r"[Software\\Wine\\Mac Driver]"))
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix(&prefix))
        .map(|value| value.starts_with('y'))
}

#[cfg(test)]
fn retina(registry: &str) -> bool {
    mac_driver_bool(registry, "RetinaMode") == Some(true)
}

/// Opens Wine's configuration window for the installed prefix without blocking the caller.
pub fn open_winecfg(req: &WineRequest) -> Result<(), WineError> {
    let build = WineBuild::for_arch(req.arch);
    let layout = WineLayout::new(&req.data_dir);
    if !layout.runtime_ready(build) || !layout.prefix_ready(build) {
        return Err(WineError::NotReady);
    }
    let mut cmd = layout.command("winecfg");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| WineError::Command("winecfg", e.to_string()))?;
    Ok(())
}

/// Removes the Wine prefix and boots a fresh one; the game and launcher settings are untouched.
pub fn rebuild_prefix(req: &WineRequest) -> Result<(), WineError> {
    let build = WineBuild::for_arch(req.arch);
    let layout = WineLayout::new(&req.data_dir);
    if !layout.runtime_ready(build) {
        return Err(WineError::NotReady);
    }
    let _ = Command::new(layout.root.join("bin/wineserver"))
        .arg("-k")
        .env("WINEPREFIX", &layout.prefix)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if layout.prefix.exists() {
        fs::remove_dir_all(&layout.prefix)?;
    }
    boot_prefix(&layout, build)
}

fn read_marker(path: &Path) -> Option<&'static str> {
    let text = fs::read_to_string(path).ok()?;
    [X86_64_BUILD.archive, ARM64EC_BUILD.archive]
        .into_iter()
        .find(|archive| text.trim() == *archive)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn fake_build(content: &[u8]) -> WineBuild {
        WineBuild {
            tag: "test",
            archive: X86_64_BUILD.archive,
            sha256: Box::leak(crate::auth::to_hex(Sha256::digest(content)).into_boxed_str()),
            size: content.len() as u64,
            windows_dir: X86_64_BUILD.windows_dir,
        }
    }

    #[test]
    fn pins_one_release_for_both_architectures() {
        let x86 = WineBuild::for_arch(MacArch::X86_64Rosetta);
        let arm = WineBuild::for_arch(MacArch::Arm64Fex);
        assert_eq!(x86.tag, arm.tag);
        assert!(
            x86.url()
                .ends_with("/v2026.12.27-1/ffxiv-wine-12.0-rc3-x86_64-v2026.12.27-1.tar.xz")
        );
        assert_eq!(arm.windows_dir, "lib/wine/aarch64-windows");
        assert!([x86.sha256, arm.sha256].iter().all(|h| h.len() == 64));
    }

    #[test]
    fn accepts_only_exact_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a.tar.xz");
        let good = b"pinned archive bytes".to_vec();
        let build = fake_build(&good);
        let mut events = Vec::new();

        write_verified(&build, good.as_slice(), &dest, &mut |p| events.push(p)).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), good);
        assert_eq!(
            events.last(),
            Some(&InstallProgress::Downloading {
                downloaded: good.len() as u64,
                total: good.len() as u64
            })
        );

        let mut tampered = good.clone();
        tampered[0] ^= 1;
        let err = write_verified(&build, tampered.as_slice(), &dest, &mut |_| {}).unwrap_err();
        assert!(matches!(err, WineError::Checksum { .. }));

        let mut longer = good.clone();
        longer.push(0);
        let err = write_verified(&build, longer.as_slice(), &dest, &mut |_| {}).unwrap_err();
        assert!(matches!(err, WineError::Size { .. }));

        let err = write_verified(&build, &good[1..], &dest, &mut |_| {}).unwrap_err();
        assert!(matches!(err, WineError::Size { .. }));
    }

    #[test]
    fn installs_archive_and_replaces_previous_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let ntdll = src.join("wine").join(X86_64_BUILD.windows_dir);
        fs::create_dir_all(&ntdll).unwrap();
        fs::create_dir_all(src.join("wine/bin")).unwrap();
        for f in ["bin/wine", "bin/wineserver"] {
            fs::write(src.join("wine").join(f), "#!/bin/sh\n").unwrap();
        }
        fs::write(ntdll.join("ntdll.dll"), "dll").unwrap();
        let archive = dir.path().join("w.tar.xz");
        let ok = Command::new("tar")
            .arg("-cJf")
            .arg(&archive)
            .arg("-C")
            .arg(&src)
            .arg("wine")
            .status()
            .unwrap();
        assert!(ok.success());

        let data = dir.path().join("data");
        let layout = WineLayout::new(&data);
        fs::create_dir_all(layout.root.join("bin")).unwrap();
        fs::write(layout.root.join("stale"), "old").unwrap();
        fs::create_dir_all(&layout.staging).unwrap();
        assert!(!layout.runtime_ready(&X86_64_BUILD));

        install_archive(&layout, &X86_64_BUILD, &archive).unwrap();
        assert!(layout.runtime_ready(&X86_64_BUILD));
        assert!(!layout.runtime_ready(&ARM64EC_BUILD));
        assert!(!layout.root.join("stale").exists());
    }

    #[test]
    fn rejects_archive_without_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src/other");
        fs::create_dir_all(&src).unwrap();
        let archive = dir.path().join("w.tar.xz");
        Command::new("tar")
            .arg("-cJf")
            .arg(&archive)
            .arg("-C")
            .arg(dir.path().join("src"))
            .arg("other")
            .status()
            .unwrap();
        let layout = WineLayout::new(&dir.path().join("data"));
        fs::create_dir_all(&layout.staging).unwrap();
        let err = install_archive(&layout, &X86_64_BUILD, &archive).unwrap_err();
        assert!(matches!(err, WineError::InvalidArchive));
        assert!(!layout.root.exists());
    }

    #[test]
    fn reads_retina_mode_from_the_mac_drivers_key_only() {
        let key = r"[Software\\Wine\\Mac Driver] 1734990000";
        assert!(retina(&format!("{key}\n#time=1\n\"RetinaMode\"=\"y\"\n")));
        assert!(!retina(&format!("{key}\n\"RetinaMode\"=\"n\"\n")));
        assert!(!retina(&format!(
            "{key}\n\n[Other] 1\n\"RetinaMode\"=\"y\"\n"
        )));
        assert!(!retina(""));
    }

    #[test]
    fn parses_macos_major_version() {
        assert_eq!(parse_major("27.0\n"), Some(27));
        assert_eq!(parse_major("26.7.1"), Some(26));
        assert_eq!(parse_major(""), None);
    }

    #[test]
    fn non_macos_hosts_are_unsupported() {
        if !cfg!(target_os = "macos") {
            assert_eq!(
                host_support(MacArch::X86_64Rosetta),
                HostSupport::UnsupportedHost
            );
            assert_eq!(
                host_support(MacArch::Arm64Fex),
                HostSupport::UnsupportedHost
            );
        }
    }

    #[test]
    fn reports_mebibytes_and_final_count_even_on_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = vec![0; 1 << 20];
        let build = fake_build(&bytes);
        let mut events = Vec::new();
        let mut record = |event| events.push(event);
        let dest = dir.path().join("archive");
        write_verified(&build, bytes.as_slice(), &dest, &mut record).unwrap();
        let err = write_verified(
            &build,
            bytes.as_slice().chain(io::repeat(1)),
            &dest,
            &mut record,
        )
        .unwrap_err();
        let total = build.size;
        assert!(
            matches!(err, WineError::Size { expected, actual } if expected == total && actual == total + 1)
        );
        assert_eq!(
            events,
            [0, total, total, 0, total, total + 1]
                .map(|downloaded| { InstallProgress::Downloading { downloaded, total } })
        );
    }

    #[test]
    fn checksum_error_keeps_both_digests() {
        let dir = tempfile::tempdir().unwrap();
        let build = fake_build(b"abc");
        let err = write_verified(
            &build,
            b"abd".as_slice(),
            &dir.path().join("archive"),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, WineError::Checksum { expected, actual }
            if expected == build.sha256 && actual == crate::auth::to_hex(Sha256::digest(b"abd"))));
    }

    #[test]
    fn reads_mac_driver_key_mapping_booleans() {
        let reg = "[Software\\\\Wine\\\\Mac Driver] 1\n\"LeftOptionIsAlt\"=\"y\"\n\"LeftCommandIsCtrl\"=\"n\"\n";
        assert_eq!(mac_driver_bool(reg, "LeftOptionIsAlt"), Some(true));
        assert_eq!(mac_driver_bool(reg, "RightOptionIsAlt"), None);
        assert_eq!(mac_driver_bool(reg, "LeftCommandIsCtrl"), Some(false));
    }

    #[test]
    fn open_winecfg_and_rebuild_require_installed_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let req = WineRequest {
            data_dir: dir.path().to_path_buf(),
            arch: MacArch::X86_64Rosetta,
        };
        assert!(matches!(open_winecfg(&req), Err(WineError::NotReady)));
        assert!(matches!(rebuild_prefix(&req), Err(WineError::NotReady)));
    }

    #[test]
    fn recommends_arm64ec_only_where_rosetta_is_missing_and_macos_is_new_enough() {
        use MacArch::{Arm64Fex, X86_64Rosetta};
        for (apple_silicon, rosetta, macos, expected) in [
            (true, true, Some(15), X86_64Rosetta),
            (true, true, Some(26), X86_64Rosetta),
            (true, true, Some(27), X86_64Rosetta),
            (true, false, Some(15), X86_64Rosetta),
            (true, false, Some(26), X86_64Rosetta),
            (true, false, Some(27), Arm64Fex),
            (true, false, Some(28), Arm64Fex),
            (true, false, None, X86_64Rosetta),
            (false, false, Some(27), X86_64Rosetta),
        ] {
            let support = |arch| mac_support(arch, apple_silicon, || rosetta, || macos);
            assert_eq!(
                recommended_arch(support),
                expected,
                "apple silicon {apple_silicon}, rosetta {rosetta}, macOS {macos:?}"
            );
        }
    }

    #[test]
    fn arm64ec_starts_the_loader_that_carries_apples_entitlement() {
        let dir = tempfile::tempdir().unwrap();
        let layout = WineLayout::new(dir.path());
        fs::create_dir_all(layout.root.join("bin")).unwrap();
        fs::write(layout.root.join("bin/wine"), "").unwrap();
        let cmd = layout
            .game_mode_command(MacArch::Arm64Fex, "game.exe")
            .unwrap();
        assert_eq!(cmd.get_program(), layout.root.join("bin/wine"));
        assert!(!layout.game_app_dir().exists());
    }

    #[cfg(unix)]
    #[test]
    fn rebuild_prefix_replaces_existing_prefix_contents() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let build = WineBuild::for_arch(MacArch::X86_64Rosetta);
        let layout = WineLayout::new(dir.path());
        fs::create_dir_all(layout.root.join("bin")).unwrap();
        fs::create_dir_all(layout.root.join(build.windows_dir)).unwrap();
        fs::write(layout.root.join(build.windows_dir).join("ntdll.dll"), "").unwrap();
        fs::write(layout.root.join(RUNTIME_MARKER), build.archive).unwrap();
        let wine = layout.root.join("bin/wine");
        fs::write(
            &wine,
            "#!/bin/sh\nmkdir -p \"$WINEPREFIX/drive_c/windows/system32\"\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&wine, fs::Permissions::from_mode(0o755)).unwrap();
        let server = layout.root.join("bin/wineserver");
        fs::write(&server, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&server, fs::Permissions::from_mode(0o755)).unwrap();

        fs::create_dir_all(layout.prefix.join("drive_c/windows/system32")).unwrap();
        let stale = layout.prefix.join("stale.txt");
        fs::write(&stale, "old").unwrap();

        let req = WineRequest {
            data_dir: dir.path().to_path_buf(),
            arch: MacArch::X86_64Rosetta,
        };
        rebuild_prefix(&req).unwrap();
        assert!(!stale.exists());
        assert!(layout.prefix_ready(build));
    }
}
