//! Build entry point for every platform: `cargo xtask <web|macos|windows|linux|dist>`.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "usage: cargo xtask <task>

tasks:
  web               build the Svelte login page into web/dist
  macos [--debug]   build macos/dist/Aetheryte.app
  windows           build windows/dist/Aetheryte-<version>-windows-x64-setup.exe
  linux             build linux/dist/aetheryte and stage the login page
  licenses <dir>    collect license texts and list.json into <dir>
  dist <platform>   build and package a release into dist/:
                      macos    .dmg (needs dmgbuild) and .zip
                      windows  setup.exe and portable .zip, each also -slim (needs the Windows App Runtime)
                      linux    .tar.gz, .deb and .rpm (needs nfpm) and the AUR PKGBUILD
  update-manifest <dir>
                    write <dir>/update.json for the release files in <dir>, with the
                    highlights in release-notes/<version>/<language>.md (lines that start with -)

env:
  CODESIGN_IDENTITY  macOS signing identity (default: ad-hoc)
  DOTNET             dotnet executable when it is not on PATH
  ISCC               Inno Setup compiler (default: the Inno Setup 6 install folder)";

/// Must match `platforms` in macos/Package.swift, or ring's C objects target the SDK version.
const MACOS_DEPLOYMENT_TARGET: &str = "15.0";

type Result<T = ()> = std::result::Result<T, String>;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["web"] => web(),
        ["macos"] => macos("release"),
        ["macos", "--debug"] => macos("debug"),
        ["windows"] => windows(),
        ["linux"] => linux(),
        ["licenses", directory] => licenses(Path::new(directory)).and_then(Licenses::save),
        ["dist", "macos"] => dist_macos(),
        ["dist", "windows"] => dist_windows(),
        ["dist", "linux"] => dist_linux(),
        ["update-manifest", dir] => update_manifest(Path::new(dir)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace")
        .to_path_buf()
}

fn web() -> Result {
    let dir = repo().join("web");
    if found("bun") {
        run(Command::new("bun")
            .args(["install", "--frozen-lockfile"])
            .current_dir(&dir))?;
        run(Command::new("bun").args(["run", "build"]).current_dir(&dir))?;
    } else if dir.join("dist/index.html").is_file() {
        eprintln!("xtask: bun not found, reusing the existing web/dist");
    } else {
        return Err("bun not found and web/dist is missing: install bun or copy web/dist".into());
    }
    Ok(())
}

fn ffi() -> Result {
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .args(["build", "--release", "--package", "aetheryte-ffi"])
        .current_dir(repo());
    if cfg!(target_os = "macos") {
        cargo.env("MACOSX_DEPLOYMENT_TARGET", MACOS_DEPLOYMENT_TARGET);
    }
    run(&mut cargo)
}

type LicenseRow = (String, String, String, String, u64);

struct Licenses {
    root: PathBuf,
    rows: Vec<LicenseRow>,
}

impl Licenses {
    fn file(&mut self, source: &Path, relative: &Path, package: (&str, &str, &str)) -> Result {
        let target = self.root.join(relative);
        fs::create_dir_all(target.parent().unwrap()).map_err(io_err(&target))?;
        let mut text = fs::read_to_string(source).map_err(io_err(source))?;
        if source
            .extension()
            .is_some_and(|e| e == "html" || e == "htm")
        {
            let mut tag = false;
            text = text
                .chars()
                .filter(|c| match c {
                    '<' => {
                        tag = true;
                        false
                    }
                    '>' => {
                        tag = false;
                        false
                    }
                    _ => !tag,
                })
                .collect::<String>();
            for (entity, value) in [
                ("&lt;", "<"),
                ("&gt;", ">"),
                ("&quot;", "\""),
                ("&#39;", "'"),
                ("&nbsp;", " "),
                ("&amp;", "&"),
            ] {
                text = text.replace(entity, value);
            }
        }
        fs::write(&target, &text).map_err(io_err(&target))?;
        self.rows.push((
            package.0.into(),
            package.1.into(),
            package.2.into(),
            relative.to_string_lossy().replace('\\', "/"),
            text.len() as u64,
        ));
        Ok(())
    }

