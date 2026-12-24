//! The words of the interface in every language, one file each, and messages that any of them can show.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::auth::AuthError;
use crate::feeds::FeedError;
use crate::launch::{LaunchError, LaunchParseError};
use crate::patch::PatchError;
use crate::patch::version::InvalidVersion;
use crate::proton::ProtonError;
use crate::secrets::SecretError;
use crate::sync::SyncError;
use crate::totp::TotpError;
use crate::update::UpdateError;
use crate::wine::WineError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "zh-TW")]
    Chinese,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "ja")]
    Japanese,
}

impl Language {
    /// In the order to offer them, after the choice that follows the system.
    pub const ALL: [Self; 3] = [Self::Chinese, Self::English, Self::Japanese];

    pub fn tag(self) -> &'static str {
        match self {
            Self::Chinese => "zh-TW",
            Self::English => "en",
            Self::Japanese => "ja",
        }
    }

    /// In the language itself, whatever the interface shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Chinese => "繁體中文",
            Self::English => "English",
            Self::Japanese => "日本語",
        }
    }

    /// The saved choice, or else what suits the system's language, such as `zh-Hant-TW` or `zh_TW.UTF-8`.
    pub fn choose(saved: Option<&str>, system: &str) -> Self {
        fn primary(tag: &str) -> &str {
            tag.split(['-', '_', '.']).next().unwrap_or_default()
        }
        let find = |suits: &dyn Fn(&str) -> bool| Self::ALL.into_iter().find(|l| suits(l.tag()));
        find(&|tag| Some(tag) == saved)
            .or_else(|| find(&|tag| primary(tag).eq_ignore_ascii_case(primary(system))))
            .unwrap_or(Self::English)
    }

    fn source(self) -> &'static str {
        match self {
            Self::Chinese => include_str!("text/zh-TW.json"),
            Self::English => include_str!("text/en.json"),
            Self::Japanese => include_str!("text/ja.json"),
        }
    }
}

/// The launchers that word some things their own way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Mac,
    Win,
    Linux,
}

const PLATFORMS: [(&str, Platform); 3] = [
    (".mac", Platform::Mac),
    (".win", Platform::Win),
    (".linux", Platform::Linux),
];

pub type Texts = HashMap<&'static str, &'static str>;

static SOURCES: LazyLock<[Texts; Language::ALL.len()]> = LazyLock::new(|| {
    Language::ALL.map(|lang| serde_json::from_str(lang.source()).expect("checked by a test"))
});

/// A platform's texts by key; `name.mac` becomes `name` there and is left out elsewhere.
pub fn texts(language: Language, platform: Platform) -> Texts {
    let source = &SOURCES[language as usize];
    let mut texts = Texts::new();
    for (&key, &text) in source {
        match PLATFORMS
            .iter()
            .find_map(|(suffix, of)| Some((key.strip_suffix(suffix)?, of)))
        {
            Some((key, of)) if *of == platform => {
                texts.insert(key, text);
            }
            Some(_) => {}
            // Whatever the order, the platform's own words win.
            None => {
                texts.entry(key).or_insert(text);
            }
        }
    }
    texts
}

/// Something to tell the player, kept as a key so that it follows a change of language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Message {
    /// Shown as it is: a name, a number or what a server said.
    Text(String),
    Key {
        key: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        args: BTreeMap<String, Message>,
    },
}

impl Message {
    pub fn key(key: &str) -> Self {
        Self::Key {
            key: key.to_owned(),
            args: BTreeMap::new(),
        }
    }

    pub fn with(mut self, name: &str, value: impl Into<Message>) -> Self {
        if let Self::Key { args, .. } = &mut self {
            args.insert(name.to_owned(), value.into());
        }
        self
    }

    pub fn internal(detail: impl fmt::Display) -> Self {
        Self::key("error.internal").with("detail", detail.to_string())
    }

    /// In the words of `texts`; an unknown key shows itself.
    pub fn show(&self, texts: &Texts) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Key { key, args } => {
                let text = texts.get(key.as_str()).copied().unwrap_or(key);
                fill(text, |name| args.get(name).map(|value| value.show(texts)))
            }
        }
    }
}

