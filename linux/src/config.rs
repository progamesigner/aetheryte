//! config.json: settings per region, the saved accounts and launcher-wide state.

use std::collections::BTreeMap;

use aetheryte_core::graphics::Graphics;
use serde::{Deserialize, Serialize};

/// The only region with a launcher so far; the UI offers no other.
pub const REGION: &str = "tw";

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub region: String,
    pub regions: BTreeMap<String, RegionConfig>,
    pub accounts: Vec<Account>,
    /// A theme id from the core; empty follows the system.
    pub theme: String,
    /// A language tag from the core; empty follows the system.
    pub language: String,
    /// The last update check that read a verified manifest, in ISO 8601 UTC.
    #[serde(rename = "lastUpdateCheck")]
    pub last_update_check: String,
    /// Kept for this computer only; every region and profile uses it.
    pub graphics: Graphics,
    // Before 0.4.0 Taiwan's settings sat at the top; load moves them under regions.tw.
    #[serde(skip_serializing)]
    game_dir: String,
    #[serde(skip_serializing)]
    sync_dir: String,
    #[serde(rename = "defaultUserDir", skip_serializing)]
    default_user_dir: String,
    #[serde(skip_serializing)]
    profile: String,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct RegionConfig {
    pub game_dir: String,
    pub sync_dir: String,
    /// The settings folder used without a profile; empty is the region's default folder.
    pub default_user_dir: String,
    /// The saved profile; empty is 預設. A link or --profile overrides it for one run.
    pub profile: String,
    /// The account picked last, by id; empty when none.
    pub account: String,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct Account {
    pub id: String,
    pub region: String,
    pub name: String,
    pub email: String,
    /// The password is in the system keyring; the config never holds it.
    #[serde(rename = "savedPassword")]
    pub saved_password: bool,
    /// The one-time password key is in the keyring too; off unless the user accepted the risk.
    #[serde(rename = "savedTotp")]
    pub saved_totp: bool,
}

impl Account {
    /// What the account menu shows: the name, else the email.
    pub fn label(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.email
        } else {
            &self.name
        }
    }
}

impl Config {
    /// A missing or unreadable file starts over, as before 0.4.0.
    pub fn load(bytes: Option<&[u8]>) -> Self {
        let mut config: Config = bytes
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or_default();
        if config.region.is_empty() {
            config.region = REGION.to_owned();
        }
        let legacy = RegionConfig {
            game_dir: std::mem::take(&mut config.game_dir),
            sync_dir: std::mem::take(&mut config.sync_dir),
            default_user_dir: std::mem::take(&mut config.default_user_dir),
            profile: std::mem::take(&mut config.profile),
            account: String::new(),
        };
        if legacy != RegionConfig::default() {
            config.regions.entry(REGION.to_owned()).or_insert(legacy);
        }
        config
    }

    pub fn here(&self) -> &RegionConfig {
        static EMPTY: RegionConfig = RegionConfig {
            game_dir: String::new(),
            sync_dir: String::new(),
            default_user_dir: String::new(),
            profile: String::new(),
            account: String::new(),
        };
        self.regions.get(&self.region).unwrap_or(&EMPTY)
    }

    pub fn here_mut(&mut self) -> &mut RegionConfig {
        self.regions.entry(self.region.clone()).or_default()
    }

    /// This region's accounts, in the order they were added.
    pub fn accounts_here(&self) -> impl Iterator<Item = &Account> {
        self.accounts.iter().filter(|a| a.region == self.region)
    }

    pub fn account(&self, id: &str) -> Option<&Account> {
        self.accounts_here().find(|a| a.id == id)
    }

    /// The account picked last, if it still exists.
    pub fn selected(&self) -> Option<&Account> {
        self.account(&self.here().account)
    }

    /// Adds an account to this region and picks it.
    pub fn add_account(&mut self, id: String, name: &str, email: &str) {
        self.accounts.push(Account {
            id: id.clone(),
            region: self.region.clone(),
            name: name.trim().to_owned(),
            email: email.trim().to_owned(),
            saved_password: false,
            saved_totp: false,
        });
        self.here_mut().account = id;
    }

    /// Picks the account with this email; when there is none, adds one holding only the email.
    pub fn remember_account(&mut self, id: String, email: &str) {
        let email = email.trim();
        if email.is_empty() {
            return;
        }
        let known = self
            .accounts_here()
            .find(|a| a.email.eq_ignore_ascii_case(email))
            .map(|a| a.id.clone());
        match known {
            Some(known) => self.here_mut().account = known,
            None => self.add_account(id, "", email),
        }
    }

