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

#[cfg(test)]
mod tests {
    use super::*;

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