impl From<String> for Message {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Message {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

/// Puts values in place of `{name}` once, so a value that holds braces stays as it is.
fn fill(text: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}').map(|end| start + end) else {
            break;
        };
        out.push_str(&rest[..start]);
        match value(&rest[start + 1..end]) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..=end]),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

fn detail(key: &str, detail: impl fmt::Display) -> Message {
    Message::key(key).with("detail", detail.to_string())
}

impl From<&AuthError> for Message {
    fn from(error: &AuthError) -> Self {
        match error {
            AuthError::UnsupportedRegion(_) => Self::internal(error),
            AuthError::MissingField(_) => Self::key("error.login_field"),
            AuthError::InvalidOtp => Self::key("error.login_otp"),
            AuthError::Network(_) => Self::key("error.login_network"),
            AuthError::Http(status) => {
                Self::key("error.login_http").with("status", status.to_string())
            }
            AuthError::NoToken => Self::key("error.login_token"),
            AuthError::NoSession => Self::key("error.login_session"),
            AuthError::Rejected(reason) => Self::Text(reason.clone()),
        }
    }
}

impl From<&FeedError> for Message {
    fn from(error: &FeedError) -> Self {
        match error {
            FeedError::Network(_) => Self::key("error.network"),
            FeedError::UnsupportedRegion | FeedError::Parse(_) => Self::internal(error),
        }
    }
}

impl From<&SecretError> for Message {
    fn from(error: &SecretError) -> Self {
        match error {
            SecretError::Unavailable(_) => Self::key("secrets.missing"),
            SecretError::Failed(_) | SecretError::BadAccount(_) => Self::key("secrets.denied"),
            SecretError::Invalid(source) => source.into(),
        }
    }
}

impl From<&LaunchParseError> for Message {
    fn from(error: &LaunchParseError) -> Self {
        match error {
            LaunchParseError::MissingProfileValue => Self::key("error.profile_value"),
            LaunchParseError::InvalidProfile(_) => Self::key("profile.name_bad"),
            LaunchParseError::InvalidUrl(link) | LaunchParseError::UnsupportedUrlHost(link) => {
                Self::key("error.link_bad").with("link", link.as_str())
            }
        }
    }
}

impl From<&LaunchError> for Message {
    fn from(error: &LaunchError) -> Self {
        match error {
            LaunchError::UnsupportedRegion(_)
            | LaunchError::MissingSessionId
            | LaunchError::InvalidUserPath
            | LaunchError::Wait(_)
            | LaunchError::MissingDataDir => Self::internal(error),
            LaunchError::ExecutableNotFound(path) => {
                Self::key("login.exe_missing").with("path", path.display().to_string())
            }
            LaunchError::CreateUserPath(source) => detail("error.create_folder", source),
            LaunchError::Spawn(source) => detail("error.spawn", source),
            LaunchError::WineNotReady => Self::key("error.wine_missing"),
            LaunchError::Wine(source) => source.into(),
            LaunchError::Proton(source) => source.into(),
        }
    }
}

impl From<&PatchError> for Message {
    fn from(error: &PatchError) -> Self {
        // The binary gigabytes that Windows and most file managers call GB.
        let gigabytes = |bytes: &u64| format!("{:.1}", *bytes as f64 / f64::from(1 << 30));
        match error {
            PatchError::UnsupportedRegion(_) => Self::internal(error),
            PatchError::NotInstalled(path) => {
                Self::key("error.game_missing").with("path", path.display().to_string())
            }
            PatchError::GameRunning => Self::key("error.game_running"),
            PatchError::Network(source) => detail("error.patch_server", source),
            PatchError::BadList(source) => detail("error.patch_list", source),
            PatchError::Checksum { file, .. } => {
                Self::key("error.patch_verify").with("file", file.as_str())
            }
            PatchError::Apply { file, source } => {
                detail("error.patch_apply", source).with("file", file.as_str())
            }
            PatchError::NoSpace { needed, free } => Self::key("error.disk_space")
                .with("need", gigabytes(needed))
                .with("free", gigabytes(free)),
            PatchError::NotEmpty(path) => {
                Self::key("error.not_game_folder").with("path", path.display().to_string())
            }
            PatchError::Cancelled => Self::key("error.cancelled"),
            PatchError::Io(source) => source.into(),
        }
    }
}