    fn directory(&mut self, source: &Path, relative: &Path, package: (&str, &str, &str)) -> Result {
        for entry in fs::read_dir(source).map_err(io_err(source))? {
            let entry = entry.map_err(io_err(source))?;
            let path = entry.path();
            let name = entry.file_name();
            let destination = relative.join(&name);
            let name = name.to_string_lossy().to_ascii_lowercase();
            if path.is_dir() {
                self.directory(&path, &destination, package)?;
            } else if ["licen", "unlic", "notice", "copy", "authors", "third"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
            {
                self.file(&path, &destination, package)?;
            }
        }
        Ok(())
    }

    fn save(mut self) -> Result {
        self.rows
            .sort_by(|a, b| (&a.0, &a.1, &a.3).cmp(&(&b.0, &b.1, &b.3)));
        let json = serde_json::to_string(&self.rows).map_err(|e| e.to_string())?;
        fs::write(self.root.join("list.json"), json).map_err(io_err(&self.root))
    }
}

fn licenses(destination: &Path) -> Result<Licenses> {
    let repo = repo();
    let config = output(
        Command::new("cargo")
            .args(["vendor", "--locked", "--versioned-dirs"])
            .arg("target/vendor")
            .current_dir(&repo),
    )?;
    fs::write(repo.join("linux/cargo-vendor.toml"), config).map_err(io_err(&repo))?;
    let rustc = output(Command::new("rustc").arg("-vV"))?;
    let host = rustc
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .unwrap();
    let rust_version = rustc
        .lines()
        .find_map(|line| line.strip_prefix("release: "))
        .unwrap();
    let package = if cfg!(target_os = "linux") {
        "aetheryte-linux"
    } else {
        "aetheryte-ffi"
    };
    let tree = output(
        Command::new("cargo")
            .args(["tree", "--locked", "--target", host, "-e", "normal"])
            .args(["--prefix", "none", "--format", "{p}|{l}", "-p", package])
            .current_dir(&repo),
    )?;
    let mut packages = std::collections::BTreeSet::new();
    for line in tree.lines() {
        let (package, license) = line.trim_end_matches(" (*)").split_once('|').unwrap();
        let mut parts = package.split_whitespace();
        let name = parts.next().unwrap();
        let version = parts.next().unwrap().trim_start_matches('v');
        if !name.starts_with("aetheryte-") {
            packages.insert((name, version, license));
        }
    }
    let mut result = Licenses {
        root: destination.into(),
        rows: Vec::new(),
    };
    result.file(
        &repo.join("LICENSE"),
        Path::new("LICENSE"),
        ("Aetheryte", VERSION, "MIT"),
    )?;
    for (name, version, license) in packages {
        let directory = format!("crates/{name}-{version}");
        result.directory(
            &repo.join("target/vendor").join(format!("{name}-{version}")),
            Path::new(&directory),
            (name, version, license),
        )?;
        if name == "webkit6" {
            result.file(
                &repo.join("third-party/webkit6-rs/LICENSE"),
                Path::new("WebKit-LICENSE"),
                ("webkit6-rs", version, "MIT"),
            )?;
        }
    }
    let sysroot = output(Command::new("rustc").args(["--print", "sysroot"]))?;
    result.file(
        &Path::new(&sysroot).join("share/doc/rust/COPYRIGHT-library.html"),
        Path::new("Rust-COPYRIGHT.txt"),
        ("licenses.rust", rust_version, "licenses.notices"),
    )?;
    for (name, source, target) in [
        ("svelte", "web/dist/.vite/license.md", "WEB.md"),
        (
            "vite",
            "web/node_modules/vite/LICENSE.md",
            "Vite-LICENSE.md",
        ),
    ] {
        let path = repo.join(format!("web/node_modules/{name}/package.json"));
        let package: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).map_err(io_err(&path))?)
                .map_err(|e| e.to_string())?;
        result.file(
            &repo.join(source),
            Path::new(target),
            (
                name,
                package["version"].as_str().unwrap(),
                package["license"].as_str().unwrap(),
            ),
        )?;
    }
    Ok(result)
}

