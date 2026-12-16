//! Game version check and patching. Region-specific servers live in their own modules; the
//! download, verification and ZiPatch steps are shared.

mod download;
mod space;
mod taiwan;
pub mod version;
pub mod zipatch;

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::region::Region;
use download::Source;
use version::{GameVersion, InstalledVersions, Repository};
use zipatch::ZiPatchError;

/// Patches downloaded ahead of the one being applied; bounds the disk the cache uses.
const LOOKAHEAD: usize = 2;
/// Installing may reveal newer patches; re-checking more often than this means a loop.
const MAX_ROUNDS: usize = 3;
const CACHE_DIR: &str = ".aetheryte/patches";
/// Present from the start of an install from scratch until the installation is current.
const INSTALLING_MARKER: &str = ".aetheryte/installing";
/// Files an operating system drops into folders it shows; they do not make a folder non-empty.
const OS_CLUTTER: [&str; 4] = [".aetheryte", ".DS_Store", "desktop.ini", "Thumbs.db"];
/// A file holding `http://127.0.0.1:<port>` sends this installation to a local test server.
const TEST_SERVER_FILE: &str = ".aetheryte/patch-server";

/// Where one region's version check and downloads go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoints {
    /// Scheme and authority of the version check, without a trailing slash.
    check_base: String,
    download_host: String,
    download_port: Option<u16>,
    /// Production downloads are forced to HTTPS; only the loopback test server uses HTTP.
    https: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PatchRequest {
    #[serde(default)]
    pub region: Region,
    /// The installation folder, holding `game/` (and `boot/` on TC).
    pub game_dir: PathBuf,
    /// Allows installing the whole game into an empty folder, or resuming such an install.
    #[serde(default)]
    pub install_game: bool,
}

/// What the game folder holds, as far as patching is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    Installed,
    /// Missing or empty: the whole game can be installed here.
    Empty,
    /// An install from scratch started here and has not finished.
    Installing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PatchFile {
    pub repository: Repository,
    pub version: GameVersion,
    pub name: String,
    pub url: String,
    pub size: u64,
    /// The repository's whole size once this patch is applied.
    #[serde(skip)]
    pub installed_size: u64,
    #[serde(skip)]
    pub block_size: u64,
    /// Lowercase hex SHA-1 per `block_size` bytes; empty when the server gives none.
    #[serde(skip)]
    pub hashes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckResult {
    pub needs_patch: bool,
    pub installed: InstalledVersions,
    pub patches: Vec<PatchFile>,
    pub total_bytes: u64,
    pub state: InstallState,
    /// The largest size the listed patches give each repository: the installed size of a new
    /// install.
    pub installed_bytes: u64,
}

/// `downloaded` and `total` count bytes over the whole batch, for one progress bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum PatchProgress {
    Checking,
    Downloading {
        index: usize,
        count: usize,
        name: String,
        downloaded: u64,
        total: u64,
        /// Over the last few seconds; 0 until there is enough to measure.
        bytes_per_second: u64,
        /// Time left for the downloads at that speed.
        eta_seconds: Option<u64>,
    },
    Applying {
        index: usize,
        count: usize,
        name: String,
        downloaded: u64,
        total: u64,
    },
}

#[derive(Debug, Error)]
pub enum PatchError {
    #[error("patching is not implemented for {0:?} yet")]
    UnsupportedRegion(Region),
    #[error("no game installation at {0} (game/ffxivgame.ver is missing)")]
    NotInstalled(PathBuf),
    #[error("the game is running; close it before updating")]
    GameRunning,
    #[error("patch server unreachable: {0}")]
    Network(String),
    #[error("unexpected patch list: {0}")]
    BadList(String),
    #[error("{file} failed verification in block {block}")]
    Checksum { file: String, block: usize },
    #[error("cannot apply {file}: {source}")]
    Apply { file: String, source: ZiPatchError },
    #[error(
        "磁碟空間不足：更新約需 {:.1} GB，但遊戲資料夾所在的磁碟只剩 {:.1} GB",
        gigabytes(.needed),
        gigabytes(.free)
    )]
    NoSpace { needed: u64, free: u64 },
    #[error("{0} 不是遊戲安裝資料夾，也不是空資料夾；請選擇空資料夾來安裝遊戲")]
    NotEmpty(PathBuf),
    #[error("不能把遊戲安裝在 {0}：解除安裝 Aetheryte 時，Windows 可能會一併刪除這裡的檔案")]
    PackageStorage(PathBuf),
    #[error("update cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// In the binary gigabytes that Windows and most file managers call GB.
