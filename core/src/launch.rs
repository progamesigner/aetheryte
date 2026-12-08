use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::region::{Region, UnsupportedRegion};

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
    pub use_wine: bool,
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
            req.profile = Some(value.clone());
            idx += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--profile=") {
            if value.is_empty() {
                return Err(LaunchParseError::MissingProfileValue);
            }
            req.profile = Some(value.to_string());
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
                req.profile = Some(value.into_owned());
            }
        }
        idx += 1;
    }

    Ok(req)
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
        Some(path) => Some(format_user_path(path, spec.use_wine)?),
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
    let resolved = prepare_game_launch(spec)?;
    let child = Command::new(&resolved.executable)
        .current_dir(&resolved.working_dir)
        .args(&resolved.args)
        .spawn()
        .map_err(LaunchError::Spawn)?;
    Ok(child.id())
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
        assert_eq!(cli, eq);
        assert_eq!(cli, url);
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
    fn formats_wine_user_path_with_z_drive() {
        let formatted = format_user_path(Path::new("/Users/me/ffxivConfig"), true).unwrap();
        assert_eq!(formatted, r"Z:\Users\me\ffxivConfig");
    }

    #[test]
    fn resolve_requires_existing_executable() {
        let err = resolve_game_launch(&LaunchSpec {
            region: Region::Taiwan,
            game_dir: PathBuf::from("/nonexistent/ffxiv"),
            user_path: None,
            session_id: "SID".into(),
            use_wine: false,
        })
        .unwrap_err();
        assert!(matches!(err, LaunchError::ExecutableNotFound(_)));
    }
}