fn macos(config: &str) -> Result {
    let repo = repo();
    let here = repo.join("macos");
    ffi()?;
    // Only the static library is staged, so the Swift linker can never pick the dylib.
    let staged = here.join(".ffi/lib");
    fs::create_dir_all(&staged).map_err(io_err(&staged))?;
    copy(
        &repo.join("target/release/libaetheryte_ffi.a"),
        &staged.join("libaetheryte_ffi.a"),
    )?;
    web()?;

    let swift = |extra: &[&str]| {
        let mut cmd = Command::new("swift");
        cmd.args(["build", "--package-path"]).arg(&here);
        cmd.args(["-c", config, "--product", "Aetheryte"])
            .args(extra);
        cmd
    };
    run(&mut swift(&[]))?;
    let bin = PathBuf::from(output(&mut swift(&["--show-bin-path"]))?);

    let app = here.join("dist/Aetheryte.app");
    if app.exists() {
        fs::remove_dir_all(&app).map_err(io_err(&app))?;
    }
    let contents = app.join("Contents");
    fs::create_dir_all(contents.join("MacOS")).map_err(io_err(&contents))?;
    copy(&bin.join("Aetheryte"), &contents.join("MacOS/Aetheryte"))?;
    copy(&here.join("Info.plist"), &contents.join("Info.plist"))?;
    copy_dir(&repo.join("web/dist"), &contents.join("Resources/web"))?;
    licenses(&contents.join("Resources/licenses"))?.save()?;
    copy(
        &here.join("AppIcon.icns"),
        &contents.join("Resources/AppIcon.icns"),
    )?;
    copy(
        &repo.join("assets/icon/aetheryte-symbolic.svg"),
        &contents.join("Resources/MenuBarIcon.svg"),
    )?;
    let identity = env::var("CODESIGN_IDENTITY").unwrap_or_else(|_| "-".into());
    run(Command::new("codesign")
        .args(["--force", "--sign", &identity])
        .arg(&app))?;
    println!("{}", app.display());
    Ok(())
}

fn windows() -> Result {
    let dist = repo().join("windows/dist");
    let app = dist.join("app");
    ffi()?;
    web()?;
    publish_windows(&app, true)?;
    let setup = format!("aetheryte-{VERSION}-windows-x64-setup");
    if inno_setup(&app, &dist, &setup)? {
        println!("{}", dist.join(setup).with_extension("exe").display());
    } else {
        println!("{}", app.join("Aetheryte.exe").display());
    }
    Ok(())
}

/// The full build carries the Windows App SDK runtime; the slim one loads the installed runtime.
fn publish_windows(out: &Path, self_contained: bool) -> Result {
    let repo = repo();
    if out.exists() {
        fs::remove_dir_all(out).map_err(io_err(out))?;
    }
    let variant = if self_contained { "full" } else { "slim" };
    let dotnet = env::var_os("DOTNET").unwrap_or_else(|| "dotnet".into());
    let packages = repo.join(format!("windows/obj/{variant}/packages"));
    run(Command::new(dotnet)
        .args([
            "publish",
            "windows/Aetheryte.Windows.csproj",
            "-c",
            "Release",
        ])
        .args(["-r", "win-x64", "-p:Platform=x64"])
        .arg(format!("-p:Version={VERSION}"))
        .arg(format!("-p:WindowsAppSDKSelfContained={self_contained}"))
        // Separate folders, so one variant's build never reuses the other's objects.
        .arg(format!("-p:BaseIntermediateOutputPath=obj/{variant}/"))
        .arg(format!("-p:BaseOutputPath=bin/{variant}/"))
        .arg(format!("-p:RestorePackagesPath={}", packages.display()))
        .arg("-o")
        .arg(out)
        .current_dir(&repo))?;
    let mut result = licenses(&out.join("licenses"))?;
    for package in fs::read_dir(&packages).map_err(io_err(&packages))? {
        let package = package.map_err(io_err(&packages))?.path();
        for version in fs::read_dir(&package).map_err(io_err(&package))? {
            let version = version.map_err(io_err(&package))?.path();
            let name = package.file_name().unwrap().to_string_lossy();
            let number = version.file_name().unwrap().to_string_lossy();
            let nuspec = version.join(format!("{name}.nuspec"));
            let xml = fs::read_to_string(&nuspec).map_err(io_err(&nuspec))?;
            let license = xml
                .split("<license ")
                .nth(1)
                .and_then(|s| s.split_once('>'))
                .and_then(|(_, s)| s.split_once("</license>"))
                .map(|(s, _)| s)
                .unwrap_or("");
            result.directory(
                &version,
                &Path::new("nuget").join(name.as_ref()).join(number.as_ref()),
                (&name, &number, license),
            )?;
        }
    }
    result.save()?;
    trim_windows(out)
}

