use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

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
            (layout.command(&resolved.executable), Some(layout))
        }
        Runtime::Proton => {
            let data_dir = spec
                .data_dir
                .as_deref()
                .ok_or(LaunchError::MissingDataDir)?;
            (
                ProtonLayout::new(data_dir).command(&resolved.executable)?,
                None,
            )
        }
    };
    cmd.current_dir(&resolved.working_dir).args(&resolved.args);
    Ok((cmd, layout))
}

/// Runs the game to completion; returns its exit code once Wine has fully shut down.
pub fn run_game(spec: &LaunchSpec, on_started: &mut dyn FnMut(u32)) -> Result<i32, LaunchError> {
    let (mut cmd, layout) = game_command(spec)?;
    let mut child = cmd.spawn().map_err(LaunchError::Spawn)?;
    on_started(child.id());
    let status = child.wait().map_err(LaunchError::Wait)?;
    if let Some(layout) = layout {
        // The launcher process can exit before the game window does; wait for the whole prefix.
        layout.wait_server(std::time::Duration::from_secs(60 * 60 * 24))?;
    }
    Ok(status.code().unwrap_or(-1))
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
        };
        let mut started = Vec::new();
        let code = run_game(&spec, &mut |pid| started.push(pid)).unwrap();
        assert_eq!(code, 7);
        assert_eq!(started.len(), 1);
        assert!(started[0] > 0);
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
        })
        .unwrap_err();
        assert!(matches!(err, LaunchError::ExecutableNotFound(_)));
    }
}