    /// False when no such account exists here.
    pub fn edit_account(&mut self, id: &str, name: &str, email: &str) -> bool {
        match self.account_mut(id) {
            Some(account) => {
                account.name = name.trim().to_owned();
                account.email = email.trim().to_owned();
                true
            }
            None => false,
        }
    }

    pub fn account_mut(&mut self, id: &str) -> Option<&mut Account> {
        let region = self.region.clone();
        self.accounts
            .iter_mut()
            .find(|a| a.id == id && a.region == region)
    }

    /// Removing the picked account picks none.
    pub fn remove_account(&mut self, id: &str) {
        let region = self.region.clone();
        self.accounts
            .retain(|a| !(a.id == id && a.region == region));
        if self.here().account == id {
            self.here_mut().account.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_pre_0_4_settings_under_taiwan_and_keeps_the_rest() {
        let old = br#"{"game_dir":"/g","sync_dir":"/s","defaultUserDir":"/u","profile":"main",
            "lastUpdateCheck":"2026-12-20T02:46:33Z"}"#;
        let config = Config::load(Some(old));
        assert_eq!(config.region, "tw");
        assert_eq!(
            config.here(),
            &RegionConfig {
                game_dir: "/g".into(),
                sync_dir: "/s".into(),
                default_user_dir: "/u".into(),
                profile: "main".into(),
                account: String::new(),
            }
        );
        assert_eq!(config.last_update_check, "2026-12-20T02:46:33Z");
        let saved: serde_json::Value = serde_json::to_value(&config).unwrap();
        assert_eq!(saved["regions"]["tw"]["gameDir"], "/g");
        assert!(saved.get("game_dir").is_none() && saved.get("profile").is_none());
        // Saved and loaded again, nothing moves twice.
        let again = Config::load(Some(&serde_json::to_vec(&config).unwrap()));
        assert_eq!(again.here(), config.here());
    }

    #[test]
    fn graphics_start_unchanged_and_are_kept() {
        let mut config = Config::load(Some(br#"{"region":"tw"}"#));
        assert_eq!(config.graphics, Graphics::default());
        assert!(config.graphics.game_mode);
        config.graphics.frame_limit = 60;
        config.graphics.hud = true;
        config.graphics.game_mode = false;
        let again = Config::load(Some(&serde_json::to_vec(&config).unwrap()));
        assert_eq!(again.graphics, config.graphics);
    }

    #[test]
    fn a_new_or_broken_file_starts_empty_in_taiwan() {
        for bytes in [None, Some(&b"not json"[..])] {
            let config = Config::load(bytes);
            assert_eq!(config.region, "tw");
            assert_eq!(config.here(), &RegionConfig::default());
            assert!(config.regions.is_empty() && config.accounts.is_empty());
        }
    }

    #[test]
    fn remembers_a_login_by_email_once_and_picks_it() {
        let mut config = Config::load(None);
        config.remember_account("x".into(), " ");
        assert!(config.accounts.is_empty());

        config.remember_account("a".into(), " a@example.com ");
        assert_eq!(
            config.selected(),
            Some(&Account {
                id: "a".into(),
                region: "tw".into(),
                email: "a@example.com".into(),
                ..Default::default()
            })
        );

        config.edit_account("a", "主帳號", "a@example.com");
        config.account_mut("a").unwrap().saved_password = true;
        config.remember_account("b".into(), "b@example.com");
        assert_eq!(config.selected().unwrap().id, "b");
        config.remember_account("c".into(), "A@Example.com");
        assert_eq!(config.accounts.len(), 2);
        let known = config.selected().unwrap();
        assert_eq!((known.id.as_str(), known.label()), ("a", "主帳號"));
        assert!(known.saved_password);
    }

    #[test]
    fn adds_edits_picks_and_removes_accounts_within_the_region() {
        let mut config = Config::load(None);
        config.add_account("a".into(), " 主帳號 ", "a@example.com ");
        config.add_account("b".into(), "", "b@example.com");
        assert_eq!(config.selected().unwrap().label(), "b@example.com");
        assert!(config.edit_account("a", "", "new@example.com"));
        assert!(!config.edit_account("x", "", ""));
        assert_eq!(config.account("a").unwrap().label(), "new@example.com");

        // Another region's account is neither listed nor touched here.
        config.accounts.push(Account {
            id: "g".into(),
            region: "global".into(),
            ..Default::default()
        });
        assert_eq!(config.accounts_here().count(), 2);
        config.remove_account("g");
        assert_eq!(config.accounts.len(), 3);

        config.remove_account("b");
        assert!(config.selected().is_none());
        assert_eq!(
            config
                .accounts_here()
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>(),
            ["a"]
        );
    }
}
