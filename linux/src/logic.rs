//! Decisions the window makes from its state, kept free of GTK so they can be unit tested.

use aetheryte_core::feeds::{NewsCategory, NewsItem, World};
use aetheryte_core::layout::RegionLayout;
use aetheryte_core::patch::version::Repository;
use aetheryte_core::text::{Language, Message};
use aetheryte_core::theme::{Surfaces, Theme};
use serde_json::{Value, json};

use crate::words::{self, sentences, t, tf};

/// What the login panel shows; the main button and the page lock follow from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing has started yet; the first `Start` begins preparing.
    Idle,
    Runtime,
    Checking,
    Patching,
    Offer {
        resume: bool,
    },
    Ready,
    /// Launch was accepted and `request_submit` sent; reserved before the page answers.
    Submitting,
    /// reCAPTCHA runs in the page.
    Verifying,
    LoggingIn,
    /// Logged in and run_game is starting the game; only `Started` or `Exited` end it.
    Launching,
    Running,
    Syncing,
    Conflict,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button {
    pub label: &'static str,
    pub enabled: bool,
    /// Drawn with the accent colour (`.suggested-action`).
    pub primary: bool,
}

impl Phase {
    /// `form_ready` is the page's validity and reCAPTCHA state; `choices_made` counts for Conflict.
    pub fn button(self, form_ready: bool, choices_made: bool) -> Button {
        let (label, enabled, primary) = match self {
            Self::Idle | Self::Runtime => (t("login.preparing"), false, false),
            Self::Checking => (t("update.checking"), false, false),
            // The core cannot pause a patch yet.
            Self::Patching => (t("patch.pause"), false, false),
            Self::Offer { resume: false } => (t("patch.install"), true, true),
            Self::Offer { resume: true } => (t("patch.install_resume"), true, true),
            Self::Ready => (t("login.start"), form_ready, true),
            // Progress goes on the card line; the button just stays pressed.
            Self::Submitting | Self::Verifying | Self::LoggingIn | Self::Launching => {
                (t("login.start"), false, true)
            }

            Self::Running => (t("running.hide"), true, false),
            Self::Syncing => (t("sync.running_short"), false, false),
            Self::Conflict => (t("common.apply"), choices_made, true),
            Self::Failed => (t("common.retry"), true, false),
        };
        Button {
            label,
            enabled,
            primary,
        }
    }

    /// Work is in flight: deep links, folder changes and Retry wait until it ends.
    /// Before a login is sent: the page may still need a fresh one-time password.
    pub fn wants_otp(self) -> bool {
        matches!(
            self,
            Self::Idle
                | Self::Runtime
                | Self::Checking
                | Self::Patching
                | Self::Offer { .. }
                | Self::Ready
                | Self::Failed
        )
    }

    pub fn busy(self) -> bool {
        matches!(
            self,
            Self::Runtime
                | Self::Checking
                | Self::Patching
                | Self::Submitting
                | Self::Verifying
                | Self::LoggingIn
                | Self::Launching
                | Self::Running
                | Self::Syncing
        )
    }

    /// A login reserved by Launch; any other `submit_login` is stale and dropped.
    pub fn accepts_submit_login(self) -> bool {
        matches!(self, Self::Submitting | Self::Verifying)
    }

    /// Where a page message moves the login of attempt `current`; `None` leaves the phase alone.
    /// Answers for any other attempt are stale and never move it.
    pub fn after_page(self, current: u64, message: &PageMessage) -> Option<Self> {
        let ours = |attempt: &Option<u64>| *attempt == Some(current);
        match (self, message) {
            (Self::Submitting, PageMessage::Verifying { attempt }) if ours(attempt) => {
                Some(Self::Verifying)
            }
            (phase, PageMessage::SubmitLogin { attempt, .. })
                if phase.accepts_submit_login() && ours(attempt) =>
            {
                Some(Self::LoggingIn)
            }
            // The page answers each attempt once; an error of any reason releases it.
            (Self::Submitting | Self::Verifying, PageMessage::SubmitError { attempt, .. })
                if ours(attempt) =>
            {
                Some(Self::Ready)
            }
            // A fresh page (reload or a restarted web process) knows nothing of the old login.
            (Self::Submitting | Self::Verifying | Self::LoggingIn, PageMessage::Ready { .. }) => {
                Some(Self::Ready)
            }
            _ => None,
        }
    }

    /// A reloaded or crashed page ends any login; its attempt is abandoned with it.
    pub fn after_page_gone(self) -> Self {
        match self {
            Self::Submitting | Self::Verifying | Self::LoggingIn => Self::Ready,
            other => other,
        }
    }

    /// Only the login thread of the current attempt may start the game.
    pub fn accepts_login_result(self, current: u64, attempt: u64) -> bool {
        self == Self::LoggingIn && attempt == current
    }

    /// A wait armed in `armed` expires only if the attempt never left that phase.
    pub fn expires(self, armed: Self) -> bool {
        self == armed && matches!(self, Self::Submitting | Self::Verifying)
    }

    /// Locked only around work; the page disables its own fields while it submits, and a locked
    /// page ignores `request_submit`, so a login must never lock it.
    pub fn locks_fields(self) -> bool {
        matches!(
            self,
            Self::Idle
                | Self::Runtime
                | Self::Checking
                | Self::Patching
                | Self::Syncing
                | Self::Launching
                | Self::Running
        )
    }
}

/// Messages the login page posts, per the bridge contract.
#[derive(Debug, PartialEq)]
pub enum PageMessage {
    Ready {
        recaptcha: bool,
    },
    Validity {
        valid: bool,
        email: String,
    },
    Size(f64),
    SubmitIntent,
    Verifying {
        attempt: Option<u64>,
    },
    SubmitLogin {
        attempt: Option<u64>,
        fields: Value,
    },
    SubmitError {
        attempt: Option<u64>,
        message: String,
    },
    OpenUrl(String),
}

pub fn parse_page_message(raw: &str) -> Option<PageMessage> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let text = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
    let attempt = value["attempt"].as_u64();
    Some(match value["type"].as_str()? {
        "ready" => PageMessage::Ready {
            recaptcha: value["recaptchaLoaded"] == true,
        },
        "validity" => PageMessage::Validity {
            valid: value["valid"] == true,
            email: text("email"),
        },
        "size" => PageMessage::Size(value["height"].as_f64().filter(|h| *h > 0.0)?),
        "submit_intent" => PageMessage::SubmitIntent,
        "verifying" => PageMessage::Verifying { attempt },
        "submit_error" => PageMessage::SubmitError {
            attempt,
            message: text("message"),
        },
        "open_url" => PageMessage::OpenUrl(text("url")),
        "submit_login" => PageMessage::SubmitLogin {
            attempt,
            fields: value,
        },
        _ => return None,
    })
}

/// Links leave the launcher only for the web, never for files or custom schemes.
pub fn is_https(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| url.scheme() == "https" && url.host_str().is_some())
}

const DARK_ERROR: &str = "#FF99A4";

/// The style sheet that recolours libadwaita for a theme; empty keeps the system's own look.
pub fn theme_css(theme: &Theme, dark: bool, high_contrast: bool) -> String {
    let mut css = String::new();
    // High contrast is a need, a theme only a preference.
    if high_contrast {
        return css;
    }
    if let Some(a) = if dark { theme.dark } else { theme.light } {
        css += &format!(
            ":root {{ --accent-bg-color: {}; --accent-fg-color: {}; --accent-color: {}; }}\n",
            a.accent, a.on_accent, a.link
        );
        if !dark {
            // A subtler hover overlay keeps white labels readable on festival accents.
            css += "splitbutton.suggested-action > button:hover:not(:active):not(.keyboard-activating),\n\
                    splitbutton.suggested-action > menubutton > button:hover:not(:active):not(.keyboard-activating) {\n\
                      background-image: image(color-mix(in srgb, currentColor 6%, transparent));\n\
                    }\n\
                    row:active .news-tag.accent { color: var(--card-fg-color); }\n";
        }
    }
    if let Some(s) = theme.surfaces {
        css += ":root {";
        if dark {
            css += &format!(" --error-color: {DARK_ERROR};");
        }
        for (names, back) in [
            (&["window", "headerbar", "dialog"][..], s.window),
            (&["card", "popover"][..], s.card),
            (&["view"][..], s.field),
        ] {
            for name in names {
                css += &format!(" --{name}-bg-color: {back}; --{name}-fg-color: {};", s.text);
            }
        }
        css += &format!(
            " --headerbar-backdrop-color: {}; --success-color: {}; }}\n",
            s.window, s.ok
        );
        css += &format!(
            ".card, .boxed-list {{ outline: {}px solid {}; outline-offset: -{0}px; }}\n",
            s.frame_width, s.frame
        );
        css += &format!(".dim-label {{ color: {}; opacity: 1; }}\n", s.secondary);
    }
    css
}

