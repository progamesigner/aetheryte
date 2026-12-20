use std::ffi::OsString;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const TAIWAN_LOGIN_BASE_URL: &str = "https://user.ffxiv.com.tw/api/login/";
const TAIWAN_LOBBY_HOST: &str = "neolobby01.ffxiv.com.tw";
const TAIWAN_LOBBY_PORT: &str = "54994";
const TAIWAN_GM_SERVER_HOST: &str = "frontier.ffxiv.com.tw";
const TAIWAN_SAVE_DATA_BANK_HOST: &str = "config-dl.ffxiv.com.tw";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    #[default]
    Taiwan,
    Global,
    China,
    Korea,
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("region not implemented yet: {0:?}")]
pub struct UnsupportedRegion(pub Region);

impl Region {
    /// The short name used in folder names and config keys.
    pub fn code(self) -> &'static str {
        match self {
            Region::Taiwan => "tw",
            Region::Global => "global",
            Region::China => "cn",
            Region::Korea => "kr",
        }
    }

    /// Where the region's official installer puts the game, or this platform's nearest
    /// equivalent; None for regions without patching.
    pub fn default_install_dir(self) -> Option<PathBuf> {
        let folder = match self {
            // The TC installer's TARGETDIR is [LocalAppDataFolder]FINAL FANTASY XIV TC.
            Region::Taiwan => "FINAL FANTASY XIV TC",
            _ => return None,
        };
        Some(user_data_dir(&|name| std::env::var_os(name))?.join(folder))
    }

    pub fn build_game_args(
        self,
        session_id: &str,
        user_path: Option<&str>,
    ) -> Result<Vec<String>, UnsupportedRegion> {
        match self {
            Region::Taiwan => {
                let mut args = vec![
                    format!("DEV.LobbyHost01={TAIWAN_LOBBY_HOST}"),
                    format!("DEV.LobbyPort01={TAIWAN_LOBBY_PORT}"),
                    format!("DEV.GMServerHost={TAIWAN_GM_SERVER_HOST}"),
                    format!("DEV.TestSID={session_id}"),
                    "SYS.resetConfig=0".to_string(),
                    format!("DEV.SaveDataBankHost={TAIWAN_SAVE_DATA_BANK_HOST}"),
                ];
                if let Some(path) = user_path {
                    args.push(format!("UserPath={path}"));
                }
                Ok(args)
            }
            other => Err(UnsupportedRegion(other)),
        }
    }
}

/// The per-user data folder: %LOCALAPPDATA% on Windows, Application Support on macOS, and
/// elsewhere the host's XDG data folder, even inside a Flatpak sandbox.
fn user_data_dir(env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| env(name).map(PathBuf::from).filter(|p| p.is_absolute());
    if cfg!(windows) {
        absolute("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        Some(absolute("HOME")?.join("Library/Application Support"))
    } else {
        // Flatpak points XDG_DATA_HOME into the sandbox and passes the host's own value, if the
        // host sets one, as HOST_XDG_DATA_HOME.
        let custom = if env("FLATPAK_ID").is_some() {
            absolute("HOST_XDG_DATA_HOME")
        } else {
            absolute("XDG_DATA_HOME")
        };
        custom.or_else(|| Some(absolute("HOME")?.join(".local/share")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn finds_the_host_data_folder_inside_and_outside_flatpak() {
        let dir = |vars: &[(&str, &str)]| {
            let vars: Vec<(String, OsString)> = vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.into()))
                .collect();
            user_data_dir(&|name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
        };
        let home = ("HOME", "/home/ada");
        assert_eq!(dir(&[home]), Some("/home/ada/.local/share".into()));
        assert_eq!(
            dir(&[home, ("XDG_DATA_HOME", "/data")]),
            Some("/data".into())
        );
        assert_eq!(
            dir(&[home, ("XDG_DATA_HOME", "relative")]),
            Some("/home/ada/.local/share".into())
        );
        let sandbox = ("XDG_DATA_HOME", "/home/ada/.var/app/x/data");
        let flatpak = ("FLATPAK_ID", "x");
        assert_eq!(
            dir(&[home, sandbox, flatpak]),
            Some("/home/ada/.local/share".into())
        );
        assert_eq!(
            dir(&[home, sandbox, flatpak, ("HOST_XDG_DATA_HOME", "/data")]),
            Some("/data".into())
        );
        assert_eq!(dir(&[]), None);
        assert_eq!(Region::Global.default_install_dir(), None);
        let taiwan = Region::Taiwan.default_install_dir().unwrap();
        assert!(taiwan.ends_with("FINAL FANTASY XIV TC"));
    }

    #[test]
    fn builds_taiwan_args_and_rejects_unimplemented_regions() {
        let with_path = Region::Taiwan
            .build_game_args("SID123", Some(r"C:\Users\me\FFXIV"))
            .unwrap();
        assert!(with_path.contains(&"DEV.LobbyHost01=neolobby01.ffxiv.com.tw".to_string()));
        assert!(with_path.contains(&"DEV.GMServerHost=frontier.ffxiv.com.tw".to_string()));
        assert!(with_path.contains(&"DEV.TestSID=SID123".to_string()));
        assert!(with_path.contains(&r"UserPath=C:\Users\me\FFXIV".to_string()));

        let default_args = Region::Taiwan.build_game_args("SID123", None).unwrap();
        assert_eq!(default_args.len(), 6);
        assert!(!default_args.iter().any(|a| a.starts_with("UserPath=")));

        assert_eq!(
            Region::Global.build_game_args("SID123", None),
            Err(UnsupportedRegion(Region::Global))
        );
    }
}