/// Drops debug symbols, WinRT metadata and the Windows App SDK's unused UI languages.
fn trim_windows(app: &Path) -> Result {
    for entry in fs::read_dir(app).map_err(io_err(app))? {
        let path = entry.map_err(io_err(app))?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let unused = if path.is_dir() {
            unused_language(&name, &file_names(&path)?)
        } else {
            name.ends_with(".pdb") || name.ends_with(".winmd")
        };
        if unused && path.is_dir() {
            fs::remove_dir_all(&path).map_err(io_err(&path))?;
        } else if unused {
            fs::remove_file(&path).map_err(io_err(&path))?;
        }
    }
    Ok(())
}

/// A folder of only `.mui` resources for a language the interface does not have.
fn unused_language(folder: &str, files: &[String]) -> bool {
    const KEEP: [&str; 4] = ["en-us", "zh-tw", "zh-hant", "ja-jp"];
    !files.is_empty()
        && files.iter().all(|f| f.ends_with(".mui"))
        && !KEEP.contains(&folder.to_ascii_lowercase().as_str())
}

fn file_names(dir: &Path) -> Result<Vec<String>> {
    fs::read_dir(dir)
        .map_err(io_err(dir))?
        .map(|e| {
            Ok(e.map_err(io_err(dir))?
                .file_name()
                .to_string_lossy()
                .into_owned())
        })
        .collect()
}

/// False when Inno Setup is missing, so callers can still use the published app.
fn inno_setup(app: &Path, out: &Path, name: &str) -> Result<bool> {
    let iscc = env::var_os("ISCC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe"));
    if !iscc.is_file() {
        eprintln!("xtask: Inno Setup not found, so no installer; set ISCC to build one");
        return Ok(false);
    }
    run(Command::new(&iscc)
        .arg(format!("/DAppVersion={VERSION}"))
        .arg(format!("/DSourceDir={}", app.display()))
        .arg(format!("/DOutputName={name}"))
        .arg(format!("/O{}", out.display()))
        .arg(repo().join("windows/installer/Aetheryte.iss")))?;
    Ok(true)
}

fn dist_windows() -> Result {
    let repo = repo();
    let dist = dist_dir()?;
    let stage = repo.join("windows/dist");
    ffi()?;
    web()?;

    // Each build gets an installer, then a data folder that turns the same files into a portable zip.
    for (self_contained, suffix) in [(true, ""), (false, "-slim")] {
        let folder = stage.join(if self_contained { "full" } else { "slim" });
        let app = folder.join("Aetheryte");
        publish_windows(&app, self_contained)?;
        let setup = format!("aetheryte-{VERSION}-windows-x64-setup{suffix}");
        if !inno_setup(&app, &dist, &setup)? {
            return Err("dist windows needs Inno Setup".into());
        }
        fs::create_dir_all(app.join("data")).map_err(io_err(&app))?;
        let zip = format!("aetheryte-{VERSION}-windows-x64-portable{suffix}.zip");
        run(Command::new("tar")
            .args(["-a", "-cf"])
            .arg(dist.join(zip))
            .arg("-C")
            .arg(&folder)
            .arg("Aetheryte"))?;
    }
    list(&dist)
}