/// The `theme` message for libadwaita's light or dark style; `focus` is the accent as #rrggbb.
pub fn theme_message(dark: bool, focus: &str, surfaces: Option<Surfaces>) -> Value {
    let pick = |light: &str, dark_value: &str| if dark { dark_value } else { light }.to_owned();
    let mut message = json!({
        "type": "theme",
        "platform": "linux",
        "scheme": if dark { "dark" } else { "light" },
        "vars": {
            "--ae-font": "\"Adwaita Sans\", Cantarell, \"Noto Sans CJK TC\", \"Noto Sans TC\", sans-serif",
            "--ae-text": pick("rgba(0,0,6,0.8)", "#FFFFFF"),
            "--ae-text-secondary": pick("rgba(0,0,6,0.6)", "rgba(255,255,255,0.7)"),
            "--ae-field-bg": pick("rgba(0,0,6,0.07)", "rgba(255,255,255,0.1)"),
            "--ae-field-border": "transparent",
            "--ae-field-border-bottom": "transparent",
            "--ae-focus": format!("{focus}80"),
            "--ae-focus-style": "ring",
            "--ae-icon-cell": pick("rgba(0,0,6,0.05)", "rgba(255,255,255,0.06)"),
            "--ae-warning": pick("#905300", "#FFC252"),
            "--ae-error": pick("#C30000", DARK_ERROR),
            "--ae-success": pick("#007C3D", "#78E9AB"),
            "--ae-radius": "9px",
            "--ae-field-height": "36px",
        },
    });
    if let Some(s) = surfaces {
        for (name, value) in [
            ("--ae-text", s.text),
            ("--ae-text-secondary", s.secondary),
            ("--ae-field-bg", s.field),
            ("--ae-field-border", s.line),
            ("--ae-field-border-bottom", s.line),
        ] {
            message["vars"][name] = value.into();
        }
    }
    message
}

/// The newest game patch; expansion patches carry their own versions and never name the game's.
pub fn patch_target<'a>(
    patches: impl IntoIterator<Item = (Repository, &'a str)>,
) -> Option<String> {
    patches
        .into_iter()
        .filter(|(repository, _)| *repository == Repository::Game)
        // Versions read yyyy.mm.dd.bbbb.rrrr, so text order is age order.
        .map(|(_, version)| version)
        .max()
        .map(str::to_owned)
}

/// What the game changes to while patching, or that it is current; nothing until a version is known.
pub fn version_line(
    installed: Option<&str>,
    target: Option<&str>,
    patching: bool,
) -> Option<String> {
    match (installed, target) {
        (Some(installed), Some(target)) if patching => Some(tf(
            "patch.version_change",
            &[("from", installed), ("to", target)],
        )),
        (Some(installed), None) if !patching => {
            Some(tf("patch.version_latest", &[("version", installed)]))
        }
        _ => None,
    }
}

/// Bytes as GB above one GiB, else MB, in the binary units file managers show.
pub fn size_text(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1_073_741_824.0 {
        format!("{:.1} GB", bytes / 1_073_741_824.0)
    } else {
        format!("{:.1} MB", bytes / 1_048_576.0)
    }
}

pub fn remaining_text(seconds: u64) -> String {
    match seconds {
        0..60 => t("patch.left_soon").to_owned(),
        60..3600 => tf(
            "patch.left_minutes",
            &[("minutes", &seconds.div_ceil(60).to_string())],
        ),
        _ => tf(
            "patch.left_hours",
            &[
                ("hours", &(seconds / 3600).to_string()),
                ("minutes", &(seconds % 3600 / 60).to_string()),
            ],
        ),
    }
}

/// "42% · 1.2 GB / 3.0 GB" under a progress bar.
pub fn amount_text(done: u64, total: u64) -> String {
    let percent = done.saturating_mul(100) / total.max(1);
    format!("{percent}% · {} / {}", size_text(done), size_text(total))
}

pub fn elapsed_text(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub fn updated_text(seconds_ago: u64) -> String {
    match seconds_ago / 60 {
        0 => t("worlds.updated_now").to_owned(),
        minutes @ 1..60 => tf("worlds.updated_minutes", &[("n", &minutes.to_string())]),
        _ => tf(
            "worlds.updated_hours",
            &[("n", &(seconds_ago / 3600).to_string())],
        ),
    }
}

pub fn world_status_text(status: i64) -> &'static str {
    match status {
        0 => t("worlds.maintenance"),
        1 => t("worlds.normal"),
        2 => t("worlds.preferred_plus"),
        3 => t("worlds.preferred"),
        4 => t("worlds.congested"),
        _ => t("common.unknown"),
    }
}

/// The title bar button's state: green when up, red during maintenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldTone {
    Down,
    Normal,
    /// The fetch failed or listed nothing.
    Unknown,
}

impl WorldTone {
    pub fn overall(worlds: Option<&[World]>) -> Self {
        match worlds {
            Some(worlds) if worlds.iter().any(|w| w.status == 0) => Self::Down,
            Some(worlds) if !worlds.is_empty() => Self::Normal,
            _ => Self::Unknown,
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::Down => "error",
            Self::Normal => "success",
            Self::Unknown => "dim-label",
        }
    }

    /// The button's tooltip and accessible name, in words rather than colour alone.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Down => t("worlds.maintenance_label"),
            Self::Normal => t("worlds.title"),
            Self::Unknown => t("worlds.unavailable_label"),
        }
    }
}

/// A world's status word: red for 維護中, green for 優待/特別優待, normal text otherwise.
pub fn world_text_class(status: i64) -> Option<&'static str> {
    match status {
        0 => Some("error"),
        2 | 3 => Some("success"),
        _ => None,
    }
}

/// A world's leading dot: red for 維護中, green otherwise.
pub fn world_dot_class(status: i64) -> &'static str {
    if status == 0 { "error" } else { "success" }
}

pub fn category_label(category: NewsCategory) -> &'static str {
    match category {
        NewsCategory::Event => t("news.event"),
        NewsCategory::Update => t("news.update"),
        NewsCategory::Maint => t("news.maintenance"),
        NewsCategory::Other => t("news.other"),
    }
}

/// Whole news rows that fit in `available` pixels; the rest stay behind 更多消息.
pub fn rows_that_fit(available: i32, row_height: i32) -> usize {
    if row_height <= 0 {
        return 0;
    }
    usize::try_from(available.max(0) / row_height).unwrap_or_default()
}

/// Heights that stretch rows of natural height `base` to fill `target` exactly, extra pixels first.
pub fn stretch_rows(base: &[i32], target: i32) -> Vec<i32> {
    let count = i32::try_from(base.len()).unwrap_or(i32::MAX).max(1);
    let extra = (target - base.iter().sum::<i32>()).max(0);
    base.iter()
        .zip(0..)
        .map(|(height, index)| height + extra / count + i32::from(index < extra % count))
        .collect()
}

/// A timed-out login; unlike `reset` it keeps the typed email and password.
pub fn timeout_result() -> Value {
    json!({ "type": "login_result", "ok": false, "message": t("login.verify_timeout") })
}

/// The page's language; `error` puts a login error it still shows into that language too.
pub fn locale_message(error: Option<&Message>) -> Value {
    json!({
        "type": "locale",
        "value": words::language().tag(),
        "error": error.map(words::show),
    })
}

/// Everything a fresh page needs after `ready`; the email comes back as a prefill once known.
pub fn ready_messages(theme: Value, locked: bool, email: &str) -> Vec<Value> {
    let mut messages = vec![
        theme,
        locale_message(None),
        json!({ "type": "lock", "value": locked }),
    ];
    if !email.is_empty() {
        messages.push(json!({ "type": "prefill", "email": email }));
    }
    messages
}

/// Remember a change during setup without overwriting typed fields on an ordinary retry.
#[derive(Default)]
pub struct AccountFill {
    pending: bool,
}

impl AccountFill {
    pub fn due(&mut self, phase: Phase, changed: bool) -> bool {
        self.pending |= changed;
        phase == Phase::Ready && std::mem::take(&mut self.pending)
    }

    pub fn removed(&mut self, id: &str, selected_id: &str) -> bool {
        if id != selected_id {
            return false;
        }
        self.pending = false;
        true
    }

    /// True when a saved password can be read now; otherwise defers it until Ready.
    pub fn password_now(&mut self, phase: Phase) -> bool {
        if phase == Phase::Ready {
            true
        } else {
            self.pending = true;
            false
        }
    }
}

/// What the host last told the page about its lock, so the two always agree.
#[derive(Debug, Default)]
pub struct PageLock {
    sent: Option<bool>,
}

impl PageLock {
    /// The value to send for `wanted`, unless the page already has it.
    pub fn want(&mut self, wanted: bool) -> Option<bool> {
        (self.sent != Some(wanted)).then(|| {
            self.sent = Some(wanted);
            wanted
        })
    }

    /// A `reset` unlocks the page by itself.
    pub fn page_unlocked(&mut self) {
        self.sent = Some(false);
    }

    /// A new page starts in an unknown state.
    pub fn forget(&mut self) {
        self.sent = None;
    }
}