/// The system words these itself.
impl From<&std::io::Error> for Message {
    fn from(error: &std::io::Error) -> Self {
        match error.get_ref().and_then(|inner| inner.downcast_ref()) {
            Some(InvalidVersion(version)) => {
                Self::key("error.game_version").with("version", version.as_str())
            }
            None => Self::Text(error.to_string()),
        }
    }
}

impl From<&WineError> for Message {
    fn from(error: &WineError) -> Self {
        match error {
            WineError::RosettaMissing => Self::key("runtime.rosetta"),
            WineError::MacosTooOld => Self::key("runtime.arm_needs"),
            WineError::UnsupportedHost => Self::key("runtime.unsupported"),
            WineError::Download(source) => detail("error.runtime_download", source),
            WineError::Checksum { .. } | WineError::Size { .. } => Self::key("error.runtime_check"),
            WineError::InvalidArchive => Self::key("error.runtime_unusable"),
            WineError::Command(tool, source) => {
                detail("error.runtime_tool", source).with("tool", *tool)
            }
            WineError::Timeout(tool) => Self::key("error.runtime_timeout").with("tool", *tool),
            WineError::Io(source) => source.into(),
        }
    }
}

impl From<&ProtonError> for Message {
    fn from(error: &ProtonError) -> Self {
        match error {
            ProtonError::UnsupportedHost => Self::key("error.proton_host"),
            ProtonError::Download(source) => detail("error.runtime_download", source),
            ProtonError::Size | ProtonError::Checksum => Self::key("error.runtime_check"),
            ProtonError::InvalidArchive => Self::key("error.runtime_unusable"),
            ProtonError::NotReady => Self::key("runtime.not_ready"),
            ProtonError::Extract(source) => {
                detail("error.runtime_tool", source).with("tool", "tar")
            }
            ProtonError::Io(source) => source.into(),
        }
    }
}

impl From<&SyncError> for Message {
    fn from(error: &SyncError) -> Self {
        match error {
            SyncError::Io { path, source, .. } => {
                detail("error.sync_file", source).with("path", path.display().to_string())
            }
            SyncError::Corrupt(what) | SyncError::UnsafePath(what) => {
                detail("error.sync_damaged", what)
            }
            SyncError::InvalidProfile(_) => Self::key("profile.name_bad"),
            SyncError::MissingChoice(file) => {
                Self::key("error.sync_choice").with("file", file.as_str())
            }
        }
    }
}

impl From<&TotpError> for Message {
    fn from(error: &TotpError) -> Self {
        match error {
            TotpError::Malformed => Self::key("totp.key_bad"),
            TotpError::Unsupported(what) => detail("error.totp_unsupported", what),
        }
    }
}

