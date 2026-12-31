use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::graphics::{Graphics, Resolution};
use crate::proton::{ProtonError, ProtonLayout};
use crate::region::{Region, UnsupportedRegion};
use crate::runtime::Runtime;
use crate::wine::{WineError, WineLayout};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchRequest {
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LaunchSpec {
    #[serde(default)]
    pub region: Region,
    pub game_dir: PathBuf,
    #[serde(default)]
    pub user_path: Option<PathBuf>,
    pub session_id: String,
    #[serde(default)]
    pub runtime: Runtime,
    /// App data folder holding the Wine runtime and prefix; required for `WineMac` and `Proton`.
    #[serde(default)]
    pub data_dir: Option<PathBuf>,
    #[serde(default)]
    pub graphics: Graphics,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedLaunch {
    pub executable: PathBuf,
    pub working_dir: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LaunchParseError {
    #[error("missing value after --profile")]
    MissingProfileValue,
    #[error("profile names may only use letters, digits, '-' and '_': {0}")]
    InvalidProfile(String),
    #[error("invalid aetheryte URL: {0}")]
    InvalidUrl(String),
    #[error("unsupported aetheryte URL host: {0}")]
    UnsupportedUrlHost(String),
}

#[derive(Debug, Error)]
pub enum LaunchError {
    #[error(transparent)]
    UnsupportedRegion(#[from] UnsupportedRegion),
    #[error("missing session_id")]
    MissingSessionId,
    #[error("game executable not found: {0}")]
    ExecutableNotFound(PathBuf),
    #[error("user_path contains non-UTF-8 characters")]
    InvalidUserPath,
    #[error("failed to create user_path directory: {0}")]
    CreateUserPath(std::io::Error),
    #[error("failed to spawn game process: {0}")]
    Spawn(std::io::Error),
    #[error("failed to wait for game process: {0}")]
    Wait(std::io::Error),
    #[error("data_dir is required for the Wine or Proton runtime")]
    MissingDataDir,
    #[error("Wine runtime is not installed")]
    WineNotReady,
    #[error(transparent)]
    Wine(#[from] WineError),
    #[error(transparent)]
    Proton(#[from] ProtonError),
}

pub fn parse_launch_args(args: &[String]) -> Result<LaunchRequest, LaunchParseError> {
    let mut req = LaunchRequest::default();
    let mut idx = 0;

    while idx < args.len() {
        let arg = &args[idx];
        if arg == "--profile" {
            let value = args
                .get(idx + 1)
                .filter(|v| !v.is_empty())
                .ok_or(LaunchParseError::MissingProfileValue)?;
            req.profile = Some(checked_profile(value)?);
            idx += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--profile=") {
            if value.is_empty() {
                return Err(LaunchParseError::MissingProfileValue);
            }
            req.profile = Some(checked_profile(value)?);
            idx += 1;
            continue;
        }
        if arg.starts_with("aetheryte://") {
            let parsed =
                Url::parse(arg).map_err(|e| LaunchParseError::InvalidUrl(e.to_string()))?;
            let host = parsed.host_str().unwrap_or_default();
            if host != "launch" {
                return Err(LaunchParseError::UnsupportedUrlHost(host.to_string()));
            }
            if let Some((_, value)) = parsed
                .query_pairs()
                .find(|(k, v)| k == "profile" && !v.is_empty())
            {
                req.profile = Some(checked_profile(&value)?);
            }
        }
        idx += 1;
    }

    Ok(req)
}

/// Profiles name folders on disk and in the sync store, and URLs come from any web page.
fn checked_profile(name: &str) -> Result<String, LaunchParseError> {
    let plain = name.chars().count() <= 64
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_');
    if plain {
        Ok(name.to_owned())
    } else {
        Err(LaunchParseError::InvalidProfile(name.to_owned()))
    }
}

pub fn format_user_path(path: &Path, use_wine: bool) -> Result<String, LaunchError> {
    let raw = path.to_str().ok_or(LaunchError::InvalidUserPath)?;
    if use_wine {
        Ok(format!("Z:{}", raw.replace('/', "\\")))
    } else {
        Ok(raw.to_string())
    }
}

pub fn resolve_game_launch(spec: &LaunchSpec) -> Result<ResolvedLaunch, LaunchError> {
    if spec.session_id.trim().is_empty() {
        return Err(LaunchError::MissingSessionId);
    }
    let working_dir = spec.game_dir.join("game");
    let executable = working_dir.join("ffxiv_dx11.exe");
    if !executable.is_file() {
        return Err(LaunchError::ExecutableNotFound(executable));
    }
    let formatted_user_path = match spec.user_path.as_deref() {
        Some(path) => Some(format_user_path(path, spec.runtime != Runtime::Native)?),
        None => None,
    };
    let args = spec
        .region
        .build_game_args(spec.session_id.trim(), formatted_user_path.as_deref())?;
    Ok(ResolvedLaunch {
        executable,
        working_dir,
        args,
    })
}

pub fn prepare_game_launch(spec: &LaunchSpec) -> Result<ResolvedLaunch, LaunchError> {
    let resolved = resolve_game_launch(spec)?;
    if let Some(user_path) = spec.user_path.as_deref() {
        fs::create_dir_all(user_path).map_err(LaunchError::CreateUserPath)?;
    }
    Ok(resolved)
}

pub fn spawn_game(spec: &LaunchSpec) -> Result<u32, LaunchError> {
    let (mut cmd, _) = game_command(spec)?;
    let child = cmd.spawn().map_err(LaunchError::Spawn)?;
    Ok(child.id())
}

fn game_command(spec: &LaunchSpec) -> Result<(Command, Option<WineLayout>), LaunchError> {
    let resolved = prepare_game_launch(spec)?;
    let (mut cmd, layout) = match spec.runtime {
        Runtime::Native => (Command::new(&resolved.executable), None),
        Runtime::WineMac { arch } => {
            let data_dir = spec
                .data_dir
                .as_deref()
                .ok_or(LaunchError::MissingDataDir)?;
            let layout = WineLayout::new(data_dir);
            let build = crate::wine::WineBuild::for_arch(arch);
            if !layout.runtime_ready(build) || !layout.prefix_ready(build) {
                return Err(LaunchError::WineNotReady);
            }
            layout.apply_mac_driver(
                spec.graphics
                    .resolution
                    .map(|resolution| resolution == Resolution::Retina),
                spec.graphics.left_option_is_alt,
                spec.graphics.right_option_is_alt,
                spec.graphics.left_command_is_ctrl,
                spec.graphics.right_command_is_ctrl,
            )?;
            let mut cmd = if spec.graphics.game_mode {
                layout.game_mode_command(arch, &resolved.executable)?
            } else {
                layout.command(&resolved.executable)
            };
            // The game alone keeps Wine's err: lines for game.log; fixme: lines are noise.
            cmd.env("WINEDEBUG", "fixme-all");
            spec.graphics.apply_wine(&mut cmd);
            (cmd, Some(layout))
        }
        Runtime::Proton => {
            let data_dir = spec
                .data_dir
                .as_deref()
                .ok_or(LaunchError::MissingDataDir)?;
            let mut cmd = ProtonLayout::new(data_dir).command(&resolved.executable)?;
            spec.graphics.apply_proton(&mut cmd);
            (cmd, None)
        }
    };
    cmd.current_dir(&resolved.working_dir).args(&resolved.args);
    Ok((cmd, layout))
}

/// Runs the game to completion; returns its exit code once Wine has fully shut down.
///
/// Under Wine or Proton the run is logged to `<data dir>/logs/game.log` (the previous run kept as
/// `game.prev.log`); a log that cannot be opened never stops the launch.
pub fn run_game(spec: &LaunchSpec, on_started: &mut dyn FnMut(u32)) -> Result<i32, LaunchError> {
    let (mut cmd, layout) = game_command(spec)?;
    let log = match (&spec.runtime, spec.data_dir.as_deref()) {
        (Runtime::Native, _) | (_, None) => None,
        (_, Some(data_dir)) => GameLog::open(data_dir, spec.session_id.trim(), &cmd).ok(),
    };
    if log.is_some() {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let mut child = cmd.spawn().map_err(|err| {
        if let Some(log) = &log {
            log.line(&format!("spawn failed: {err}"));
        }
        LaunchError::Spawn(err)
    })?;
    let readers = log
        .as_ref()
        .map(|log| log.capture(&mut child))
        .unwrap_or_default();
    on_started(child.id());
    let status = child.wait().map_err(LaunchError::Wait)?;
    // The launcher process can exit before the game window does; wait for the whole prefix.
    let server = layout.map(|layout| layout.wait_server(Duration::from_secs(60 * 60 * 24)));
    if let Some(log) = &log {
        log.finish(
            readers,
            &status,
            server.as_ref().and_then(|result| result.as_ref().err()),
        );
    }
    server.transpose()?;
    Ok(status.code().unwrap_or(-1))
}

/// One Wine or Proton game run's log; the session id is replaced wherever it would appear.
#[derive(Clone)]
struct GameLog {
    file: Arc<Mutex<fs::File>>,
    secret: String,
}

impl GameLog {
    fn open(data_dir: &Path, secret: &str, cmd: &Command) -> std::io::Result<Self> {
        let dir = data_dir.join("logs");
        fs::create_dir_all(&dir)?;
        let path = dir.join("game.log");
        if path.exists() {
            fs::rename(&path, dir.join("game.prev.log"))?;
        }
        let log = Self {
            file: Arc::new(Mutex::new(fs::File::create(path)?)),
            secret: secret.to_string(),
        };
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| format!("{:?}", log.redact(&arg.to_string_lossy())))
            .collect();
        let mut env: Vec<String> = cmd
            .get_envs()
            .map(|(key, value)| {
                let value = value.map(|v| v.to_string_lossy()).unwrap_or_default();
                format!("{}={}", key.to_string_lossy(), log.redact(&value))
            })
            .collect();
        env.sort();
        log.line(&format!("started: {}", format_utc(unix_now())));
        log.line(&format!(
            "command: {:?} {}",
            cmd.get_program(),
            args.join(" ")
        ));
        if let Some(dir) = cmd.get_current_dir() {
            log.line(&format!("cwd: {}", dir.display()));
        }
        log.line(&format!("env: {}", env.join(" ")));
        log.line("--- wine output ---");
        Ok(log)
    }

    fn redact(&self, text: &str) -> String {
        if self.secret.is_empty() {
            text.to_string()
        } else {
            text.replace(&self.secret, "<redacted>")
        }
    }

    fn line(&self, text: &str) {
        let text = self.redact(text);
        if let Ok(mut file) = self.file.lock() {
            let _ = writeln!(file, "{text}");
        }
    }

    /// Copies the child's stdout and stderr into the log, line by line; each reader says when done.
    fn capture(&self, child: &mut Child) -> Vec<mpsc::Receiver<()>> {
        let streams: [Option<Box<dyn Read + Send>>; 2] = [
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        ];
        streams
            .into_iter()
            .flatten()
            .map(|stream| {
                let log = self.clone();
                let (done, finished) = mpsc::channel();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream);
                    let mut line = Vec::new();
                    while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                        log.line(String::from_utf8_lossy(&line).trim_end());
                        line.clear();
                    }
                    let _ = done.send(());
                });
                finished
            })
            .collect()
    }

    fn finish(
        &self,
        readers: Vec<mpsc::Receiver<()>>,
        status: &ExitStatus,
        server: Option<&WineError>,
    ) {
        // A Wine helper can hold the pipes after the game; the log is not worth blocking on.
        for finished in readers {
            let _ = finished.recv_timeout(Duration::from_secs(2));
        }
        if let Some(err) = server {
            self.line(&format!("wineserver: {err}"));
        }
        self.line(&format!(
            "--- ended: {} ({status}) ---",
            format_utc(unix_now())
        ));
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// `YYYY-MM-DDThh:mm:ssZ`, using Howard Hinnant's days-to-civil conversion.
fn format_utc(secs: u64) -> String {
    let (days, time) = (secs / 86_400, secs % 86_400);
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3_600,
        time % 3_600 / 60,
        time % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_and_url_scheme_identically() {
        let cli = parse_launch_args(&["--profile".into(), "raider".into()]).unwrap();
        let eq = parse_launch_args(&["--profile=raider".into()]).unwrap();
        let url = parse_launch_args(&["aetheryte://launch?profile=raider".into()]).unwrap();
        assert_eq!(cli.profile.as_deref(), Some("raider"));
        // Windows protocol activation passes the URL normalized with a slash before `?`.
        let windows = parse_launch_args(&["aetheryte://launch/?profile=raider".into()]).unwrap();
        assert_eq!(cli, eq);
        assert_eq!(cli, url);
        assert_eq!(cli, windows);
    }

    #[test]
    fn rejects_invalid_profile_flag_and_url() {
        assert_eq!(
            parse_launch_args(&["--profile".into()]),
            Err(LaunchParseError::MissingProfileValue)
        );
        assert_eq!(
            parse_launch_args(&["aetheryte://unknown?profile=a".into()]),
            Err(LaunchParseError::UnsupportedUrlHost("unknown".into()))
        );
    }

    #[test]
    fn rejects_profile_names_that_are_not_plain_folder_names() {
        for bad in [
            "..",
            "../x",
            "a/b",
            r"a\b",
            ".hidden",
            "C:",
            &"x".repeat(65),
        ] {
            let query: String = url::form_urlencoded::byte_serialize(bad.as_bytes()).collect();
            let url = format!("aetheryte://launch?profile={query}");
            for args in [vec!["--profile".into(), bad.to_string()], vec![url]] {
                let err = Err(LaunchParseError::InvalidProfile(bad.into()));
                assert_eq!(parse_launch_args(&args), err);
            }
        }
        assert!(parse_launch_args(&["--profile=主角-2_b".into()]).is_ok());
    }

    #[test]
    fn formats_wine_user_path_with_z_drive() {
        let formatted = format_user_path(Path::new("/Users/me/ffxivConfig"), true).unwrap();
        assert_eq!(formatted, r"Z:\Users\me\ffxivConfig");
    }

    /// A data folder whose Wine runtime is the given script and whose wineserver exits at once.
    #[cfg(unix)]
    fn fake_wine(directory: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let build = crate::wine::WineBuild::for_arch(crate::runtime::MacArch::X86_64Rosetta);
        let data = directory.join("data");
        let root = data.join("wine");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join(build.windows_dir)).unwrap();
        fs::write(root.join(build.windows_dir).join("ntdll.dll"), "").unwrap();
        fs::write(root.join(".aetheryte-runtime"), build.archive).unwrap();
        for (name, body) in [("wine", script), ("wineserver", "#!/bin/sh\nexit 0\n")] {
            let path = root.join("bin").join(name);
            fs::write(&path, body).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let unix = root.join("lib/wine/x86_64-unix");
        fs::create_dir_all(&unix).unwrap();
        fs::copy(root.join("bin/wine"), unix.join("wine")).unwrap();
        fs::write(unix.join("ntdll.so"), "").unwrap();
        let prefix = data.join("wineprefix");
        fs::create_dir_all(prefix.join("drive_c/windows/system32")).unwrap();
        fs::write(prefix.join(".aetheryte-prefix"), build.archive).unwrap();
        data
    }

    #[cfg(unix)]
    #[test]
    fn logs_wine_output_and_exit_code_without_the_session_id() {
        let directory = tempfile::tempdir().unwrap();
        // Echoing its arguments puts the session id in Wine's own output, which must not leak either.
        let data = fake_wine(
            directory.path(),
            "#!/bin/sh\necho \"err:fake:boom $*\" >&2\necho out-line\nexit 3\n",
        );
        let game_dir = directory.path().join("game dir");
        fs::create_dir_all(game_dir.join("game")).unwrap();
        fs::write(game_dir.join("game/ffxiv_dx11.exe"), "").unwrap();
        let spec = LaunchSpec {
            region: Region::Taiwan,
            game_dir,
            user_path: None,
            session_id: "SECRET-SID-123".into(),
            runtime: Runtime::WineMac {
                arch: crate::runtime::MacArch::X86_64Rosetta,
            },
            data_dir: Some(data.clone()),
            graphics: Graphics::default(),
        };
        let mut started = None;
        assert_eq!(run_game(&spec, &mut |pid| started = Some(pid)).unwrap(), 3);
        assert!(started.is_some());

        let log = fs::read_to_string(data.join("logs/game.log")).unwrap();
        for expected in [
            "started: ",
            "ffxiv_dx11.exe",
            "DEV.TestSID=<redacted>",
            "WINEDEBUG=fixme-all",
            "WINEPREFIX=",
            "err:fake:boom",
            "out-line",
            "exit status: 3",
        ] {
            assert!(log.contains(expected), "missing {expected:?} in:\n{log}");
        }
        assert!(!log.contains("SECRET-SID-123"), "session id leaked:\n{log}");
        assert!(!data.join("logs/game.prev.log").exists());

        run_game(&spec, &mut |_| {}).unwrap();
        let previous = fs::read_to_string(data.join("logs/game.prev.log")).unwrap();
        assert!(previous.contains("exit status: 3"));
        assert_eq!(
            previous.matches("started: ").count(),
            1,
            "each launch starts a new log"
        );
    }

    #[cfg(unix)]
    fn wine_request(directory: &Path, script: &str) -> LaunchSpec {
        let game_dir = directory.join("game");
        fs::create_dir_all(game_dir.join("game")).unwrap();
        fs::write(game_dir.join("game/ffxiv_dx11.exe"), "").unwrap();
        serde_json::from_value(serde_json::json!({
            "game_dir": game_dir,
            "session_id": "SID",
            "runtime": {"kind": "wine_mac", "arch": "x86_64_rosetta"},
            "data_dir": fake_wine(directory, script),
        }))
        .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn the_prefix_follows_the_resolution_before_the_game_starts() {
        let directory = tempfile::tempdir().unwrap();
        // Records what Wine is asked to run, and keeps the registry as `reg add` would.
        let mut spec = wine_request(
            directory.path(),
            "#!/bin/sh\necho \"$1 $2 $7\" >> \"$WINEPREFIX/calls\"\n\
             [ \"$1\" = reg ] && printf '[Software\\\\\\\\Wine\\\\\\\\Mac Driver] 1\\n\"RetinaMode\"=\"%s\"\\n' \"$7\" > \"$WINEPREFIX/user.reg\"\n\
             exit 0\n",
        );
        let prefix = spec.data_dir.as_ref().unwrap().join("wineprefix");
        let registry = prefix.join("user.reg");
        let untouched = spec.graphics;
        let mut calls = |graphics: Graphics| {
            let calls = prefix.join("calls");
            let _ = fs::remove_file(&calls);
            spec.graphics = graphics;
            run_game(&spec, &mut |_| {}).unwrap();
            let calls = fs::read_to_string(calls).unwrap();
            calls
                .lines()
                .map(|line| line.starts_with("reg add ").then(|| line[8..].to_owned()))
                .collect::<Vec<_>>()
        };
        let standard = serde_json::from_str(r#"{"resolution":"standard"}"#).unwrap();
        let retina = serde_json::from_str(r#"{"resolution":"retina"}"#).unwrap();
        let metalfx = serde_json::from_str(r#"{"resolution":"metalfx"}"#).unwrap();
        let other = serde_json::from_str(r#"{"frame_limit":60,"hud":true}"#).unwrap();

        assert_eq!(calls(untouched), [None]);
        assert!(!registry.exists());
        assert_eq!(calls(standard), [None]);
        assert_eq!(calls(retina), [Some("y".into()), None]);
        let existing = fs::read(&registry).unwrap();
        assert_eq!(calls(untouched), [None]);
        assert_eq!(calls(other), [None]);
        assert_eq!(fs::read(&registry).unwrap(), existing);
        assert_eq!(calls(retina), [None]);
        assert_eq!(calls(standard), [Some("n".into()), None]);
        assert_eq!(calls(standard), [None]);
        assert_eq!(calls(retina), [Some("y".into()), None]);
        assert_eq!(calls(metalfx), [Some("n".into()), None]);
    }

    #[cfg(unix)]
    #[test]
    fn maps_each_key_independently_and_leaves_unspecified_retina_alone() {
        let directory = tempfile::tempdir().unwrap();
        let mut spec = wine_request(
            directory.path(),
            "#!/bin/sh\necho \"$1 $5 $7\" >> \"$WINEPREFIX/calls\"\nexit 0\n",
        );
        let prefix = spec.data_dir.as_ref().unwrap().join("wineprefix");
        let registry = prefix.join("user.reg");
        let existing = "[Software\\\\Wine\\\\Mac Driver] 1\n\
            \"RetinaMode\"=\"y\"\n\
            \"LeftOptionIsAlt\"=\"n\"\n\
            \"RightOptionIsAlt\"=\"y\"\n\
            \"LeftCommandIsCtrl\"=\"y\"\n\
            \"RightCommandIsCtrl\"=\"n\"\n";
        fs::write(&registry, existing).unwrap();
        spec.graphics.left_option_is_alt = true;
        spec.graphics.right_option_is_alt = false;
        spec.graphics.left_command_is_ctrl = false;
        spec.graphics.right_command_is_ctrl = true;
        run_game(&spec, &mut |_| {}).unwrap();
        let calls = fs::read_to_string(prefix.join("calls")).unwrap();
        assert!(!calls.contains("RetinaMode"));
        for (name, value) in [
            ("LeftOptionIsAlt", "y"),
            ("RightOptionIsAlt", "n"),
            ("LeftCommandIsCtrl", "n"),
            ("RightCommandIsCtrl", "y"),
        ] {
            assert!(calls.contains(&format!("reg {name} {value}")), "{calls}");
        }
        assert_eq!(fs::read_to_string(registry).unwrap(), existing);
    }

    #[cfg(unix)]
    #[test]
    fn turning_off_key_mappings_reaches_a_prefix_that_never_saved_them() {
        let directory = tempfile::tempdir().unwrap();
        let mut spec = wine_request(
            directory.path(),
            "#!/bin/sh\necho \"$1 $5 $7\" >> \"$WINEPREFIX/calls\"\nexit 0\n",
        );
        spec.graphics.left_option_is_alt = false;
        spec.graphics.right_option_is_alt = false;
        spec.graphics.left_command_is_ctrl = false;
        spec.graphics.right_command_is_ctrl = false;
        run_game(&spec, &mut |_| {}).unwrap();
        let prefix = spec.data_dir.as_ref().unwrap().join("wineprefix");
        let calls = fs::read_to_string(prefix.join("calls")).unwrap();
        for name in [
            "LeftOptionIsAlt",
            "RightOptionIsAlt",
            "LeftCommandIsCtrl",
            "RightCommandIsCtrl",
        ] {
            assert!(calls.contains(&format!("reg {name} n")), "{calls}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn both_launch_paths_apply_explicit_resolution_only_when_starting() {
        let directory = tempfile::tempdir().unwrap();
        let mut spec = wine_request(directory.path(), "#!/bin/sh\nexit 1\n");
        spec.graphics = serde_json::from_str(r#"{"resolution":"retina"}"#).unwrap();
        prepare_game_launch(&spec).unwrap();
        assert!(matches!(
            run_game(&spec, &mut |_| panic!("game started")),
            Err(LaunchError::Wine(WineError::Command("reg add", _)))
        ));
        assert!(matches!(
            spawn_game(&spec),
            Err(LaunchError::Wine(WineError::Command("reg add", _)))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn logs_proton_output_and_exit_code_without_the_session_id() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let layout = crate::proton::tests::installed(directory.path());
        // umu-run echoes its arguments, so the session id reaches the output as well.
        let umu = layout.umu.join("umu-run");
        let script = "#!/bin/sh\necho \"err:fake:boom $*\" >&2\necho out-line\nexit 3\n";
        fs::write(&umu, script).unwrap();
        fs::set_permissions(&umu, fs::Permissions::from_mode(0o755)).unwrap();
        let game_dir = directory.path().join("game dir");
        fs::create_dir_all(game_dir.join("game")).unwrap();
        fs::write(game_dir.join("game/ffxiv_dx11.exe"), "").unwrap();
        let data = directory.path().to_path_buf();
        let spec = LaunchSpec {
            region: Region::Taiwan,
            game_dir,
            user_path: Some(directory.path().join("settings")),
            session_id: "SECRET-SID-123".into(),
            runtime: Runtime::Proton,
            data_dir: Some(data.clone()),
            graphics: Graphics::default(),
        };
        let mut started = None;
        assert_eq!(run_game(&spec, &mut |pid| started = Some(pid)).unwrap(), 3);
        assert!(started.is_some());

        let log = fs::read_to_string(data.join("logs/game.log")).unwrap();
        for expected in [
            "started: ",
            "umu-run",
            "ffxiv_dx11.exe",
            "DEV.TestSID=<redacted>",
            "PROTONPATH=",
            "cwd: ",
            "err:fake:boom",
            "out-line",
            "exit status: 3",
        ] {
            assert!(log.contains(expected), "missing {expected:?} in:\n{log}");
        }
        assert!(!log.contains("SECRET-SID-123"), "session id leaked:\n{log}");

        run_game(&spec, &mut |_| {}).unwrap();
        let previous = fs::read_to_string(data.join("logs/game.prev.log")).unwrap();
        assert!(previous.contains("exit status: 3"));
    }

    #[test]
    fn formats_utc_timestamps() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(1_797_442_925), "2026-12-16T17:42:05Z");
    }

    #[test]
    fn builds_proton_command_without_a_shell() {
        let directory = tempfile::tempdir().unwrap();
        let layout = crate::proton::tests::installed(directory.path());
        let game_dir = directory.path().join("game with spaces");
        fs::create_dir_all(game_dir.join("game")).unwrap();
        fs::write(game_dir.join("game/ffxiv_dx11.exe"), "").unwrap();
        let spec = LaunchSpec {
            region: Region::Taiwan,
            game_dir: game_dir.clone(),
            user_path: Some(directory.path().join("settings")),
            session_id: "SID".into(),
            runtime: Runtime::Proton,
            data_dir: Some(directory.path().into()),
            graphics: Graphics::default(),
        };
        let (command, wine) = game_command(&spec).unwrap();
        assert!(wine.is_none());
        assert_eq!(command.get_program(), layout.umu.join("umu-run"));
        assert_eq!(
            command.get_current_dir(),
            Some(game_dir.join("game").as_path())
        );
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[0], game_dir.join("game/ffxiv_dx11.exe"));
        assert!(
            args.iter()
                .any(|arg| arg.to_string_lossy().starts_with("UserPath=Z:"))
        );
        let env: std::collections::BTreeMap<_, _> = command.get_envs().collect();
        for (key, value) in [
            ("GAMEID", "0"),
            ("STORE", "none"),
            ("PROTON_VERB", "waitforexitandrun"),
        ] {
            assert_eq!(
                env[std::ffi::OsStr::new(key)],
                Some(std::ffi::OsStr::new(value))
            );
        }
        assert_eq!(
            env[std::ffi::OsStr::new("PROTONPATH")],
            Some(layout.proton.as_os_str())
        );
        assert_eq!(
            env[std::ffi::OsStr::new("WINEPREFIX")],
            Some(layout.prefix.as_os_str())
        );
        let mut missing = spec;
        missing.data_dir = None;
        assert!(matches!(
            game_command(&missing),
            Err(LaunchError::MissingDataDir)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn waits_for_umu_and_reports_its_exit_status() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let layout = crate::proton::tests::installed(directory.path());
        let runner = layout.umu.join("umu-run");
        fs::write(&runner, "#!/bin/sh\nsleep 0.1\nexit 7\n").unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir_all(directory.path().join("game")).unwrap();
        fs::write(directory.path().join("game/ffxiv_dx11.exe"), "").unwrap();
        let spec = LaunchSpec {
            region: Region::Taiwan,
            game_dir: directory.path().into(),
            user_path: None,
            session_id: "SID".into(),
            runtime: Runtime::Proton,
            data_dir: Some(directory.path().into()),
            graphics: Graphics::default(),
        };
        let mut started = Vec::new();
        let code = run_game(&spec, &mut |pid| started.push(pid)).unwrap();
        assert_eq!(code, 7);
        assert_eq!(started.len(), 1);
        assert!(started[0] > 0);
    }

    #[cfg(unix)]
    #[test]
    fn game_mode_wraps_wine_in_a_game_app_bundle() {
        let directory = tempfile::tempdir().unwrap();
        let data = fake_wine(directory.path(), "#!/bin/sh\nexit 0\n");
        let game_dir = directory.path().join("game");
        fs::create_dir_all(game_dir.join("game")).unwrap();
        fs::write(game_dir.join("game/ffxiv_dx11.exe"), "").unwrap();

        let mut spec = LaunchSpec {
            region: Region::Taiwan,
            game_dir,
            user_path: None,
            session_id: "SID".into(),
            runtime: Runtime::WineMac {
                arch: crate::runtime::MacArch::X86_64Rosetta,
            },
            data_dir: Some(data.clone()),
            graphics: Graphics::default(),
        };

        let root = data.join("wine");
        let macos = root.join("FINAL FANTASY XIV.app/Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        fs::hard_link(root.join("bin/wine"), macos.join("wine")).unwrap();
        let loader = root.join("lib/wine/x86_64-unix/wine");
        fs::write(&loader, "#!/bin/sh\nexit 42\n").unwrap();
        let (cmd, layout) = game_command(&spec).unwrap();
        let layout = layout.unwrap();
        assert_eq!(
            cmd.get_program(),
            layout.game_app_dir().join("Contents/MacOS/wine")
        );
        let plist = fs::read_to_string(layout.game_app_dir().join("Contents/Info.plist")).unwrap();
        assert!(plist.contains("public.app-category.games"));
        assert!(plist.contains("<key>LSSupportsGameMode</key>"));

        assert_eq!(
            fs::read(cmd.get_program()).unwrap(),
            fs::read(&loader).unwrap()
        );
        assert!(cmd.get_envs().any(|(key, value)| {
            key == "DYLD_LIBRARY_PATH" && value == Some(loader.parent().unwrap().as_os_str())
        }));
        assert!(
            cmd.get_envs()
                .any(|(key, value)| key == "WINELOADERNOEXEC" && value == Some("1".as_ref()))
        );
        assert_ne!(
            fs::read(root.join("bin/wine")).unwrap(),
            fs::read(&loader).unwrap()
        );
        spec.graphics.game_mode = false;
        let (cmd, _) = game_command(&spec).unwrap();
        assert_eq!(cmd.get_program(), layout.root.join("bin/wine"));
        assert!(
            !cmd.get_envs()
                .any(|(key, _)| key == "WINELOADERNOEXEC" || key == "DYLD_LIBRARY_PATH")
        );
    }

    #[test]
    fn resolve_requires_existing_executable() {
        let err = resolve_game_launch(&LaunchSpec {
            region: Region::Taiwan,
            game_dir: PathBuf::from("/nonexistent/ffxiv"),
            user_path: None,
            session_id: "SID".into(),
            runtime: Runtime::Native,
            data_dir: None,
            graphics: Graphics::default(),
        })
        .unwrap_err();
        assert!(matches!(err, LaunchError::ExecutableNotFound(_)));
    }
}