/// The world list to show, and whether it is a new one. A failed or empty refresh keeps the
/// last good list and its time, so it neither looks updated nor delays the next fetch.
pub fn worlds_after_fetch(
    last: Option<Vec<World>>,
    result: Result<Vec<World>, String>,
) -> (Option<Vec<World>>, bool) {
    match result {
        Ok(worlds) if !worlds.is_empty() => (Some(worlds), true),
        _ => (last, false),
    }
}

/// The profile for this run: a link or --profile wins over the saved choice; "default" is 預設.
pub fn effective_profile<'a>(link: Option<&'a str>, saved: &'a str) -> Option<&'a str> {
    link.or(Some(saved).filter(|saved| !saved.is_empty()))
        .filter(|profile| !is_default(profile))
}

/// "default" is 預設 in any letter case, never a profile.
fn is_default(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_KEY)
}

/// A run under 10 s brings the launcher back; any longer run is a normal end, whatever the code
/// (the game exits with 1 on a normal quit).
pub fn game_exit_error(seconds: u64, code: i32) -> Option<Message> {
    (seconds < 10).then(|| Message::key("login.quick_exit").with("code", code.to_string()))
}

/// A game session is still going: quitting now skips this run's settings upload.
pub fn quit_needs_confirm(phase: Phase, after_game: bool) -> bool {
    matches!(phase, Phase::Launching | Phase::Running) || after_game
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEntry {
    /// A disabled line saying what the session is doing.
    Status(&'static str),
    /// Shows or hides the window; `show` says which.
    Toggle {
        label: &'static str,
        show: bool,
    },
    Separator,
    Quit,
}

/// The tray icon's menu: a status line only during a game session, then the window toggle and 結束.
pub fn tray_menu(phase: Phase, after_game: bool, window_visible: bool) -> Vec<TrayEntry> {
    let status = match phase {
        Phase::Running => Some(t("running.title")),
        Phase::Syncing if after_game => Some(t("sync.running")),
        _ => None,
    };
    let toggle = if window_visible {
        TrayEntry::Toggle {
            label: t("app.hide"),
            show: false,
        }
    } else {
        TrayEntry::Toggle {
            label: t("app.show"),
            show: true,
        }
    };
    status
        .map(TrayEntry::Status)
        .into_iter()
        .chain([toggle, TrayEntry::Separator, TrayEntry::Quit])
        .collect()
}

/// What a toast says when the keyring failed, by the core's error kind.
pub fn keyring_error(kind: &str) -> &'static str {
    match kind {
        "unavailable" => t("secrets.missing"),
        _ => t("secrets.denied"),
    }
}

/// The default folder's sync key, and a name no profile may take.
pub const DEFAULT_KEY: &str = "default";

/// The game's UserPath: the profile's ffxivConfig, else the default settings folder.
pub fn user_folder(
    layout: &RegionLayout,
    profile: Option<&str>,
    default_dir: &str,
) -> std::path::PathBuf {
    match profile {
        Some(profile) => layout.profiles.join(profile).join("ffxivConfig"),
        None if default_dir.is_empty() => layout.default_user_dir.clone(),
        None => default_dir.into(),
    }
}

pub fn sync_key(profile: Option<&str>) -> &str {
    profile.unwrap_or(DEFAULT_KEY)
}

pub fn sync_caption(profile: Option<&str>) -> String {
    match profile {
        None => t("syncset.default").to_owned(),
        Some(profile) => tf("syncset.profile", &[("name", profile)]),
    }
}

/// Folder names under the region's profiles folder that work as profiles, sorted; "default" is reserved.
pub fn listed_profiles(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names
        .into_iter()
        .filter(|name| {
            !is_default(name)
                && aetheryte_core::launch::parse_launch_args(&[format!("--profile={name}")]).is_ok()
        })
        .collect();
    names.sort();
    names
}

/// Why a typed profile name cannot be used; an empty name is left to the caller.
pub fn check_new_profile(name: &str, existing: &[String]) -> Result<(), &'static str> {
    if is_default(name) {
        Err(t("profile.name_reserved"))
    } else if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Err(t("profile.name_bad"))
    } else if existing.iter().any(|other| other == name) {
        Err(t("profile.name_taken"))
    } else {
        Ok(())
    }
}

/// Renames a profile's folder; the sync folder keeps what it has under the old name.
pub fn rename_profile(layout: &RegionLayout, from: &str, to: &str) -> std::io::Result<()> {
    forget_sync(layout, from)?;
    forget_sync(layout, to)?;
    std::fs::rename(layout.profiles.join(from), layout.profiles.join(to))
}

/// A record left behind would make the next sync under this name upload its files as deleted.
pub fn forget_sync(layout: &RegionLayout, profile: &str) -> std::io::Result<()> {
    match std::fs::remove_file(layout.sync_state.join(format!("{profile}.json"))) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn rename_note(syncs: bool) -> String {
    let links = t("profile.rename_links");
    if syncs {
        sentences(links, t("profile.rename_sync"))
    } else {
        links.to_owned()
    }
}

pub fn delete_note(syncs: bool) -> String {
    let about = t("profile.delete_about");
    if syncs {
        sentences(about, t("profile.delete_sync"))
    } else {
        about.to_owned()
    }
}

pub fn profile_info(link: Option<&str>) -> String {
    let about = t("profile.about");
    match link {
        None => about.to_owned(),
        Some(link) => {
            let link = tf("profile.from_link", &[("name", link)]);
            format!("{about}\n\n{link}")
        }
    }
}

/// The line above the main button: launch progress, or why Launch must wait for the page, or
/// else the game version.
pub fn card_line(
    phase: Phase,
    version: Option<String>,
    page_ready: bool,
    after_game: bool,
) -> Option<String> {
    if let Some(status) = login_status(phase) {
        return Some(status.to_owned());
    }
    // The game session (running, then its upload) has no use for the version.
    if phase == Phase::Running || after_game {
        return None;
    }
    if phase == Phase::Ready && !page_ready {
        return Some(t("login.verify_loading").to_owned());
    }
    version
}

/// The title and body when 打開遊戲設定資料夾 finds no folder yet.
pub fn missing_settings_folder(path: &str) -> (&'static str, String) {
    (
        t("login.settings_folder_missing"),
        format!("{}\n{path}", t("login.settings_folder_hint")),
    )
}

/// The host's status line during a login; errors and timeouts are shown by the page only.
pub fn login_status(phase: Phase) -> Option<&'static str> {
    match phase {
        Phase::Submitting | Phase::Verifying => Some(t("login.verifying")),
        Phase::LoggingIn => Some(t("login.connecting")),
        Phase::Launching => Some(t("login.starting")),
        _ => None,
    }
}

/// What 重試 does after a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    Prepare,
    Pull,
    Push,
    Resolve,
}

/// The one rule for a sync-folder change before launch: anything computed for the old folder
/// (conflict, choices, a pending pull or resolve) is dropped and the new folder is pulled afresh.
/// With sync off the pull reports up to date. `None`: nothing was pulled yet, and the next step
/// (install, prepare) pulls with the new folder by itself.
pub fn after_sync_folder_change(phase: Phase, retry: Retry) -> Option<Retry> {
    let pulled = match phase {
        Phase::Ready | Phase::Conflict => true,
        Phase::Failed => matches!(retry, Retry::Pull | Retry::Resolve),
        _ => false,
    };
    pulled.then_some(Retry::Pull)
}

/// Sets a field and saves; if saving fails the old value comes back, so memory matches the file.
pub fn change_or_restore<C, T>(
    config: &mut C,
    field: fn(&mut C) -> &mut T,
    value: T,
    save: impl FnOnce(&C) -> bool,
) -> bool {
    let old = std::mem::replace(field(config), value);
    let saved = save(config);
    if !saved {
        *field(config) = old;
    }
    saved
}

/// `None` is 全部.
pub fn filter_news(items: &[NewsItem], category: Option<NewsCategory>) -> Vec<&NewsItem> {
    items
        .iter()
        .filter(|item| category.is_none_or(|category| item.category == category))
        .collect()
}

/// The launcher quits once the game exits and any sync succeeds; failures bring it back.
pub fn running_hint(syncs: bool) -> &'static str {
    if syncs {
        t("running.closes_sync")
    } else {
        t("running.closes")
    }
}

/// The release tag in a GitHub download URL, such as `1.4.4` in `…/download/1.4.4/…`.
pub fn release_tag(url: &str) -> &str {
    url.split_once("/download/")
        .and_then(|(_, rest)| rest.split('/').next())
        .unwrap_or_default()
}

/// How this copy was installed decides who updates it; the launcher only tells the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Install {
    Flatpak,
    /// apt or dnf, from the deb or rpm.
    Deb,
    Aur,
    Tarball,
}

impl Install {
    /// `os_release` is /etc/os-release; the packages put the binary in /usr/lib/aetheryte.
    pub fn detect(flatpak: bool, exe: &std::path::Path, os_release: &str) -> Self {
        if flatpak {
            return Self::Flatpak;
        }
        if !exe.starts_with("/usr/lib/aetheryte") {
            return Self::Tarball;
        }
        let arch = os_release.lines().any(|line| {
            let (key, value) = line.split_once('=').unwrap_or_default();
            matches!(key, "ID" | "ID_LIKE")
                && value
                    .trim_matches('"')
                    .split_whitespace()
                    .any(|id| id == "arch")
        });
        if arch { Self::Aur } else { Self::Deb }
    }