fn gigabytes(bytes: &u64) -> f64 {
    *bytes as f64 / f64::from(1 << 30)
}

/// Reads the installed versions and asks the region's server what is missing.
pub fn check(request: &PatchRequest) -> Result<CheckResult, PatchError> {
    let state = state(&request.game_dir)?;
    let installed = InstalledVersions::read(&request.game_dir)?;
    let endpoints = endpoints(request)?;
    let patches = list(request.region, &installed, &endpoints)?;
    Ok(CheckResult {
        needs_patch: !patches.is_empty() || state != InstallState::Installed,
        total_bytes: patches.iter().map(|p| p.size).sum(),
        installed_bytes: space::installed_size(&patches),
        installed,
        patches,
        state,
    })
}

/// Classifies the game folder. Anything that is neither an installation nor empty is refused,
/// so an install never mixes game files into an unrelated folder.
fn state(game_dir: &Path) -> Result<InstallState, PatchError> {
    if !game_dir.is_absolute() {
        return Err(PatchError::NotInstalled(game_dir.to_owned()));
    }
    if game_dir.join(INSTALLING_MARKER).exists() {
        return Ok(InstallState::Installing);
    }
    if game_dir.join(Repository::Game.version_file()).exists() {
        return Ok(InstallState::Installed);
    }
    let entries = match fs::read_dir(game_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return match game_dir.parent() {
                Some(parent) if parent.is_dir() => Ok(InstallState::Empty),
                _ => Err(PatchError::NotInstalled(game_dir.to_owned())),
            };
        }
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        if !OS_CLUTTER
            .iter()
            .any(|name| entry.as_ref().is_ok_and(|e| e.file_name() == *name))
        {
            return Err(PatchError::NotEmpty(game_dir.to_owned()));
        }
    }
    Ok(InstallState::Empty)
}

/// Gets the folder ready for `install_with`: an install from scratch needs `install_game` and a
/// folder outside package storage, and gets its marker before the first download.
fn begin(game_dir: &Path, install_game: bool) -> Result<(), PatchError> {
    let state = state(game_dir)?;
    if state == InstallState::Installed {
        return Ok(());
    }
    if !install_game {
        return Err(PatchError::NotInstalled(game_dir.to_owned()));
    }
    if let Some(root) = package_storage(game_dir) {
        return Err(PatchError::PackageStorage(root));
    }
    if state == InstallState::Empty {
        let marker = game_dir.join(INSTALLING_MARKER);
        fs::create_dir_all(marker.parent().unwrap_or(game_dir))?;
        let file = fs::File::create(&marker)?;
        file.sync_all()?;
    }
    Ok(())
}

/// The per-user AppData folder holding `path`, when Windows may redirect a packaged app's
/// writes there into package storage that uninstalling deletes.
fn package_storage(path: &Path) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let roots = ["LOCALAPPDATA", "APPDATA"].map(|name| std::env::var_os(name).map(PathBuf::from));
    roots
        .into_iter()
        .flatten()
        .find(|root| windows_path_within(path, root))
}

/// Case-insensitive, separator-agnostic test of whether `path` is `root` or below it.
fn windows_path_within(path: &Path, root: &Path) -> bool {
    let normal = |p: &Path| {
        let text = p.to_string_lossy().replace('/', "\\").to_lowercase();
        text.trim_end_matches('\\').to_owned()
    };
    let (path, root) = (normal(path), normal(root));
    !root.is_empty() && (path == root || path.starts_with(&format!("{root}\\")))
}

/// Downloads, verifies and applies everything the server lists, then checks again until the
/// installation is current. Safe to interrupt at any point: rerunning picks up where it stopped.
pub fn install(
    request: &PatchRequest,
    progress: &mut dyn FnMut(PatchProgress),
) -> Result<(), PatchError> {
    let endpoints = endpoints(request)?;
    begin(&request.game_dir, request.install_game)?;
    let client = download::client(&endpoints)?;
    install_with(
        &request.game_dir,
        &mut |installed| list(request.region, installed, &endpoints),
        &client,
        &game_running,
        &space::free,
        progress,
    )
}