fn dist_macos() -> Result {
    let repo = repo();
    let dist = dist_dir()?;
    macos("release")?;
    let app = repo.join("macos/dist/Aetheryte.app");
    let name = format!("aetheryte-{VERSION}-macos-arm64");
    run(Command::new("ditto")
        .args(["-c", "-k", "--sequesterRsrc", "--keepParent"])
        .arg(&app)
        .arg(dist.join(format!("{name}.zip"))))?;
    if !found("dmgbuild") {
        return Err("dmgbuild not found: pipx install dmgbuild".into());
    }
    run(Command::new("dmgbuild")
        .arg("-s")
        .arg(repo.join("macos/dmg/settings.py"))
        .arg("-D")
        .arg(format!("app={}", app.display()))
        .arg("-D")
        .arg(format!(
            "background={}",
            repo.join("macos/dmg/background.png").display()
        ))
        .arg("Aetheryte")
        .arg(dist.join(format!("{name}.dmg"))))?;
    list(&dist)
}

fn dist_linux() -> Result {
    let repo = repo();
    let dist = dist_dir()?;
    linux()?;
    let stage = repo.join("linux/dist");
    copy(&repo.join("LICENSE"), &stage.join("LICENSE"))?;
    let tarball = format!("aetheryte-{VERSION}-linux-x86_64.tar.gz");
    run(Command::new("tar")
        .arg("-czf")
        .arg(dist.join(&tarball))
        .arg("-C")
        .arg(&stage)
        .arg("."))?;

    if !found("nfpm") {
        return Err("nfpm not found: see https://nfpm.goreleaser.com/install/".into());
    }
    for packager in ["deb", "rpm"] {
        run(Command::new("nfpm")
            .args([
                "package",
                "--config",
                "linux/nfpm.yaml",
                "--packager",
                packager,
            ])
            .arg("--target")
            .arg(&dist)
            .env("VERSION", VERSION)
            .current_dir(&repo))?;
    }

    // The AUR package repackages the tarball, so it can only be filled in once that exists.
    let sum = output(Command::new("sha256sum").arg(dist.join(&tarball)))?;
    let sum = sum.split_whitespace().next().unwrap_or_default();
    let aur = repo.join("linux/dist-aur");
    fs::create_dir_all(&aur).map_err(io_err(&aur))?;
    for file in ["PKGBUILD", ".SRCINFO"] {
        let from = repo.join("linux/aur").join(file);
        let text = fs::read_to_string(&from).map_err(io_err(&from))?;
        let text = text.replace("@VERSION@", VERSION).replace("@SHA256@", sum);
        fs::write(aur.join(file), text).map_err(io_err(&aur))?;
    }
    println!("{}", aur.display());
    list(&dist)
}

const RELEASES: &str = "https://github.com/progamesigner/aetheryte/releases";

/// The manifest's name for a release file: the build an installed launcher downloads.
fn update_key(file: &str) -> Option<&'static str> {
    let rest = file.strip_prefix(&format!("aetheryte-{VERSION}-"))?;
    Some(match rest {
        "macos-arm64.zip" => "macos-arm64",
        "windows-x64-setup.exe" => "windows-x64",
        "windows-x64-setup-slim.exe" => "windows-x64-slim",
        "windows-x64-portable.zip" => "windows-x64-portable",
        "windows-x64-portable-slim.zip" => "windows-x64-portable-slim",
        "linux-x86_64.tar.gz" => "linux-x86_64",
        _ => return None,
    })
}