    /// Only the tarball takes the release's file; the others update through their own tools.
    pub fn file_key(self) -> Option<&'static str> {
        (self == Self::Tarball).then_some("linux-x86_64")
    }

    pub fn note(self) -> &'static str {
        match self {
            Self::Flatpak => t("update.flatpak"),
            Self::Deb => t("update.package"),
            Self::Aur => t("update.aur"),
            Self::Tarball => t("update.archive"),
        }
    }

    pub fn action(self) -> &'static str {
        match self {
            Self::Flatpak => t("update.open_software"),
            Self::Deb | Self::Aur => t("update.notes_view"),
            Self::Tarball => t("update.goto"),
        }
    }

    /// What the action opens: the store page, the tarball itself, or the notes.
    pub fn target(self, notes_url: &str, file_url: Option<&str>) -> String {
        match (self, file_url) {
            (Self::Flatpak, _) => "appstream://com.progamesigner.Aetheryte".to_owned(),
            (Self::Tarball, Some(url)) if is_https(url) => url.to_owned(),
            _ => notes_url.to_owned(),
        }
    }
}

/// The release notes in `language`, else the first language the manifest has.
pub fn update_highlights(
    notes: &std::collections::BTreeMap<String, Vec<String>>,
    language: Language,
) -> &[String] {
    notes
        .get(language.tag())
        .or_else(|| notes.values().next())
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// The update checks so far; times are local wall-clock seconds (Unix time plus the UTC offset).
#[derive(Debug, Default, Clone, Copy)]
pub struct UpdateChecks<'a> {
    pub checking: bool,
    /// The newer release's version, once one is found.
    pub found: Option<&'a str>,
    /// This run's failed check, as the core's kind; cleared by the next good one.
    pub failure: Option<&'a str>,
    /// The last check that read a verified manifest; kept across launches.
    pub last_checked: Option<i64>,
    pub last_attempt: Option<i64>,
}

/// What the preferences' update row says, and what its button does.
#[derive(Debug, PartialEq, Eq)]
pub struct UpdateStatus {
    pub line: String,
    pub detail: Option<String>,
    pub action: &'static str,
    pub enabled: bool,
    pub opens_update: bool,
}

pub fn update_status(checks: &UpdateChecks, now: i64) -> UpdateStatus {
    let when = |at| update_time_label(at, now);
    let status = |line: String, detail, action, enabled, opens_update| UpdateStatus {
        line,
        detail,
        action,
        enabled,
        opens_update,
    };
    if checks.checking {
        return status(
            t("update.checking_now").into(),
            None,
            t("update.checking"),
            false,
            false,
        );
    }
    if checks.failure == Some("not_configured") {
        let line = t("update.no_key").into();
        return status(line, None, t("update.check"), false, false);
    }
    if let Some(version) = checks.found {
        let line = match checks.last_checked {
            Some(at) => tf("update.found", &[("version", version), ("time", &when(at))]),
            None => tf("update.released", &[("version", version)]),
        };
        return status(line, None, t("update.view"), true, true);
    }
    if let (Some(kind), Some(attempt)) = (checks.failure, checks.last_attempt) {
        let reason = match kind {
            "network" => t("update.offline"),
            "signature" => t("update.bad_signature"),
            "format" => t("update.unreadable"),
            _ => t("update.check_failed"),
        };
        let detail = checks
            .last_checked
            .map(|at| tf("update.last_success", &[("time", &when(at))]));
        let line = tf(
            "update.last_tried",
            &[("message", reason), ("time", &when(attempt))],
        );
        return status(line, detail, t("update.check"), true, false);
    }
    let line = match checks.last_checked {
        Some(at) => tf("update.latest", &[("time", &when(at))]),
        None => t("update.never").into(),
    };
    status(line, None, t("update.check"), true, false)
}

/// Today or yesterday with the time, else the full date; both arguments are local wall-clock seconds.
pub fn update_time_label(at: i64, now: i64) -> String {
    const DAY: i64 = 86_400;
    let (day, second) = (at.div_euclid(DAY), at.rem_euclid(DAY));
    let time = format!("{:02}:{:02}", second / 3600, second % 3600 / 60);
    match now.div_euclid(DAY) - day {
        0 => tf("update.today", &[("time", &time)]),
        1 => tf("update.yesterday", &[("time", &time)]),
        _ => {
            let (y, m, d) = civil_date(day);
            format!("{y}/{m:02}/{d:02} {time}")
        }
    }
}