/// The installed versions; without `ffxivgame.ver` only an unfinished install from scratch
/// counts, starting from the base version.
fn installed(game_dir: &Path) -> Result<InstalledVersions, PatchError> {
    let installed = InstalledVersions::read(game_dir)?;
    if installed.game.is_none() && !game_dir.join(INSTALLING_MARKER).exists() {
        return Err(PatchError::NotInstalled(game_dir.to_owned()));
    }
    Ok(installed)
}

/// The region's servers, unless the installation folder names a loopback test server. That
/// file is the only switch: launch URLs and web pages cannot reach it, and it accepts nothing
/// but `http://127.0.0.1:<port>`.
fn endpoints(request: &PatchRequest) -> Result<Endpoints, PatchError> {
    let production = match request.region {
        Region::Taiwan => taiwan::endpoints(),
        other => return Err(PatchError::UnsupportedRegion(other)),
    };
    let text = match fs::read_to_string(request.game_dir.join(TEST_SERVER_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(production),
        Err(error) => return Err(error.into()),
    };
    let invalid = || {
        PatchError::BadList(format!(
            "{TEST_SERVER_FILE} must be http://127.0.0.1:<port>"
        ))
    };
    let url = url::Url::parse(text.trim()).map_err(|_| invalid())?;
    let port = url.port().ok_or_else(invalid)?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
    {
        return Err(invalid());
    }
    Ok(Endpoints {
        check_base: format!("http://127.0.0.1:{port}"),
        download_host: "127.0.0.1".into(),
        download_port: Some(port),
        https: false,
    })
}

fn list(
    region: Region,
    installed: &InstalledVersions,
    endpoints: &Endpoints,
) -> Result<Vec<PatchFile>, PatchError> {
    match region {
        Region::Taiwan => taiwan::fetch(installed, endpoints),
        other => Err(PatchError::UnsupportedRegion(other)),
    }
}

type Lister<'a> = dyn FnMut(&InstalledVersions) -> Result<Vec<PatchFile>, PatchError> + 'a;

fn install_with(
    game_dir: &Path,
    list: &mut Lister<'_>,
    source: &(dyn Source + Sync),
    running: &dyn Fn(&Path) -> bool,
    free: &dyn Fn(&Path) -> io::Result<u64>,
    progress: &mut dyn FnMut(PatchProgress),
) -> Result<(), PatchError> {
    for _ in 0..MAX_ROUNDS {
        progress(PatchProgress::Checking);
        let patches = list(&installed(game_dir)?)?;
        if patches.is_empty() {
            let _ = fs::remove_dir_all(game_dir.join(CACHE_DIR));
            // The install from scratch is complete only once the server has nothing more.
            match fs::remove_file(game_dir.join(INSTALLING_MARKER)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => return Ok(()),
            }
        }
        if running(game_dir) {
            return Err(PatchError::GameRunning);
        }
        let (needed, free) = (space::needed(game_dir, &patches)?, free(game_dir)?);
        if needed > free {
            return Err(PatchError::NoSpace { needed, free });
        }
        install_batch(game_dir, &patches, source, running, progress)?;
    }
    Err(PatchError::BadList(
        "the server keeps listing patches that were just installed".into(),
    ))
}

enum Message {
    Downloaded {
        index: usize,
        bytes: u64,
    },
    Ready {
        index: usize,
        result: Result<PathBuf, PatchError>,
    },
}

/// Downloads on a worker thread up to `LOOKAHEAD` files ahead while this thread applies them
/// strictly in list order.
fn install_batch(
    game_dir: &Path,
    patches: &[PatchFile],
    source: &(dyn Source + Sync),
    running: &dyn Fn(&Path) -> bool,
    progress: &mut dyn FnMut(PatchProgress),
) -> Result<(), PatchError> {
    let count = patches.len();
    let total: u64 = patches.iter().map(|p| p.size).sum();
    let before: Vec<u64> = patches
        .iter()
        .scan(0, |sum, p| {
            let start = *sum;
            *sum += p.size;
            Some(start)
        })
        .collect();
    let cache = game_dir.join(CACHE_DIR);
    let stop = AtomicBool::new(false);
    let applied = (Mutex::new(0usize), Condvar::new());

    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        let (stop, applied, cache) = (&stop, &applied, &cache);
        scope.spawn(move || {
            for (index, patch) in patches.iter().enumerate() {
                {
                    let (lock, ready) = applied;
                    let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while index >= *done + LOOKAHEAD && !stop.load(Ordering::Relaxed) {
                        done = ready.wait(done).unwrap_or_else(|e| e.into_inner());
                    }
                }
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let dest = cache.join(patch.repository.to_string()).join(&patch.name);
                let result = download::fetch(source, patch, &dest, stop, &mut |bytes| {
                    let _ = tx.send(Message::Downloaded { index, bytes });
                })
                .map(|()| dest);
                let failed = result.is_err();
                if tx.send(Message::Ready { index, result }).is_err() || failed {
                    return;
                }
            }
        });

        let result = (|| {
            let mut ready: Vec<Option<PathBuf>> = vec![None; count];
            let mut meter = Meter::default();
            let mut next = 0;
            while next < count {
                match rx.recv() {
                    Ok(Message::Downloaded { index, bytes }) => {
                        let downloaded = before[index] + bytes;
                        let speed = meter.record(Instant::now(), downloaded);
                        progress(PatchProgress::Downloading {
                            index,
                            count,
                            name: patches[index].name.clone(),
                            downloaded,
                            total,
                            bytes_per_second: speed,
                            eta_seconds: (speed > 0).then(|| (total - downloaded).div_ceil(speed)),
                        })
                    }
                    Ok(Message::Ready { index, result }) => ready[index] = Some(result?),
                    Err(_) => return Err(PatchError::Cancelled),
                }
                while let Some(file) = ready.get_mut(next).and_then(Option::take) {
                    let patch = &patches[next];
                    progress(PatchProgress::Applying {
                        index: next,
                        count,
                        name: patch.name.clone(),
                        downloaded: before[next] + patch.size,
                        total,
                    });
                    apply_one(game_dir, patch, &file, running)?;
                    next += 1;
                    let (lock, wake) = applied;
                    *lock.lock().unwrap_or_else(|e| e.into_inner()) = next;
                    wake.notify_all();
                }
            }
            Ok(())
        })();
        stop.store(true, Ordering::Relaxed);
        applied.1.notify_all();
        result
    })
}