/// update.json for core/src/update.rs: the version, its files on the GitHub release and the
/// highlights. The release job signs it.
fn update_manifest(dir: &Path) -> Result {
    let mut files = Vec::new();
    for name in file_names(dir)? {
        let Some(key) = update_key(&name) else {
            continue;
        };
        let path = dir.join(&name);
        let size = fs::metadata(&path).map_err(io_err(&path))?.len();
        let sum = output(Command::new("sha256sum").arg(&path))?;
        let sum = sum.split_whitespace().next().unwrap_or_default().to_owned();
        let url = format!("{RELEASES}/download/v{VERSION}/{name}");
        files.push((key, url, size, sum));
    }
    if files.is_empty() {
        return Err(format!(
            "no release files for {VERSION} in {}",
            dir.display()
        ));
    }
    let notes_dir = repo().join("release-notes").join(VERSION);
    let mut notes = Vec::new();
    if notes_dir.is_dir() {
        for name in file_names(&notes_dir)? {
            let Some(language) = name.strip_suffix(".md") else {
                continue;
            };
            let path = notes_dir.join(&name);
            let text = fs::read_to_string(&path).map_err(io_err(&path))?;
            notes.push((language.to_owned(), highlights(&text)));
        }
    }
    let out = dir.join("update.json");
    fs::write(&out, manifest_json(&files, &notes)).map_err(io_err(&out))?;
    println!("{}", out.display());
    Ok(())
}