/// The proleptic Gregorian date of a day count since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Phase; 15] = [
        Phase::Idle,
        Phase::Launching,
        Phase::Runtime,
        Phase::Checking,
        Phase::Patching,
        Phase::Offer { resume: false },
        Phase::Offer { resume: true },
        Phase::Ready,
        Phase::Submitting,
        Phase::Verifying,
        Phase::LoggingIn,
        Phase::Running,
        Phase::Syncing,
        Phase::Conflict,
        Phase::Failed,
    ];

    #[test]
    fn the_first_start_is_not_refused() {
        assert!(!Phase::Idle.busy());
        assert!(!Phase::Idle.button(true, true).enabled);
        assert!(Phase::Idle.locks_fields());
    }

    #[test]
    fn launch_needs_a_ready_form() {
        assert!(!Phase::Ready.button(false, true).enabled);
        assert!(Phase::Ready.button(true, false).enabled);
        assert_eq!(Phase::Ready.button(true, false).label, "啟動遊戲");
    }

    #[test]
    fn busy_phases_disable_the_button_except_hide() {
        for phase in ALL {
            let button = phase.button(true, true);
            if phase.busy() && phase != Phase::Running {
                assert!(!button.enabled, "{phase:?}");
            }
        }
        assert!(Phase::Running.button(false, false).enabled);
    }

    #[test]
    fn one_time_passwords_stop_once_a_login_is_sent() {
        for phase in ALL {
            let sent = matches!(
                phase,
                Phase::Submitting
                    | Phase::Verifying
                    | Phase::LoggingIn
                    | Phase::Launching
                    | Phase::Running
                    | Phase::Syncing
                    | Phase::Conflict
            );
            assert_eq!(phase.wants_otp(), !sent, "{phase:?}");
        }
    }

    fn login(attempt: u64) -> PageMessage {
        PageMessage::SubmitLogin {
            attempt: Some(attempt),
            fields: Value::Null,
        }
    }

    fn error(attempt: u64) -> PageMessage {
        PageMessage::SubmitError {
            attempt: Some(attempt),
            message: String::new(),
        }
    }

    #[test]
    fn only_a_reserved_login_is_accepted() {
        for phase in ALL {
            assert_eq!(
                phase.accepts_submit_login(),
                matches!(phase, Phase::Submitting | Phase::Verifying),
                "{phase:?}"
            );
        }
        assert_eq!(Phase::Ready.after_page(1, &login(1)), None);
        assert_eq!(Phase::Checking.after_page(1, &login(1)), None);
        assert_eq!(Phase::LoggingIn.after_page(1, &login(1)), None);
        assert_eq!(
            Phase::Verifying.after_page(1, &login(1)),
            Some(Phase::LoggingIn)
        );
    }

    #[test]
    fn launch_reserves_the_window_before_verifying() {
        // Between request_submit and verifying a deep link must find the launcher busy.
        assert!(Phase::Submitting.busy());
        assert!(!Phase::Submitting.button(true, true).enabled);
        let verifying = PageMessage::Verifying { attempt: Some(3) };
        assert_eq!(
            Phase::Submitting.after_page(3, &verifying),
            Some(Phase::Verifying)
        );
        assert_eq!(Phase::Verifying.after_page(3, &verifying), None);
        assert_eq!(
            Phase::Submitting.after_page(3, &login(3)),
            Some(Phase::LoggingIn)
        );
        // Any submit_error (busy, locked, invalid, recaptcha) releases the reservation.
        assert_eq!(
            Phase::Submitting.after_page(3, &error(3)),
            Some(Phase::Ready)
        );
        assert_eq!(
            Phase::Verifying.after_page(3, &error(3)),
            Some(Phase::Ready)
        );
        // An edit or a late error does not release a login already on its way.
        let invalid = PageMessage::Validity {
            valid: false,
            email: String::new(),
        };
        assert_eq!(Phase::Submitting.after_page(3, &invalid), None);
        assert_eq!(Phase::LoggingIn.after_page(3, &error(3)), None);
    }

    #[test]
    fn stale_attempts_are_dropped() {
        for phase in [Phase::Submitting, Phase::Verifying] {
            for id in [1, 3] {
                let verifying = PageMessage::Verifying { attempt: Some(id) };
                for message in [verifying, login(id), error(id)] {
                    assert_eq!(phase.after_page(2, &message), None, "{phase:?} {message:?}");
                }
            }
        }
        // An answer without an attempt cannot be matched to the current one.
        let untagged = PageMessage::SubmitLogin {
            attempt: None,
            fields: Value::Null,
        };
        assert_eq!(Phase::Verifying.after_page(2, &untagged), None);
        assert_eq!(
            Phase::Verifying.after_page(2, &login(2)),
            Some(Phase::LoggingIn)
        );
    }

    #[test]
    fn a_fresh_page_cancels_the_login() {
        let ready = PageMessage::Ready { recaptcha: true };
        for phase in [Phase::Submitting, Phase::Verifying, Phase::LoggingIn] {
            assert_eq!(phase.after_page(1, &ready), Some(Phase::Ready), "{phase:?}");
        }
        for phase in [
            Phase::Ready,
            Phase::Checking,
            Phase::Running,
            Phase::Conflict,
        ] {
            assert_eq!(phase.after_page(1, &ready), None, "{phase:?}");
        }
        // The old page's late submit_login finds nothing reserved.
        let after = Phase::Verifying.after_page(1, &ready).unwrap();
        assert_eq!(after.after_page(1, &login(1)), None);
    }

    #[test]
    fn a_lost_page_drops_the_login_in_flight() {
        // submit_login(1), the web process dies, then the old login thread answers.
        let mut current = 1;
        let mut phase = Phase::Submitting
            .after_page(current, &login(1))
            .unwrap_or(Phase::Submitting);
        phase = phase.after_page(current, &login(1)).unwrap_or(phase);
        assert_eq!(phase, Phase::LoggingIn);
        assert!(phase.accepts_login_result(current, 1));
        current += 1;
        phase = phase.after_page_gone();
        assert_eq!(phase, Phase::Ready);
        assert!(!phase.accepts_login_result(current, 1));
        // Even a phase left as it was would no longer match the attempt.
        assert!(!Phase::LoggingIn.accepts_login_result(current, 1));
        for phase in ALL {
            let expected = match phase {
                Phase::Submitting | Phase::Verifying | Phase::LoggingIn => Phase::Ready,
                _ => phase,
            };
            assert_eq!(phase.after_page_gone(), expected, "{phase:?}");
        }
    }

    #[test]
    fn a_starting_game_outlives_the_page() {
        // Login(Ok) hands over to run_game; no page event may take that back.
        let ready = PageMessage::Ready { recaptcha: true };
        assert!(Phase::Launching.busy());
        assert!(!Phase::Launching.button(true, true).enabled);
        assert_eq!(Phase::Launching.after_page_gone(), Phase::Launching);
        assert_eq!(Phase::Launching.after_page(1, &ready), None);
        assert_eq!(Phase::Launching.after_page(1, &login(1)), None);
        assert!(!Phase::Launching.accepts_login_result(1, 1));
        assert!(!Phase::Launching.expires(Phase::Launching));
        assert!(Phase::Launching.locks_fields());
    }

    #[test]
    fn a_sync_folder_change_always_pulls_the_new_folder() {
        let retries = [Retry::Prepare, Retry::Pull, Retry::Push, Retry::Resolve];
        // Pre-launch states where settings are unlocked and sync state for the old folder exists.
        for (phase, retry) in [
            (Phase::Ready, Retry::Prepare),
            (Phase::Conflict, Retry::Pull),
            (Phase::Failed, Retry::Pull),
            (Phase::Failed, Retry::Resolve),
        ] {
            assert_eq!(
                after_sync_folder_change(phase, retry),
                Some(Retry::Pull),
                "{phase:?} {retry:?}"
            );
        }
        // Nothing pulled yet: the install offer and a failed prepare pull later with the new folder.
        for (phase, retry) in [
            (Phase::Offer { resume: false }, Retry::Prepare),
            (Phase::Offer { resume: true }, Retry::Prepare),
            (Phase::Failed, Retry::Prepare),
            (Phase::Idle, Retry::Prepare),
        ] {
            assert_eq!(
                after_sync_folder_change(phase, retry),
                None,
                "{phase:?} {retry:?}"
            );
        }
        // Whatever the state, an old resolve (folder A's choices) or a push is never what runs.
        for phase in ALL {
            for retry in retries {
                let step = after_sync_folder_change(phase, retry);
                assert!(
                    matches!(step, None | Some(Retry::Pull)),
                    "{phase:?} {retry:?}"
                );
            }
        }
        // Syncing, logins and the game are busy, so the settings page refuses a change there.
        for phase in [
            Phase::Syncing,
            Phase::Submitting,
            Phase::Launching,
            Phase::Running,
        ] {
            assert!(phase.busy(), "{phase:?}");
        }
    }

    #[test]
    fn a_login_timeout_keeps_the_fields() {
        let result = timeout_result();
        assert_eq!(result["type"], "login_result");
        assert_eq!(result["ok"], false);
        assert_eq!(result["message"], "安全驗證逾時，請再試一次");
    }

    #[test]
    fn every_ready_gets_theme_locale_lock_and_email() {
        let theme = json!({ "type": "theme" });
        let kinds = |messages: Vec<Value>| -> Vec<String> {
            messages
                .iter()
                .map(|m| m["type"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        let messages = ready_messages(theme.clone(), true, "a@example.com");
        assert_eq!(
            kinds(messages.clone()),
            ["theme", "locale", "lock", "prefill"]
        );
        assert_eq!(messages[2]["value"], true);
        assert_eq!(messages[3]["email"], "a@example.com");
        // Nothing to prefill before the user typed an email.
        assert_eq!(
            kinds(ready_messages(theme, false, "")),
            ["theme", "locale", "lock"]
        );
    }

    #[test]
    fn account_changes_during_setup_fill_once_when_ready() {
        for phase in [
            Phase::Offer { resume: false },
            Phase::Failed,
            Phase::Conflict,
        ] {
            let mut fill = AccountFill::default();
            assert!(!fill.due(phase, true));
            assert!(!fill.due(Phase::Patching, false));
            assert!(!fill.due(Phase::Syncing, false));
            assert!(fill.due(Phase::Ready, false));
            assert!(!fill.due(Phase::Ready, false));
            assert!(fill.due(Phase::Ready, true));
            assert!(!fill.due(Phase::Ready, false));
        }
    }

    #[test]
    fn deferred_password_fill_runs_once_when_ready() {
        let mut fill = AccountFill::default();
        assert!(!fill.password_now(Phase::Checking));
        assert!(!fill.due(Phase::Syncing, false));
        assert!(fill.due(Phase::Ready, false));
        assert!(fill.password_now(Phase::Ready));
        assert!(!fill.due(Phase::Ready, false));
    }

    #[test]
    fn only_removing_the_selected_account_clears_the_page_and_cancels_its_fill() {
        let mut fill = AccountFill::default();
        assert!(!fill.due(Phase::Offer { resume: false }, true));
        assert!(!fill.removed("a", "b"));
        assert!(fill.due(Phase::Ready, false));
        assert!(fill.removed("b", "b"));
        assert!(!fill.removed("a", ""));

        assert!(!fill.due(Phase::Offer { resume: true }, true));
        assert!(fill.removed("b", "b"));
        assert!(!fill.due(Phase::Patching, false));
        assert!(!fill.due(Phase::Syncing, false));
        assert!(!fill.due(Phase::Ready, false));
        assert!(fill.due(Phase::Ready, true));
    }

    #[test]
    fn the_page_lock_follows_a_reset() {
        let mut lock = PageLock::default();
        assert_eq!(lock.want(true), Some(true), "Running locks the page");
        assert_eq!(lock.want(true), None);
        // The game exits: the page is reset, which unlocks it; Syncing must lock it again.
        lock.page_unlocked();
        assert_eq!(lock.want(true), Some(true));
        assert_eq!(lock.want(false), Some(false));
        // A new page is unknown until told.
        lock.forget();
        assert_eq!(lock.want(false), Some(false));
    }

    #[test]
    fn a_failed_refresh_keeps_the_last_worlds() {
        let world = |status| World {
            name: "伊弗利特".into(),
            status,
            can_create: true,
        };
        let good = Some(vec![world(1)]);
        let len = |(list, _): (Option<Vec<World>>, bool)| list.map(|w| w.len());
        let refreshed = |(_, fresh): (Option<Vec<World>>, bool)| fresh;
        // A failure or an empty answer keeps the good list and does not count as an update.
        for result in [Err("offline".to_owned()), Ok(Vec::new())] {
            assert_eq!(
                len(worlds_after_fetch(good.clone(), result.clone())),
                Some(1)
            );
            assert!(!refreshed(worlds_after_fetch(good.clone(), result.clone())));
            assert_eq!(len(worlds_after_fetch(None, result)), None);
        }
        let fetched = worlds_after_fetch(good, Ok(vec![world(0), world(1)]));
        assert!(refreshed(fetched.clone()));
        assert_eq!(len(fetched), Some(2));
        assert_eq!(WorldTone::Unknown.summary(), "伺服器狀態：無法載入");
    }

    #[test]
    fn the_status_line_never_repeats_a_login_error() {
        // The page shows failures and timeouts itself; the host line only narrates progress.
        assert_eq!(login_status(Phase::Verifying), Some("安全驗證…"));
        assert_eq!(login_status(Phase::LoggingIn), Some("登入伺服器…"));
        assert_eq!(login_status(Phase::Launching), Some("正在啟動遊戲…"));
        // Pressed and waiting for the page reads the same as verifying.
        assert_eq!(login_status(Phase::Submitting), Some("安全驗證…"));
        assert_eq!(login_status(Phase::Ready), None);
    }

    #[test]
    fn launch_progress_takes_the_version_line() {
        let version = || Some("遊戲 2026.11.05.0000.0000 · 已是最新".to_owned());
        assert_eq!(card_line(Phase::Ready, version(), true, false), version());
        // Until the page is ready, the line says why Launch cannot be pressed yet.
        assert_eq!(
            card_line(Phase::Ready, version(), false, false).as_deref(),
            Some("正在載入安全驗證…")
        );
        for (phase, text) in [
            (Phase::Submitting, "安全驗證…"),
            (Phase::Verifying, "安全驗證…"),
            (Phase::LoggingIn, "登入伺服器…"),
            (Phase::Launching, "正在啟動遊戲…"),
        ] {
            assert_eq!(
                card_line(phase, version(), true, false).as_deref(),
                Some(text),
                "{phase:?}"
            );
        }
        // Outside a game session every phase without progress text shows the version.
        for phase in [
            Phase::Patching,
            Phase::Syncing,
            Phase::Failed,
            Phase::Conflict,
        ] {
            assert_eq!(
                card_line(phase, version(), true, false),
                version(),
                "{phase:?}"
            );
        }
        assert_eq!(card_line(Phase::Ready, None, true, false), None);
        // The game session hides it: the running card and the upload after the game.
        assert_eq!(card_line(Phase::Running, version(), true, false), None);
        for phase in [Phase::Syncing, Phase::Failed, Phase::Conflict] {
            assert_eq!(card_line(phase, version(), true, true), None, "{phase:?}");
        }
        // The button keeps its label, disabled, while the card line narrates.
        for phase in [
            Phase::Submitting,
            Phase::Verifying,
            Phase::LoggingIn,
            Phase::Launching,
        ] {
            let button = phase.button(true, true);
            assert_eq!(
                (button.label, button.enabled),
                ("啟動遊戲", false),
                "{phase:?}"
            );
        }
    }

    #[test]
    fn the_game_always_gets_a_user_folder() {
        use std::path::Path;
        let layout = RegionLayout {
            profiles: "/home/u/.aetheryte/tw/profiles".into(),
            default_user_dir: "/data/tw/ffxivConfig".into(),
            sync_state: "/data/tw/sync".into(),
        };
        let main = Path::new("/home/u/.aetheryte/tw/profiles/main/ffxivConfig");
        assert_eq!(user_folder(&layout, Some("main"), ""), main);
        // No profile: the chosen default folder, else the region's.
        assert_eq!(user_folder(&layout, None, ""), layout.default_user_dir);
        assert_eq!(
            user_folder(&layout, None, "/mnt/cfg"),
            Path::new("/mnt/cfg")
        );
        assert_eq!(user_folder(&layout, Some("main"), "/mnt/cfg"), main);
    }

    #[test]
    fn a_link_profile_wins_for_the_run_and_default_means_none() {
        assert_eq!(effective_profile(None, ""), None);
        assert_eq!(effective_profile(None, "main"), Some("main"));
        assert_eq!(effective_profile(Some("alt"), "main"), Some("alt"));
        // "default" is the default folder's sync key, never a profile.
        assert_eq!(effective_profile(Some("default"), "main"), None);
        assert_eq!(effective_profile(None, "default"), None);
    }

    #[test]
    fn the_default_syncs_under_its_own_key() {
        assert_eq!(sync_key(None), "default");
        assert_eq!(sync_key(Some("main")), "main");
        assert_eq!(sync_caption(None), "在電腦之間同步預設設定。");
        assert_eq!(sync_caption(Some("main")), "在電腦之間同步設定檔「main」。");
    }

    #[test]
    fn the_picker_lists_usable_profile_folders() {
        let names = ["zeta", "default", "main", "bad name", "a.b", "alt-2"];
        assert_eq!(
            listed_profiles(names.map(str::to_owned)),
            ["alt-2", "main", "zeta"]
        );
    }

    #[test]
    fn a_new_profile_name_is_checked() {
        let existing = ["main".to_owned()];
        assert_eq!(check_new_profile("alt_2", &existing), Ok(()));
        assert_eq!(
            check_new_profile("default", &existing),
            Err("default 是保留名稱")
        );
        assert_eq!(
            check_new_profile("main", &existing),
            Err("已經有同名的設定檔")
        );
        for bad in ["a b", "a.b", "主要", "x/y"] {
            assert_eq!(
                check_new_profile(bad, &existing),
                Err("名稱只能使用英數字、- 或 _"),
                "{bad}"
            );
        }
    }

    #[test]
    fn renaming_a_profile_moves_its_files_and_forgets_both_sync_records() {
        let dir = std::env::temp_dir().join(format!("aetheryte-rename-{}", std::process::id()));
        let layout = RegionLayout {
            profiles: dir.join("profiles"),
            default_user_dir: dir.join("default"),
            sync_state: dir.join("sync"),
        };
        std::fs::create_dir_all(layout.profiles.join("main/ffxivConfig")).unwrap();
        std::fs::write(layout.profiles.join("main/ffxivConfig/FFXIV.cfg"), "main").unwrap();
        std::fs::create_dir_all(&layout.sync_state).unwrap();
        for name in ["main", "raider", "alt"] {
            std::fs::write(layout.sync_state.join(format!("{name}.json")), "{}").unwrap();
        }
        rename_profile(&layout, "main", "raider").unwrap();
        let moved = std::fs::read(layout.profiles.join("raider/ffxivConfig/FFXIV.cfg"));
        let main_left = layout.profiles.join("main").exists();
        let records: Vec<_> = std::fs::read_dir(&layout.sync_state)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(moved.unwrap(), b"main");
        assert!(!main_left);
        assert_eq!(records, ["alt.json"]);
    }

    #[test]
    fn the_profile_info_says_when_a_link_chose_it() {
        let base = "每個設定檔有自己的按鍵、介面與角色設定。也可以用 --profile main 或 aetheryte://launch?profile=main 指定，這時以指定的為準。";
        assert_eq!(profile_info(None), base);
        assert_eq!(
            profile_info(Some("alt")),
            format!("{base}\n\n這次由連結或 --profile 指定為「alt」，儲存的選擇不變。")
        );
    }

    #[test]
    fn a_missing_settings_folder_says_why() {
        let (title, body) = missing_settings_folder("~/.aetheryte/profiles/main/ffxivConfig");
        assert_eq!(title, "找不到遊戲設定資料夾");
        assert_eq!(
            body,
            "遊戲第一次執行後才會建立這個資料夾。\n~/.aetheryte/profiles/main/ffxivConfig"
        );
    }

    #[test]
    fn only_a_run_under_ten_seconds_is_a_failure() {
        // The game exits with 1 on a normal quit, so the code alone means nothing.
        for code in [0, 1, -1, 3] {
            assert_eq!(game_exit_error(10, code), None, "{code}");
            assert_eq!(game_exit_error(3600, code), None, "{code}");
        }
        assert_eq!(
            game_exit_error(9, 0).as_ref().map(words::show).as_deref(),
            Some("遊戲啟動後立即結束（結束代碼 0），請再試一次。")
        );
        assert_eq!(
            game_exit_error(2, 3).as_ref().map(words::show).as_deref(),
            Some("遊戲啟動後立即結束（結束代碼 3），請再試一次。")
        );
    }

    #[test]
    fn quitting_during_a_game_session_asks_first() {
        for phase in [Phase::Launching, Phase::Running] {
            assert!(quit_needs_confirm(phase, false), "{phase:?}");
        }
        // After the game: the upload, a conflict or a failed upload still has settings to push.
        for phase in [Phase::Syncing, Phase::Conflict, Phase::Failed] {
            assert!(quit_needs_confirm(phase, true), "{phase:?}");
        }
        for phase in [
            Phase::Ready,
            Phase::Failed,
            Phase::Conflict,
            Phase::Syncing,
            Phase::Patching,
        ] {
            assert!(!quit_needs_confirm(phase, false), "{phase:?}");
        }
    }

    #[test]
    fn the_tray_menu_follows_the_session_and_the_window() {
        use TrayEntry::*;
        assert_eq!(
            tray_menu(Phase::Ready, false, true),
            [
                Toggle {
                    label: "隱藏 Aetheryte",
                    show: false
                },
                Separator,
                Quit
            ]
        );
        assert_eq!(
            tray_menu(Phase::Running, false, false),
            [
                Status("遊戲執行中"),
                Toggle {
                    label: "顯示 Aetheryte",
                    show: true
                },
                Separator,
                Quit
            ]
        );
        assert_eq!(
            tray_menu(Phase::Syncing, true, false)[0],
            Status("正在同步角色設定…")
        );
        // A sync before login is not a game session.
        assert_eq!(
            tray_menu(Phase::Syncing, false, true)[0],
            Toggle {
                label: "隱藏 Aetheryte",
                show: false
            }
        );
        assert_eq!(
            tray_menu(Phase::Failed, true, true)[0],
            Toggle {
                label: "隱藏 Aetheryte",
                show: false
            }
        );
    }

    #[test]
    fn default_is_reserved_in_any_case() {
        for name in ["default", "Default", "DEFAULT"] {
            assert_eq!(effective_profile(Some(name), "main"), None, "{name}");
            assert_eq!(effective_profile(None, name), None, "{name}");
            assert_eq!(
                check_new_profile(name, &[]),
                Err("default 是保留名稱"),
                "{name}"
            );
        }
        let names = ["Default", "main", "DEFAULT"].map(str::to_owned);
        assert_eq!(listed_profiles(names), ["main"]);
    }

    #[test]
    fn a_failed_save_keeps_the_old_setting() {
        let mut config = (String::from("/games/a"), 1);
        assert!(!change_or_restore(
            &mut config,
            |c| &mut c.0,
            "/games/b".into(),
            |c| {
                assert_eq!(c.0, "/games/b", "save sees the new value");
                false
            }
        ));
        assert_eq!(config.0, "/games/a");
        assert!(change_or_restore(
            &mut config,
            |c| &mut c.0,
            "/games/b".into(),
            |_| true
        ));
        assert_eq!(config.0, "/games/b");
    }

    #[test]
    fn a_stuck_verification_times_out() {
        // Each wait is armed in its phase and expires only if the attempt is still there.
        assert!(Phase::Submitting.expires(Phase::Submitting));
        assert!(Phase::Verifying.expires(Phase::Verifying));
        // The 20 s reply wait must not cut reCAPTCHA short once verifying started.
        assert!(!Phase::Verifying.expires(Phase::Submitting));
        for phase in [Phase::LoggingIn, Phase::Ready, Phase::Running] {
            assert!(!phase.expires(Phase::Verifying), "{phase:?}");
            assert!(!phase.expires(phase), "{phase:?}");
        }
    }

    #[test]
    fn launch_does_not_lock_the_page() {
        for phase in [
            Phase::Ready,
            Phase::Submitting,
            Phase::Verifying,
            Phase::LoggingIn,
        ] {
            assert!(!phase.locks_fields(), "{phase:?}");
        }
        for phase in [
            Phase::Runtime,
            Phase::Checking,
            Phase::Patching,
            Phase::Syncing,
            Phase::Running,
        ] {
            assert!(phase.locks_fields(), "{phase:?}");
        }
    }

    #[test]
    fn install_offer_and_conflict_wait_for_the_user() {
        assert!(!Phase::Offer { resume: false }.busy());
        assert!(!Phase::Conflict.button(true, false).enabled);
        assert!(Phase::Conflict.button(true, true).enabled);
        assert_eq!(
            Phase::Offer { resume: true }.button(false, false).label,
            "繼續安裝遊戲"
        );
    }

    #[test]
    fn parses_page_messages() {
        assert_eq!(
            parse_page_message(r#"{"type":"ready","origin":"x","recaptchaLoaded":true}"#),
            Some(PageMessage::Ready { recaptcha: true })
        );
        assert_eq!(
            parse_page_message(r#"{"type":"validity","valid":true,"email":"a@b.c"}"#),
            Some(PageMessage::Validity {
                valid: true,
                email: "a@b.c".into()
            })
        );
        assert_eq!(
            parse_page_message(r#"{"type":"size","height":212.5}"#),
            Some(PageMessage::Size(212.5))
        );
        assert_eq!(parse_page_message(r#"{"type":"size","height":-1}"#), None);
        assert_eq!(parse_page_message(r#"{"type":"unknown"}"#), None);
        assert_eq!(parse_page_message("not json"), None);
        assert!(matches!(
            parse_page_message(r#"{"type":"submit_login","attempt":4,"email":"61"}"#),
            Some(PageMessage::SubmitLogin {
                attempt: Some(4),
                ..
            })
        ));
        assert_eq!(
            parse_page_message(r#"{"type":"submit_error","attempt":5,"reason":"locked"}"#),
            Some(PageMessage::SubmitError {
                attempt: Some(5),
                message: String::new()
            })
        );
        assert_eq!(
            parse_page_message(r#"{"type":"verifying"}"#),
            Some(PageMessage::Verifying { attempt: None })
        );
    }

    #[test]
    fn opens_only_https_links() {
        assert!(is_https("https://policies.google.com/privacy"));
        assert!(!is_https("http://example.com"));
        assert!(!is_https("file:///etc/passwd"));
        assert!(!is_https(
            "aetheryte-web://aetheryte.ffxiv.com.tw/index.html"
        ));
        assert!(!is_https("javascript:alert(1)"));
        assert!(!is_https(""));
    }

    #[test]
    fn theme_carries_every_contract_variable() {
        let message = theme_message(true, "#81d0ff", None);
        assert_eq!(message["platform"], "linux");
        assert_eq!(message["scheme"], "dark");
        assert_eq!(message["vars"]["--ae-focus-style"], "ring");
        assert_eq!(message["vars"]["--ae-focus"], "#81d0ff80");
        for name in [
            "--ae-font",
            "--ae-text",
            "--ae-text-secondary",
            "--ae-field-bg",
            "--ae-field-border",
            "--ae-field-border-bottom",
            "--ae-focus",
            "--ae-focus-style",
            "--ae-icon-cell",
            "--ae-warning",
            "--ae-error",
            "--ae-success",
            "--ae-radius",
            "--ae-field-height",
        ] {
            assert!(message["vars"][name].is_string(), "{name}");
        }
        assert_ne!(
            theme_message(false, "#000000", None)["vars"]["--ae-text"],
            message["vars"]["--ae-text"]
        );
    }

    #[test]
    fn themes_recolour_the_window_and_the_page_alike() {
        use aetheryte_core::theme::theme;
        let system = theme(None);
        assert_eq!(theme_css(system, true, false), "");

        let classic = theme(Some("classic-ff"));
        let css = theme_css(classic, true, false);
        assert!(css.contains("--window-bg-color: #22009C;"));
        assert!(css.contains("--accent-bg-color: #5150C7;"));
        assert_eq!(theme_css(classic, true, true), "", "high contrast wins");
        let vars = &theme_message(true, "#5150c7", classic.surfaces)["vars"];
        assert_eq!(vars["--ae-field-bg"], "#1A0078");
        assert_eq!(vars["--ae-text"], "#FFFFFF");

        let starlight = theme(Some("starlight"));
        let (light, dark) = (
            theme_css(starlight, false, false),
            theme_css(starlight, true, false),
        );
        assert!(light.contains("--accent-bg-color: #664229;"));
        assert!(dark.contains("--accent-bg-color: #E6CF73;"));
        assert!(!light.contains("--window-bg-color"));
    }

    #[test]
    fn every_theme_keeps_its_accent_pair_and_yields_to_high_contrast() {
        for theme in aetheryte_core::theme::THEMES {
            for (dark, accent) in [(false, theme.light), (true, theme.dark)] {
                assert!(theme_css(theme, dark, true).is_empty(), "{}", theme.id);
                let css = theme_css(theme, dark, false);
                if let Some(a) = accent {
                    for (token, value) in [
                        ("accent-bg", a.accent),
                        ("accent-fg", a.on_accent),
                        ("accent", a.link),
                    ] {
                        assert!(
                            css.contains(&format!("--{token}-color: {value};")),
                            "{}",
                            theme.id
                        );
                    }
                } else {
                    assert!(!css.contains("--accent"), "{}", theme.id);
                }
                assert_eq!(css.contains("splitbutton"), !dark && accent.is_some());
                assert_eq!(css.contains("--window-bg-color"), theme.surfaces.is_some());
                if dark && theme.surfaces.is_some() {
                    let message = theme_message(dark, "#000000", theme.surfaces);
                    let error = message["vars"]["--ae-error"].as_str().unwrap();
                    assert!(css.contains(&format!("--error-color: {error};")));
                }
            }
        }
    }

    #[test]
    fn version_target_ignores_expansions() {
        let patches = [
            (Repository::Game, "2026.11.01.0000.0000"),
            (Repository::Expansion(1), "2026.12.24.0000.0000"),
            (Repository::Game, "2026.12.01.0000.0000"),
        ];
        assert_eq!(
            patch_target(patches).as_deref(),
            Some("2026.12.01.0000.0000")
        );
        assert_eq!(
            patch_target([(Repository::Expansion(2), "2027.01.01.0000.0000")]),
            None
        );
    }

    #[test]
    fn version_line_follows_patching() {
        assert_eq!(
            version_line(Some("a"), Some("b"), true).as_deref(),
            Some("遊戲 a → b")
        );
        assert_eq!(
            version_line(Some("a"), None, false).as_deref(),
            Some("遊戲 a · 已是最新")
        );
        assert_eq!(version_line(Some("a"), Some("b"), false), None);
        assert_eq!(version_line(None, None, false), None);
    }

    #[test]
    fn formats_sizes_and_times() {
        assert_eq!(size_text(1_572_864), "1.5 MB");
        assert_eq!(size_text(3 * 1_073_741_824), "3.0 GB");
        assert_eq!(amount_text(1, 0), "100% · 0.0 MB / 0.0 MB");
        assert_eq!(remaining_text(59), "剩餘不到 1 分鐘");
        assert_eq!(remaining_text(61), "剩餘約 2 分鐘");
        assert_eq!(remaining_text(3_720), "剩餘約 1 小時 2 分");
        assert_eq!(elapsed_text(2_537), "00:42:17");
        assert_eq!(updated_text(30), "剛剛更新");
        assert_eq!(updated_text(150), "2 分鐘前更新");
        assert_eq!(updated_text(7_300), "2 小時前更新");
    }

    #[test]
    fn runtime_versions_come_from_the_pinned_urls() {
        assert_eq!(release_tag(aetheryte_core::proton::UMU.url), "1.4.4");
        assert_eq!(
            release_tag(aetheryte_core::proton::PROTON.url),
            "GE-Proton11-16"
        );
        assert_eq!(release_tag("https://example.com/x"), "");
    }

    #[test]
    fn running_hint_matches_what_happens_after_exit() {
        assert!(running_hint(false).contains("自動關閉"));
        assert!(running_hint(true).contains("同步"));
        assert!(!running_hint(true).contains("登入畫面"));
    }

    #[test]
    fn news_shows_only_whole_rows() {
        assert_eq!(rows_that_fit(300, 43), 6);
        assert_eq!(rows_that_fit(301, 43), 7);
        assert_eq!(rows_that_fit(42, 43), 0);
        assert_eq!(rows_that_fit(-5, 43), 0);
        assert_eq!(rows_that_fit(300, 0), 0);
        // Rows stretch so the last one ends on the list's bottom edge.
        for target in 280..330 {
            let base = [46, 47, 46, 47, 46, 47];
            let rows = stretch_rows(&base, target);
            assert_eq!(rows.iter().sum::<i32>(), target);
            assert!(
                rows.iter()
                    .zip(base)
                    .all(|(row, base)| (0..=9).contains(&(row - base)))
            );
        }
        assert_eq!(stretch_rows(&[46, 46], 80), [46, 46]);
    }

    #[test]
    fn worlds_and_news() {
        let world = |status| World {
            name: "伊弗利特".into(),
            status,
            can_create: true,
        };
        let overall = |statuses: &[i64]| {
            let worlds: Vec<_> = statuses.iter().map(|s| world(*s)).collect();
            WorldTone::overall(Some(&worlds))
        };
        assert_eq!(overall(&[1, 1]), WorldTone::Normal);
        assert_eq!(overall(&[1, 3, 2, 4]), WorldTone::Normal);
        assert_eq!(overall(&[4, 0, 2]), WorldTone::Down);
        assert_eq!(overall(&[]), WorldTone::Unknown);
        assert_eq!(WorldTone::overall(None), WorldTone::Unknown);
        assert_eq!(WorldTone::Normal.css_class(), "success");
        assert_eq!(WorldTone::Down.css_class(), "error");
        assert_eq!(WorldTone::Normal.summary(), "伺服器狀態");
        assert!(WorldTone::Unknown.summary().contains("無法載入"));
        let texts: Vec<_> = (0..=4).map(world_text_class).collect();
        assert_eq!(
            texts,
            [Some("error"), None, Some("success"), Some("success"), None]
        );
        let dots: Vec<_> = (0..=4).map(world_dot_class).collect();
        assert_eq!(dots, ["error", "success", "success", "success", "success"]);
        assert_eq!(world_status_text(2), "特別優待");
        assert_eq!(world_status_text(9), "未知");
        let item = |category| NewsItem {
            title: String::new(),
            date: String::new(),
            category,
            link: String::new(),
            pinned: false,
        };
        let items = [item(NewsCategory::Event), item(NewsCategory::Maint)];
        assert_eq!(filter_news(&items, None).len(), 2);
        assert_eq!(filter_news(&items, Some(NewsCategory::Maint)).len(), 1);
        assert_eq!(filter_news(&items, Some(NewsCategory::Update)).len(), 0);
        assert_eq!(category_label(NewsCategory::Other), "其他");
    }

    #[test]
    fn install_type_follows_the_sandbox_path_and_distribution() {
        use std::path::Path;
        let packaged = Path::new("/usr/lib/aetheryte/aetheryte");
        let arch = "NAME=\"EndeavourOS\"\nID=endeavouros\nID_LIKE=arch\n";
        let fedora = "ID=fedora\nID_LIKE=\"rhel centos\"\n";
        assert_eq!(Install::detect(true, packaged, arch), Install::Flatpak);
        assert_eq!(Install::detect(false, packaged, arch), Install::Aur);
        assert_eq!(Install::detect(false, packaged, "ID=arch\n"), Install::Aur);
        assert_eq!(Install::detect(false, packaged, fedora), Install::Deb);
        assert_eq!(
            Install::detect(false, packaged, "ID=archer\n"),
            Install::Deb
        );
        assert_eq!(Install::detect(false, packaged, ""), Install::Deb);
        let unpacked = Path::new("/home/me/aetheryte/aetheryte");
        assert_eq!(Install::detect(false, unpacked, arch), Install::Tarball);
    }

    #[test]
    fn only_the_tarball_asks_for_a_file_and_opens_it() {
        let notes = "https://example.com/v0.3.0";
        let tarball = "https://example.com/aetheryte.tar.gz";
        let file = Some(tarball);
        assert_eq!(Install::Tarball.file_key(), Some("linux-x86_64"));
        assert_eq!(Install::Tarball.target(notes, file), tarball);
        assert_eq!(Install::Tarball.target(notes, Some("http://x")), notes);
        assert_eq!(Install::Tarball.target(notes, None), notes);
        assert_eq!(Install::Tarball.action(), "前往下載");
        for install in [Install::Flatpak, Install::Deb, Install::Aur] {
            assert_eq!(install.file_key(), None);
        }
        assert_eq!(Install::Deb.target(notes, file), notes);
        assert!(
            Install::Flatpak
                .target(notes, file)
                .starts_with("appstream://")
        );
    }

    #[test]
    fn highlights_prefer_the_chosen_language() {
        let mut notes = std::collections::BTreeMap::new();
        assert!(update_highlights(&notes, Language::Chinese).is_empty());
        notes.insert("en".to_owned(), vec!["New".to_owned()]);
        assert_eq!(update_highlights(&notes, Language::Chinese), ["New"]);
        notes.insert("zh-TW".to_owned(), vec!["新功能".to_owned()]);
        assert_eq!(update_highlights(&notes, Language::Chinese), ["新功能"]);
        assert_eq!(update_highlights(&notes, Language::English), ["New"]);
    }

    // 2026-12-20 14:32 as local wall-clock seconds.
    const NOW: i64 = 1_797_777_120;

    #[test]
    fn update_times_read_as_today_yesterday_or_a_date() {
        let minute = 60;
        assert_eq!(
            update_time_label(NOW - (14 * 60 + 27) * minute, NOW),
            "今天 00:05"
        );
        assert_eq!(
            update_time_label(NOW - (14 * 60 + 33) * minute, NOW),
            "昨天 23:59"
        );
        assert_eq!(
            update_time_label(NOW - (40 * 60 + 27) * minute, NOW),
            "2026/12/18 22:05"
        );
        assert_eq!(update_time_label(951_782_400, NOW), "2000/02/29 00:00");
    }

    #[test]
    fn the_update_row_follows_the_checks() {
        let checked = UpdateChecks {
            last_checked: Some(NOW),
            ..Default::default()
        };
        let latest = update_status(&checked, NOW);
        assert_eq!(latest.line, "已是最新版本 · 上次檢查：今天 14:32");
        assert!(latest.enabled && !latest.opens_update);

        let checking = UpdateChecks {
            checking: true,
            ..checked
        };
        assert!(!update_status(&checking, NOW).enabled);

        let failed = UpdateChecks {
            failure: Some("network"),
            last_attempt: Some(NOW),
            last_checked: Some(NOW - 86_400),
            ..Default::default()
        };
        let status = update_status(&failed, NOW);
        assert_eq!(status.line, "無法連線到更新伺服器 · 上次嘗試：今天 14:32");
        assert_eq!(status.detail.as_deref(), Some("上次成功檢查：昨天 14:32"));
        assert!(status.enabled);

        let found = UpdateChecks {
            found: Some("0.3.2"),
            ..checked
        };
        let status = update_status(&found, NOW);
        assert_eq!(status.line, "有新版本 0.3.2 · 上次檢查：今天 14:32");
        assert_eq!(status.action, "查看更新");
        assert!(status.opens_update);

        let keyless = UpdateChecks {
            failure: Some("not_configured"),
            last_attempt: Some(NOW),
            ..Default::default()
        };
        let status = update_status(&keyless, NOW);
        assert_eq!(status.line, "這個版本沒有內建更新金鑰，不會檢查更新");
        assert!(!status.enabled);
        assert_eq!(
            update_status(&UpdateChecks::default(), NOW).line,
            "尚未檢查更新"
        );
    }
}