/// Download speed over a sliding window, so a stall or a burst shows within seconds.
#[derive(Default)]
struct Meter {
    samples: VecDeque<(Instant, u64)>,
}

impl Meter {
    const WINDOW: Duration = Duration::from_secs(10);

    /// Records the running byte count and returns bytes per second, or 0 below one second.
    fn record(&mut self, now: Instant, downloaded: u64) -> u64 {
        self.samples.push_back((now, downloaded));
        while self.samples.len() > 2 && now - self.samples[1].0 >= Self::WINDOW {
            self.samples.pop_front();
        }
        let (start, from) = self.samples[0];
        let elapsed = (now - start).as_secs_f64();
        if elapsed < 1.0 {
            return 0;
        }
        (downloaded.saturating_sub(from) as f64 / elapsed) as u64
    }
}

/// Validates the whole file, applies it, then commits the version. Until the version file
/// changes, the next check lists this patch again and reapplying it is harmless.
fn apply_one(
    game_dir: &Path,
    patch: &PatchFile,
    file: &Path,
    running: &dyn Fn(&Path) -> bool,
) -> Result<(), PatchError> {
    if running(game_dir) {
        return Err(PatchError::GameRunning);
    }
    let root = game_dir.join("game");
    let failed = |source| PatchError::Apply {
        file: patch.name.clone(),
        source,
    };
    zipatch::validate(file, &root).map_err(failed)?;
    zipatch::apply(file, &root).map_err(failed)?;
    version::write_version(
        &game_dir.join(patch.repository.version_file()),
        patch.version,
    )?;
    fs::remove_file(file)?;
    Ok(())
}

/// Whether `game/ffxiv_dx11.exe` of this installation (or any copy of it) is running.
pub fn game_running(game_dir: &Path) -> bool {
    running_impl(&game_dir.join("game/ffxiv_dx11.exe"))
}