fn highlights(markdown: &str) -> Vec<String> {
    markdown
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- "))
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

type ManifestFile = (&'static str, String, u64, String);

fn manifest_json(files: &[ManifestFile], notes: &[(String, Vec<String>)]) -> String {
    let notes = notes
        .iter()
        .map(|(language, lines)| {
            let lines: Vec<String> = lines.iter().map(|l| json_string(l)).collect();
            format!("{}: [{}]", json_string(language), lines.join(", "))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let files = files
        .iter()
        .map(|(key, url, size, sum)| {
            format!(
                "    {}: {{\"urls\": [{}], \"size\": {size}, \"sha256\": {}}}",
                json_string(key),
                json_string(url),
                json_string(sum)
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\n  \"version\": {},\n  \"notes_url\": {},\n  \"notes\": {{{notes}}},\n  \"files\": {{\n{files}\n  }}\n}}\n",
        json_string(VERSION),
        json_string(&format!("{RELEASES}/tag/v{VERSION}"))
    )
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// An empty dist/ at the repository root for the release files.
fn dist_dir() -> Result<PathBuf> {
    let dist = repo().join("dist");
    if dist.exists() {
        fs::remove_dir_all(&dist).map_err(io_err(&dist))?;
    }
    fs::create_dir_all(&dist).map_err(io_err(&dist))?;
    Ok(dist)
}

fn list(dir: &Path) -> Result {
    for name in file_names(dir)? {
        println!("{}", dir.join(name).display());
    }
    Ok(())
}

fn linux() -> Result {
    if !cfg!(target_os = "linux") {
        return Err("the Linux launcher must be built on Linux".into());
    }
    web()?;
    let repo = repo();
    run(
        Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .args([
                "build",
                "--release",
                "--locked",
                "--package",
                "aetheryte-linux",
            ])
            .current_dir(&repo),
    )?;
    let dist = repo.join("linux/dist");
    fs::create_dir_all(&dist).map_err(io_err(&dist))?;
    copy(
        &repo.join("target/release/aetheryte"),
        &dist.join("aetheryte"),
    )?;
    copy_dir(&repo.join("web/dist"), &dist.join("web"))?;
    licenses(&dist.join("licenses"))?.save()?;
    // The same share/ layout the Flatpak installs, so the tarball carries its icon and launcher.
    let share = dist.join("share");
    for (from, to) in [
        (
            "linux/com.progamesigner.Aetheryte.desktop",
            "applications/com.progamesigner.Aetheryte.desktop",
        ),
        (
            "assets/icon/aetheryte.svg",
            "icons/hicolor/scalable/apps/com.progamesigner.Aetheryte.svg",
        ),
        (
            "assets/icon/aetheryte-symbolic.svg",
            "icons/hicolor/symbolic/apps/com.progamesigner.Aetheryte-symbolic.svg",
        ),
    ] {
        let to = share.join(to);
        let parent = to.parent().expect("a share/ path has a folder");
        fs::create_dir_all(parent).map_err(io_err(parent))?;
        copy(&repo.join(from), &to)?;
    }
    println!("{}", dist.join("aetheryte").display());
    Ok(())
}

fn found(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

fn run(cmd: &mut Command) -> Result {
    eprintln!("xtask: {}", describe(cmd));
    let status = cmd
        .status()
        .map_err(|e| format!("{}: {e}", describe(cmd)))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} failed with {status}", describe(cmd)))
    }
}

fn output(cmd: &mut Command) -> Result<String> {
    let out = cmd
        .output()
        .map_err(|e| format!("{}: {e}", describe(cmd)))?;
    if !out.status.success() {
        return Err(format!("{} failed with {}", describe(cmd), out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn describe(cmd: &Command) -> String {
    let mut parts = vec![cmd.get_program().to_string_lossy().into_owned()];
    parts.extend(cmd.get_args().map(|a| a.to_string_lossy().into_owned()));
    parts.join(" ")
}

fn copy(from: &Path, to: &Path) -> Result {
    fs::copy(from, to).map(drop).map_err(io_err(from))
}

fn copy_dir(from: &Path, to: &Path) -> Result {
    fs::create_dir_all(to).map_err(io_err(to))?;
    for entry in fs::read_dir(from).map_err(io_err(from))? {
        let entry = entry.map_err(io_err(from))?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(io_err(&entry.path()))?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            copy(&entry.path(), &target)?;
        }
    }
    Ok(())
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> String + use<> {
    let path = path.display().to_string();
    move |e| format!("{path}: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_files_map_to_the_builds_that_download_them() {
        let name = |rest: &str| format!("aetheryte-{VERSION}-{rest}");
        assert_eq!(
            update_key(&name("windows-x64-setup.exe")),
            Some("windows-x64")
        );
        assert_eq!(
            update_key(&name("windows-x64-setup-slim.exe")),
            Some("windows-x64-slim")
        );
        assert_eq!(update_key(&name("macos-arm64.zip")), Some("macos-arm64"));
        assert_eq!(update_key(&name("macos-arm64.dmg")), None);
        assert_eq!(update_key(&name("linux-x86_64.flatpak")), None);
        assert_eq!(update_key("aetheryte-0.0.1-macos-arm64.zip"), None);
    }

    #[test]
    fn highlights_are_the_list_items() {
        let text = "# 0.3.0\n\n- 新增自動更新\n  - 縮排也算\nnot a highlight\n-\n";
        assert_eq!(highlights(text), vec!["新增自動更新", "縮排也算"]);
    }

    #[test]
    fn json_strings_escape_quotes_backslashes_and_controls() {
        assert_eq!(json_string("a\"b\\c\nd"), "\"a\\\"b\\\\c\\u000ad\"");
        assert_eq!(json_string("中文"), "\"中文\"");
    }

    #[test]
    fn manifest_lists_files_and_notes() {
        let files = [(
            "windows-x64",
            "https://x/a.exe".to_owned(),
            12,
            "ab".to_owned(),
        )];
        let notes = [("zh-TW".to_owned(), vec!["一".to_owned()])];
        let json = manifest_json(&files, &notes);
        assert!(json.contains(&format!("\"version\": \"{VERSION}\"")));
        assert!(json.contains("\"notes\": {\"zh-TW\": [\"一\"]}"));
        assert!(json.contains(
            "\"windows-x64\": {\"urls\": [\"https://x/a.exe\"], \"size\": 12, \"sha256\": \"ab\"}"
        ));
        // The launcher reads it with the core's own type.
        let parsed: aetheryte_core::update::Manifest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.files["windows-x64"].size, 12);
        assert_eq!(parsed.notes["zh-TW"], vec!["一"]);
    }

    fn mui(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn only_other_languages_resource_folders_are_unused() {
        let resources = mui(&[
            "Microsoft.UI.Xaml.dll.mui",
            "Microsoft.ui.xaml.resources.dll.mui",
        ]);
        assert!(unused_language("ko-KR", &resources));
        assert!(unused_language("de-de", &resources));
        assert!(!unused_language("en-us", &resources));
        assert!(!unused_language("zh-TW", &resources));
        assert!(!unused_language("ja-JP", &resources));
        assert!(!unused_language(
            "Assets",
            &mui(&["aetheryte.ico", "x.mui"])
        ));
        assert!(!unused_language("empty", &[]));
    }
}