impl From<&UpdateError> for Message {
    fn from(error: &UpdateError) -> Self {
        match error {
            UpdateError::NotConfigured => Self::key("update.no_key"),
            UpdateError::Network(_) => Self::key("update.offline"),
            UpdateError::BadSignature => Self::key("update.bad_signature"),
            UpdateError::Parse(_) => Self::key("update.unreadable"),
            UpdateError::Mismatch(_) => Self::key("error.update_mismatch"),
            UpdateError::Io(source) => source.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<&str> {
        let mut names: Vec<_> = text
            .split('{')
            .skip(1)
            .filter_map(|part| part.split('}').next())
            .collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn every_language_has_the_same_keys_and_values() {
        let chinese = &SOURCES[Language::Chinese as usize];
        for (language, texts) in Language::ALL.into_iter().zip(&*SOURCES) {
            assert_eq!(chinese.len(), texts.len(), "{language:?}");
            for (key, text) in chinese {
                let other = texts
                    .get(key)
                    .unwrap_or_else(|| panic!("{key} in {language:?}"));
                assert_eq!(names(text), names(other), "{key} in {language:?}");
                assert!(!other.is_empty(), "{key} in {language:?}");
            }
        }
    }

    #[test]
    fn no_language_keeps_words_of_another() {
        let has = |text: &str, script: std::ops::RangeInclusive<char>| {
            text.chars().any(|c| script.contains(&c))
        };
        for (key, text) in &SOURCES[Language::Chinese as usize] {
            assert!(!has(text, '\u{3040}'..='\u{30ff}'), "{key}: {text}");
        }
        for (key, text) in &SOURCES[Language::English as usize] {
            assert!(!has(text, '\u{3000}'..='\u{9fff}'), "{key}: {text}");
        }
        for (key, text) in &SOURCES[Language::Japanese as usize] {
            let sentence = text.contains(['。', '？']);
            assert!(
                !sentence || has(text, '\u{3040}'..='\u{30ff}'),
                "{key}: {text}"
            );
        }
    }

    #[test]
    fn a_platform_gets_its_own_words_and_not_the_others() {
        let mac = texts(Language::English, Platform::Mac);
        let win = texts(Language::English, Platform::Win);
        assert!(mac["profile.delete_about"].contains("Trash"));
        assert!(win["profile.delete_about"].contains("Recycle Bin"));
        assert!(mac["unlock.switch"].contains("Touch ID"));
        assert!(!win.contains_key("unlock.switch.mac"));
        assert!(!texts(Language::English, Platform::Linux).contains_key("unlock.switch"));
    }

    #[test]
    fn the_system_decides_until_a_language_is_saved() {
        for system in ["zh-Hant-TW", "zh_TW.UTF-8", "zh-CN", "ZH"] {
            assert_eq!(Language::choose(None, system), Language::Chinese);
        }
        for system in ["ja-JP", "ja_JP.UTF-8", "ja"] {
            assert_eq!(Language::choose(None, system), Language::Japanese);
        }
        for system in ["en-US", "ko-KR", "C.UTF-8", ""] {
            assert_eq!(Language::choose(None, system), Language::English);
        }
        assert_eq!(Language::choose(Some("en"), "zh-TW"), Language::English);
        assert_eq!(Language::choose(Some("zh-TW"), "ja"), Language::Chinese);
        assert_eq!(Language::choose(Some("later"), "zh-TW"), Language::Chinese);
    }

    #[test]
    fn a_message_follows_the_language_with_what_it_holds() {
        let error = PatchError::GameRunning;
        let message = Message::key("patch.failed").with("error", &error);
        let show = |language| message.show(&texts(language, Platform::Win));
        assert_eq!(
            show(Language::Chinese),
            "遊戲更新失敗：遊戲正在執行，請先關閉遊戲再更新。"
        );
        assert_eq!(
            show(Language::English),
            "Game update failed: The game is running. Close it before updating."
        );
    }

    #[test]
    fn disk_space_reads_in_gigabytes() {
        let error = PatchError::NoSpace {
            needed: 5 << 29,
            free: 3 << 29,
        };
        assert_eq!(
            Message::from(&error).show(&texts(Language::Chinese, Platform::Linux)),
            "磁碟空間不足：更新約需 2.5 GB，但遊戲資料夾所在的磁碟只剩 1.5 GB。"
        );
    }

    #[test]
    fn a_value_with_braces_stays_as_it_is() {
        let message = Message::key("login.folder_missing").with("path", "/a/{path}/{n}");
        let texts = texts(Language::English, Platform::Linux);
        assert_eq!(message.show(&texts), "Folder not found: /a/{path}/{n}");
    }

    #[test]
    fn messages_travel_as_a_string_or_a_key() {
        let plain = Message::from("驗證碼錯誤。");
        let keyed = Message::key("sync.failed").with("error", Message::key("error.cancelled"));
        assert_eq!(serde_json::to_string(&plain).unwrap(), "\"驗證碼錯誤。\"");
        let json = serde_json::to_string(&keyed).unwrap();
        assert_eq!(
            json,
            r#"{"key":"sync.failed","args":{"error":{"key":"error.cancelled"}}}"#
        );
        assert_eq!(serde_json::from_str::<Message>(&json).unwrap(), keyed);
    }
}