#[cfg(windows)]
fn running_impl(exe: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    // Windows keeps a running image open; asking for exclusive write access fails while it runs.
    match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(exe)
    {
        Ok(_) => false,
        Err(error) => error.raw_os_error() == Some(ERROR_SHARING_VIOLATION),
    }
}

#[cfg(target_os = "linux")]
fn running_impl(_: &Path) -> bool {
    // Under Proton the file is not locked; look for the Windows command line instead.
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|b| b.is_ascii_digit())
            && fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                cmdline
                    .split(|&b| b == 0)
                    .any(|arg| arg.to_ascii_lowercase().ends_with(b"ffxiv_dx11.exe"))
            })
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn running_impl(_: &Path) -> bool {
    // Wine does not lock the file either; pgrep sees the Windows path in the process arguments.
    std::process::Command::new("/usr/bin/pgrep")
        .args(["-f", "ffxiv_dx11.exe"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Read;
    use zipatch::tests::{Builder, snapshot};

    /// fsync is slow on network disks; tmpfs keeps property tests fast where it exists.
    pub(crate) fn scratch() -> PathBuf {
        let shm = Path::new("/dev/shm");
        if shm.is_dir() {
            shm.to_owned()
        } else {
            std::env::temp_dir()
        }
    }

    fn plenty(_: &Path) -> io::Result<u64> {
        Ok(u64::MAX)
    }

    /// Serves patches by URL; a URL listed in `broken` drops every connection.
    struct Server {
        files: HashMap<String, Vec<u8>>,
        broken: Mutex<Vec<String>>,
        requests: Mutex<Vec<(String, u64)>>,
    }

    impl Source for Server {
        fn open(
            &self,
            patch: &PatchFile,
            from: u64,
        ) -> Result<(Box<dyn Read + '_>, bool), PatchError> {
            self.requests
                .lock()
                .unwrap()
                .push((patch.name.clone(), from));
            if self.broken.lock().unwrap().contains(&patch.url) {
                return Err(PatchError::Network("connection refused".into()));
            }
            let bytes = self.files[&patch.url][from as usize..].to_vec();
            Ok((Box::new(io::Cursor::new(bytes)), true))
        }
    }

    fn patch(repository: Repository, version: &str, bytes: &[u8]) -> PatchFile {
        let mut file = download::tests::patch_for(bytes, 64);
        file.repository = repository;
        file.version = version.parse().unwrap();
        file.name = format!("D{version}.patch");
        file.url = format!("https://patch-dl.ffxiv.com.tw/{repository}/{}", file.name);
        file
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        game_dir: PathBuf,
        catalog: Vec<PatchFile>,
        server: Server,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir_in(scratch()).unwrap();
        let game_dir = dir.path().join("FINAL FANTASY XIV TC");
        fs::create_dir_all(game_dir.join("game/sqpack/ex1")).unwrap();
        fs::write(game_dir.join("game/ffxivgame.ver"), "2026.11.02.0000.0000").unwrap();
        fs::write(game_dir.join("game/ffxiv_dx11.exe"), "MZ").unwrap();
        fs::write(
            game_dir.join("game/sqpack/ex1/ex1.ver"),
            "2026.08.31.0000.0000",
        )
        .unwrap();
        let names = [
            (Repository::Game, "2026.11.05.0000.0000"),
            (Repository::Expansion(1), "2026.10.26.0000.0000"),
            (Repository::Expansion(1), "2026.11.05.0000.0000"),
        ];
        let mut files = HashMap::new();
        let mut catalog = Vec::new();
        for ((repository, version), bytes) in names.into_iter().zip(patch_bytes()) {
            let file = patch(repository, version, &bytes);
            files.insert(file.url.clone(), bytes);
            catalog.push(file);
        }
        let server = Server {
            files,
            broken: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
        };
        Fixture {
            _dir: dir,
            game_dir,
            catalog,
            server,
        }
    }

    fn patch_bytes() -> Vec<Vec<u8>> {
        vec![
            Builder::new().add_data(0, 0, b"game", 0).finish(),
            Builder::new().add_data(0x0100, 0, b"ex1-a", 0).finish(),
            Builder::new()
                .add_data(0x0100, 1, b"ex1-b", 0)
                .add_file("/movie/ex1/new.bk2", 0, &[9; 3000], true)
                .finish(),
        ]
    }

    /// Behaves like the server: lists what is newer than each installed repository.
    fn lister(
        catalog: &[PatchFile],
    ) -> impl FnMut(&InstalledVersions) -> Result<Vec<PatchFile>, PatchError> + '_ {
        move |installed| {
            Ok(catalog
                .iter()
                .filter(|p| p.version > installed.get(p.repository))
                .cloned()
                .collect())
        }
    }

    #[test]
    fn installs_in_order_commits_versions_and_cleans_the_cache() {
        let f = fixture();
        let mut events = Vec::new();
        install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &|_| false,
            &plenty,
            &mut |p| events.push(p),
        )
        .unwrap();

        let installed = InstalledVersions::read(&f.game_dir).unwrap();
        assert_eq!(installed.game.unwrap().to_string(), "2026.11.05.0000.0000");
        assert_eq!(
            installed.get(Repository::Expansion(1)).to_string(),
            "2026.11.05.0000.0000"
        );
        let dat = fs::read(f.game_dir.join("game/sqpack/ex1/0a0100.win32.dat0")).unwrap();
        assert_eq!(&dat[..5], b"ex1-a");
        assert_eq!(&dat[128..133], b"ex1-b");
        assert_eq!(
            fs::read(f.game_dir.join("game/movie/ex1/new.bk2")).unwrap(),
            vec![9; 3000]
        );
        assert!(!f.game_dir.join(CACHE_DIR).exists());

        let applied: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                PatchProgress::Applying {
                    index,
                    downloaded,
                    total,
                    ..
                } => Some((*index, *downloaded == *total)),
                _ => None,
            })
            .collect();
        assert_eq!(applied, [(0, false), (1, false), (2, true)]);
        assert_eq!(events.first(), Some(&PatchProgress::Checking));
    }

    #[test]
    fn a_failed_download_keeps_applied_patches_and_a_rerun_finishes() {
        let f = fixture();
        f.server
            .broken
            .lock()
            .unwrap()
            .push(f.catalog[2].url.clone());
        let error = install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &|_| false,
            &plenty,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, PatchError::Network(_)));
        let installed = InstalledVersions::read(&f.game_dir).unwrap();
        assert_eq!(installed.game.unwrap().to_string(), "2026.11.05.0000.0000");
        assert_eq!(
            installed.get(Repository::Expansion(1)).to_string(),
            "2026.10.26.0000.0000"
        );

        f.server.broken.lock().unwrap().clear();
        f.server.requests.lock().unwrap().clear();
        install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &|_| false,
            &plenty,
            &mut |_| {},
        )
        .unwrap();
        let requests = f.server.requests.lock().unwrap().clone();
        assert_eq!(requests, [(f.catalog[2].name.clone(), 0)]);
        assert_eq!(
            InstalledVersions::read(&f.game_dir)
                .unwrap()
                .get(Repository::Expansion(1))
                .to_string(),
            "2026.11.05.0000.0000"
        );
    }

    #[test]
    fn an_interrupted_apply_is_redone_from_the_cached_file() {
        let clean = fixture();
        install_with(
            &clean.game_dir,
            &mut lister(&clean.catalog),
            &clean.server,
            &|_| false,
            &plenty,
            &mut |_| {},
        )
        .unwrap();

        // The game "starts" right before the last patch is applied: nothing of it may be written.
        let f = fixture();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let running = |_: &Path| calls.fetch_add(1, Ordering::Relaxed) >= 3;
        let error = install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &running,
            &plenty,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, PatchError::GameRunning));
        assert_eq!(
            InstalledVersions::read(&f.game_dir)
                .unwrap()
                .get(Repository::Expansion(1))
                .to_string(),
            "2026.10.26.0000.0000"
        );
        assert!(!f.game_dir.join("game/movie/ex1/new.bk2").exists());

        f.server.requests.lock().unwrap().clear();
        install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &|_| false,
            &plenty,
            &mut |_| {},
        )
        .unwrap();
        assert!(
            f.server.requests.lock().unwrap().is_empty(),
            "cached file reused"
        );
        assert_eq!(snapshot(&f.game_dir), snapshot(&clean.game_dir));
    }

    #[test]
    fn refuses_to_patch_while_the_game_runs_or_without_an_installation() {
        let f = fixture();
        let error = install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &|_| true,
            &plenty,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, PatchError::GameRunning));
        assert!(f.server.requests.lock().unwrap().is_empty());

        let empty = tempfile::tempdir().unwrap();
        let error = begin(empty.path(), false).unwrap_err();
        assert!(matches!(error, PatchError::NotInstalled(_)));
        let error = install_with(
            empty.path(),
            &mut lister(&f.catalog),
            &f.server,
            &|_| false,
            &plenty,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, PatchError::NotInstalled(_)));
        let error = check(&PatchRequest {
            region: Region::Global,
            game_dir: f.game_dir.clone(),
            install_game: false,
        })
        .unwrap_err();
        assert!(matches!(
            error,
            PatchError::UnsupportedRegion(Region::Global)
        ));
    }

    #[test]
    fn a_short_disk_fails_before_any_download() {
        let f = fixture();
        let error = install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &|_| false,
            &|_| Ok(1 << 29),
            &mut |_| {},
        )
        .unwrap_err();
        let PatchError::NoSpace { needed, free } = error else {
            panic!("expected NoSpace, got {error:?}");
        };
        assert_eq!(free, 1 << 29);
        assert!(needed > 1 << 30);
        assert_eq!(
            PatchError::NoSpace {
                needed: 5 << 29,
                free: 3 << 29
            }
            .to_string(),
            "磁碟空間不足：更新約需 2.5 GB，但遊戲資料夾所在的磁碟只剩 1.5 GB"
        );
        assert!(f.server.requests.lock().unwrap().is_empty());
        assert!(!f.game_dir.join(CACHE_DIR).exists());

        let error = install_with(
            &f.game_dir,
            &mut lister(&f.catalog),
            &f.server,
            &|_| false,
            &|_| Err(io::Error::other("statvfs failed")),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, PatchError::Io(_)));
    }

    #[test]
    fn classifies_game_folders_and_refuses_unrelated_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(state(&root.join("new")).unwrap(), InstallState::Empty);
        assert!(matches!(
            state(&root.join("missing/new")),
            Err(PatchError::NotInstalled(_))
        ));
        assert!(matches!(
            state(Path::new("relative")),
            Err(PatchError::NotInstalled(_))
        ));
        assert_eq!(state(root).unwrap(), InstallState::Empty);
        fs::create_dir_all(root.join(".aetheryte")).unwrap();
        fs::write(root.join(TEST_SERVER_FILE), "http://127.0.0.1:1").unwrap();
        fs::write(root.join(".DS_Store"), "").unwrap();
        assert_eq!(state(root).unwrap(), InstallState::Empty);
        fs::write(root.join("notes.txt"), "mine").unwrap();
        let error = state(root).unwrap_err();
        assert!(matches!(error, PatchError::NotEmpty(_)));
        assert!(error.to_string().contains("不是遊戲安裝資料夾"));
        assert!(matches!(begin(root, true), Err(PatchError::NotEmpty(_))));
        assert!(!root.join(INSTALLING_MARKER).exists());
        fs::create_dir_all(root.join("game")).unwrap();
        fs::write(root.join("game/ffxivgame.ver"), "2026.11.05.0000.0000").unwrap();
        assert_eq!(state(root).unwrap(), InstallState::Installed);
        fs::write(root.join(INSTALLING_MARKER), "").unwrap();
        assert_eq!(state(root).unwrap(), InstallState::Installing);
    }

    #[test]
    fn installs_from_scratch_and_a_crash_resumes_as_installing() {
        let f = fixture();
        let dir = tempfile::tempdir_in(scratch()).unwrap();
        let game_dir = dir.path().join("FINAL FANTASY XIV TC");
        assert!(matches!(
            begin(&game_dir, false),
            Err(PatchError::NotInstalled(_))
        ));
        begin(&game_dir, true).unwrap();
        assert_eq!(state(&game_dir).unwrap(), InstallState::Installing);

        // The connection drops on the second patch, after the first one was applied.
        f.server
            .broken
            .lock()
            .unwrap()
            .push(f.catalog[1].url.clone());
        let install = || {
            install_with(
                &game_dir,
                &mut lister(&f.catalog),
                &f.server,
                &|_| false,
                &plenty,
                &mut |_| {},
            )
        };
        assert!(matches!(install(), Err(PatchError::Network(_))));
        assert_eq!(state(&game_dir).unwrap(), InstallState::Installing);
        let partial = installed(&game_dir).unwrap();
        assert_eq!(partial.game, Some(f.catalog[0].version));
        assert!(partial.expansions.is_empty());

        f.server.broken.lock().unwrap().clear();
        begin(&game_dir, true).unwrap();
        install().unwrap();
        assert_eq!(state(&game_dir).unwrap(), InstallState::Installed);
        assert!(!game_dir.join(INSTALLING_MARKER).exists());
        assert!(!game_dir.join(CACHE_DIR).exists());
        let done = installed(&game_dir).unwrap();
        assert_eq!(done.get(Repository::Expansion(1)), f.catalog[2].version);
        assert!(game_dir.join("game/movie/ex1/new.bk2").is_file());
    }

    #[test]
    fn recognises_appdata_paths_whatever_their_spelling() {
        let root = Path::new(r"C:\Users\Ada\AppData\Local");
        for inside in [
            r"C:\Users\Ada\AppData\Local",
            r"c:\users\ada\appdata\local\Games\FFXIV",
            "C:/Users/Ada/AppData/Local/Packages/x/LocalCache",
            r"C:\Users\Ada\AppData\Local\",
        ] {
            assert!(windows_path_within(Path::new(inside), root), "{inside}");
        }
        for outside in [
            r"C:\Users\Ada\AppData\LocalLow\x",
            r"D:\Games\FFXIV",
            r"C:\Users",
        ] {
            assert!(!windows_path_within(Path::new(outside), root), "{outside}");
        }
        assert!(!windows_path_within(Path::new(r"C:\x"), Path::new("")));
    }

    #[test]
    fn measures_speed_over_the_last_ten_seconds() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut meter = Meter::default();
        assert_eq!(meter.record(at(0), 0), 0);
        assert_eq!(meter.record(at(0) + Duration::from_millis(500), 500), 0);
        assert_eq!(meter.record(at(2), 2_000), 1_000);
        assert_eq!(meter.record(at(10), 10_000), 1_000);
        // A stall from 10 s on: samples older than ten seconds leave the window.
        assert_eq!(meter.record(at(15), 10_000), 8_000 / 13);
        assert_eq!(meter.record(at(25), 10_000), 0);
    }

    #[test]
    fn stops_when_the_server_never_settles() {
        let f = fixture();
        let mut always = |_: &InstalledVersions| Ok(vec![f.catalog[0].clone()]);
        let error = install_with(
            &f.game_dir,
            &mut always,
            &f.server,
            &|_| false,
            &plenty,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, PatchError::BadList(_)));
    }

    #[test]
    fn only_a_loopback_file_in_the_game_folder_overrides_the_servers() {
        let dir = tempfile::tempdir().unwrap();
        let request = PatchRequest {
            region: Region::Taiwan,
            game_dir: dir.path().into(),
            install_game: false,
        };
        assert_eq!(endpoints(&request).unwrap(), taiwan::endpoints());
        assert!(taiwan::endpoints().https);

        fs::create_dir_all(dir.path().join(".aetheryte")).unwrap();
        let file = dir.path().join(TEST_SERVER_FILE);
        fs::write(&file, "http://127.0.0.1:47123\n").unwrap();
        let local = endpoints(&request).unwrap();
        assert_eq!(local.check_base, "http://127.0.0.1:47123");
        assert_eq!((local.download_port, local.https), (Some(47123), false));

        for bad in [
            "https://127.0.0.1:47123",
            "http://127.0.0.1",
            "http://localhost:47123",
            "http://10.0.0.2:47123",
            "http://patch-dl.ffxiv.com.tw:80",
            "http://user@127.0.0.1:47123",
            "http://127.0.0.1:47123/elsewhere",
            "not a url",
        ] {
            fs::write(&file, bad).unwrap();
            assert!(
                matches!(endpoints(&request), Err(PatchError::BadList(_))),
                "{bad}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sees_a_process_running_the_game_executable() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 5", r"Z:\FFXIV\game\ffxiv_dx11.exe"])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let seen = game_running(dir.path());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(seen);
    }
}
