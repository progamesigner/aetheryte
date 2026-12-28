use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aetheryte_core::auth::{self, LoginCredentials, LoginSession};
use aetheryte_core::feeds::{self, News, NewsCategory, World};
use aetheryte_core::launch::{self, LaunchSpec};
use aetheryte_core::layout::{self, RegionLayout};
use aetheryte_core::machine::StateMachine;
use aetheryte_core::patch::{self, CheckResult, InstallState, PatchProgress, PatchRequest};
use aetheryte_core::protocol::{ErrorKind, Intent};
use aetheryte_core::proton::{self, ProtonLayout};
use aetheryte_core::region::Region;
use aetheryte_core::runtime::Runtime;
use aetheryte_core::secrets::{self, SecretKind};
use aetheryte_core::sync::{self, Side, SyncOutcome, SyncSpec};
use aetheryte_core::text::{Language, Message};
use aetheryte_core::theme::{self, Scheme, Theme};
use aetheryte_core::totp::Code;
use aetheryte_core::update::{self, Available};
use relm4::MessageBroker;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gdk, gio, glib};
use relm4::prelude::*;
use serde_json::{Value, json};
use webkit6::prelude::*;

use crate::config::{Account, Config};
use crate::gamemode;
use crate::logic::{self, PageMessage, Phase, Retry};
use crate::ui::{self, Widgets};
use crate::words::{self, live, t, tf};

pub const APP_ID: &str = "com.progamesigner.Aetheryte";
const PAGE: &str = "aetheryte-web://aetheryte.ffxiv.com.tw/index.html";
/// A page that never answers `request_submit` must not hold the launcher forever.
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long reCAPTCHA may take once the page reports it is verifying.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(120);
const BANNER_INTERVAL: u32 = 6;
static BROKER: MessageBroker<Msg> = MessageBroker::new();

/// The folders the settings pick with a file chooser.
#[derive(Clone, Copy)]
pub enum Folder {
    Game,
    Sync,
    UserDefault,
}

// Messages contain credentials and session IDs, so Relm4 tracing must never print their payloads.
pub enum Msg {
    Start(Vec<String>),
    Prepared(Result<(), Message>),
    Progress(u64, u64),
    Checked(Result<CheckResult, Message>),
    Patching(PatchProgress),
    Patched(Result<(), Message>),
    Web(String),
    /// The attempt and the phase the wait was armed in.
    SubmitTimeout(u64, Phase),
    /// Tagged with the Launch it answers; a fresh page cancels older ones.
    Login(u64, Result<LoginSession, Message>),
    Started(u32),
    Exited(Result<i32, Message>),
    /// Tagged with the sync generation; a folder change drops older results.
    Synced(u64, Result<SyncOutcome, Message>, bool),
    Action,
    Choice,
    Close,
    Tick,
    Theme,
    /// A theme id picked in the preferences.
    PickTheme(&'static str),
    /// None follows the system.
    PickLanguage(Option<Language>),
    /// Frames per second; 0 sets no limit.
    PickFrameLimit(u32),
    ShowHud(bool),
    GameMode(bool),
    ReloadPage,
    /// The web view started a new load; the old page and its login are gone.
    PageLoading,
    Worlds(Result<Vec<World>, String>),
    WorldsOpened,
    News(Result<News, String>),
    BannerImage(usize, Vec<u8>),
    BannerTick,
    BannerStep(i32),
    BannerPaused(bool),
    BannerActivated(usize),
    NewsActivated(i32),
    MoreNews,
    Category(Option<String>),
    NewsFit(usize),
    OpenUrl(String),
    OpenGameDir,
    OpenGameSettings,
    OpenPrefix,
    OpenLogs,
    OpenWinecfg,
    ConfirmRebuildPrefix,
    RebuildPrefix,
    PrefixRebuilt(Result<(), Message>),
    Preferences,
    PreferencesClosed,
    Shortcuts,
    About,
    PickFolder(Folder),
    GameDir(String),
    SyncDir(Option<String>),
    /// None restores the default settings folder.
    UserDir(Option<String>),
    /// Empty is 預設.
    Profile(String),
    NewProfile,
    CreateProfile(String),
    AskRenameProfile(String),
    RenameProfile {
        from: String,
        to: String,
    },
    AskDeleteProfile(String),
    DeleteProfile(String),
    /// The tray icon was registered (Some) or there is no panel to show it (None).
    Tray(Option<crate::tray::Handle>),
    /// The panel hosting tray icons went away or came back.
    TrayAvailable(bool),
    TrayToggle,
    /// 結束 from the tray; the close button sends Close, which quits the same way.
    Quit,
    WindowVisible(bool),
    /// An account id from the account menu.
    PickAccount(String),
    NewAccount,
    ManageAccounts,
    ShowAccountsPage,
    AddAccount(AccountForm),
    /// Opens the dialog that changes this part of the account.
    EditAccount(String, AccountPart),
    RenameAccount {
        id: String,
        name: String,
        email: String,
    },
    /// Saves an account's secret; None forgets the saved one.
    StoreSecret(String, SecretKind, Option<String>),
    AskRemoveAccount(String),
    RemoveAccount(String),
    /// The account and its password as read from the keyring; None when none is saved.
    SecretRead(String, Result<Option<String>, &'static str>),
    /// The account, which secret, and whether it is now saved.
    SecretStored(String, SecretKind, Result<bool, &'static str>),
    /// The account's current one-time password; None when it keeps no key.
    TotpRead(String, Result<Option<Code>, &'static str>),
    /// A code expired; only the latest timer's generation refreshes it.
    TotpRefresh(u64),
    /// A check's answer: a newer release or none, else the core's failure kind.
    UpdateChecked(Result<Option<Box<Available>>, &'static str>),
    CheckUpdate,
    /// Preferences' update button: checks, or shows the release already found.
    UpdateButton,
    UpdateLater,
    UpdateAction,
    UpdateNotes,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Start(_) => "Start",
            Self::Prepared(_) => "Prepared",
            Self::Progress(..) => "Progress",
            Self::Checked(_) => "Checked",
            Self::Patching(_) => "Patching",
            Self::Patched(_) => "Patched",
            Self::Web(_) => "Web",
            Self::SubmitTimeout(..) => "SubmitTimeout",
            Self::Login(..) => "Login",
            Self::Started(_) => "Started",
            Self::Exited(_) => "Exited",
            Self::Synced(..) => "Synced",
            Self::Action => "Action",
            Self::Choice => "Choice",
            Self::Close => "Close",
            Self::Tick => "Tick",
            Self::Theme => "Theme",
            Self::PickTheme(_) => "PickTheme",
            Self::PickLanguage(_) => "PickLanguage",
            Self::PickFrameLimit(_) => "PickFrameLimit",
            Self::ShowHud(_) => "ShowHud",
            Self::GameMode(_) => "GameMode",
            Self::ReloadPage => "ReloadPage",
            Self::PageLoading => "PageLoading",
            Self::UpdateChecked(_) => "UpdateChecked",
            Self::CheckUpdate => "CheckUpdate",
            Self::UpdateButton => "UpdateButton",
            Self::UpdateLater => "UpdateLater",
            Self::UpdateAction => "UpdateAction",
            Self::UpdateNotes => "UpdateNotes",
            Self::Worlds(_) => "Worlds",
            Self::WorldsOpened => "WorldsOpened",
            Self::News(_) => "News",
            Self::BannerImage(..) => "BannerImage",
            Self::BannerTick => "BannerTick",
            Self::BannerStep(_) => "BannerStep",
            Self::BannerPaused(_) => "BannerPaused",
            Self::BannerActivated(_) => "BannerActivated",
            Self::NewsActivated(_) => "NewsActivated",
            Self::MoreNews => "MoreNews",
            Self::Category(_) => "Category",
            Self::NewsFit(_) => "NewsFit",
            Self::OpenUrl(_) => "OpenUrl",
            Self::OpenGameDir => "OpenGameDir",
            Self::OpenGameSettings => "OpenGameSettings",
            Self::OpenPrefix => "OpenPrefix",
            Self::OpenLogs => "OpenLogs",
            Self::OpenWinecfg => "OpenWinecfg",
            Self::ConfirmRebuildPrefix => "ConfirmRebuildPrefix",
            Self::RebuildPrefix => "RebuildPrefix",
            Self::PrefixRebuilt(_) => "PrefixRebuilt",
            Self::Preferences => "Preferences",
            Self::PreferencesClosed => "PreferencesClosed",
            Self::Shortcuts => "Shortcuts",
            Self::About => "About",
            Self::PickFolder(_) => "PickFolder",
            Self::GameDir(_) => "GameDir",
            Self::SyncDir(_) => "SyncDir",
            Self::UserDir(_) => "UserDir",
            Self::Profile(_) => "Profile",
            Self::NewProfile => "NewProfile",
            Self::CreateProfile(_) => "CreateProfile",
            Self::AskRenameProfile(_) => "AskRenameProfile",
            Self::RenameProfile { .. } => "RenameProfile",
            Self::AskDeleteProfile(_) => "AskDeleteProfile",
            Self::DeleteProfile(_) => "DeleteProfile",
            Self::Tray(_) => "Tray",
            Self::TrayAvailable(_) => "TrayAvailable",
            Self::TrayToggle => "TrayToggle",
            Self::Quit => "Quit",
            Self::WindowVisible(_) => "WindowVisible",
            Self::PickAccount(_) => "PickAccount",
            Self::NewAccount => "NewAccount",
            Self::ManageAccounts => "ManageAccounts",
            Self::ShowAccountsPage => "ShowAccountsPage",
            Self::AddAccount(_) => "AddAccount",
            Self::EditAccount(..) => "EditAccount",
            Self::RenameAccount { .. } => "RenameAccount",
            Self::StoreSecret(..) => "StoreSecret",
            Self::AskRemoveAccount(_) => "AskRemoveAccount",
            Self::RemoveAccount(_) => "RemoveAccount",
            Self::SecretRead(..) => "SecretRead",
            Self::SecretStored(..) => "SecretStored",
            Self::TotpRead(..) => "TotpRead",
            Self::TotpRefresh(..) => "TotpRefresh",
        })
    }
}

/// What 新增帳號 submits; the secrets are only ever held in memory, and None saves none.
pub struct AccountForm {
    pub name: String,
    pub email: String,
    pub password: Option<String>,
    /// A key already checked.
    pub totp_key: Option<String>,
}

/// The parts of a saved account that change on their own.
#[derive(Clone, Copy)]
pub enum AccountPart {
    Name,
    Password,
    Totp,
}

pub struct App {
    machine: StateMachine,
    config: Config,
    data: PathBuf,
    /// This region's profile, default settings and sync record folders.
    layout: RegionLayout,
    phase: Phase,
    after_game: bool,
    game_error: Option<Message>,
    /// The title over the progress bar or the failure in its place.
    title: Message,
    /// The last login error the page was given.
    login_error: Option<Message>,
    game_version: Option<String>,
    patch_target: Option<String>,
    installing: bool,
    retry: Retry,
    sync_generation: u64,
    conflict_revision: String,
    /// The last email the page reported, sent back as a prefill after every ready.
    email: String,
    page_lock: logic::PageLock,
    account_fill: logic::AccountFill,
    /// The last good world list; a failed refresh keeps showing it.
    worlds: Option<Vec<World>>,
    hold: Option<gio::ApplicationHoldGuard>,
    page_ready: bool,
    /// Bumped by every one-time password read, so an older refresh timer does nothing.
    totp_generation: std::cell::Cell<u64>,
    /// Bumped by every Launch; a timeout for an older one is ignored.
    submit: u64,
    started: Option<Instant>,
    game_mode_pid: Option<u32>,
    clock: Option<glib::SourceId>,
    worlds_at: Option<Instant>,
    news: Option<News>,
    shown_links: Vec<String>,
    /// How many news rows fit without scrolling.
    news_limit: usize,
    banner_links: Vec<String>,
    pictures: Vec<gtk::Picture>,
    rotation: Option<glib::SourceId>,
    /// The pause button on the banner.
    rotation_paused: bool,
    announced: String,
    tray: Option<crate::tray::Handle>,
    /// A panel shows the tray icon, so hiding the window cannot strand the app.
    tray_available: bool,
    window_visible: bool,
    install: logic::Install,
    update: Option<Available>,
    /// 稍後 folds the pill to an icon with a dot until the next launch.
    update_folded: bool,
    update_checking: bool,
    /// This run's failed check, as the core's kind; cleared by the next good one.
    update_failure: Option<&'static str>,
    /// Unix time of this run's last check, good or not.
    update_attempt: Option<i64>,
}

impl Component for App {
    type Init = ();
    type Input = Msg;
    type Output = ();
    type CommandOutput = ();
    type Root = adw::ApplicationWindow;
    type Widgets = Widgets;

    fn init_root() -> Self::Root {
        adw::ApplicationWindow::builder()
            .title("Aetheryte")
            .default_width(1200)
            .default_height(860)
            .width_request(900)
            // At 900 × 700 the 3:1 banner still leaves room for about six news rows.
            .height_request(700)
            .build()
    }

    fn init(_: (), root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let data = glib::user_data_dir().join("aetheryte");
        let mut config = Config::load(std::fs::read(data.join("config.json")).ok().as_deref());
        let layout =
            layout::region_layout(Region::Taiwan, &glib::home_dir().join(".aetheryte"), &data);
        if config.here().game_dir.is_empty() {
            // Suggested only; it is saved once the user picks a folder.
            config.here_mut().game_dir = Region::Taiwan
                .default_install_dir()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        words::set_language(chosen_language(&config));
        let input = sender.input_sender().clone();
        let widgets = ui::build(&root, &input, login_view(input.clone()));
        words::typeset(root.upcast_ref());
        install_actions(&input);
        let style = adw::StyleManager::default();
        for name in ["dark", "accent-color", "high-contrast"] {
            let input = input.clone();
            style.connect_notify_local(Some(name), move |_, _| input.emit(Msg::Theme));
        }
        let input = sender.input_sender().clone();
        root.connect_close_request(move |_| {
            input.emit(Msg::Close);
            glib::Propagation::Stop
        });
        let input = sender.input_sender().clone();
        root.connect_visible_notify(move |root| input.emit(Msg::WindowVisible(root.is_visible())));
        crate::tray::spawn(sender.input_sender().clone(), root.is_visible());
        fetch_worlds(sender.input_sender().clone());
        let install = logic::Install::detect(
            Path::new("/.flatpak-info").exists(),
            &std::env::current_exe().unwrap_or_default(),
            &std::fs::read_to_string("/etc/os-release").unwrap_or_default(),
        );
        sender.input(Msg::CheckUpdate);
        // A launcher left open for days still hears about a release.
        let input = sender.input_sender().clone();
        glib::timeout_add_seconds_local(6 * 60 * 60, move || {
            input.emit(Msg::CheckUpdate);
            glib::ControlFlow::Continue
        });
        let input = sender.input_sender().clone();
        std::thread::spawn(move || {
            input.emit(Msg::News(
                feeds::fetch_news(Region::Taiwan).map_err(|error| error.to_string()),
            ))
        });
        let model = Self {
            machine: StateMachine::new(),
            config,
            data,
            layout,
            phase: Phase::Idle,
            after_game: false,
            game_error: None,
            title: Message::from(""),
            login_error: None,
            game_version: None,
            patch_target: None,
            installing: false,
            retry: Retry::Prepare,
            sync_generation: 0,
            conflict_revision: String::new(),
            email: String::new(),
            page_lock: logic::PageLock::default(),
            account_fill: logic::AccountFill::default(),
            worlds: None,
            hold: None,
            page_ready: false,
            totp_generation: std::cell::Cell::new(0),
            submit: 0,
            started: None,
            game_mode_pid: None,
            clock: None,
            worlds_at: None,
            news: None,
            shown_links: Vec::new(),
            news_limit: 0,
            banner_links: Vec::new(),
            pictures: Vec::new(),
            rotation: None,
            rotation_paused: false,
            announced: String::new(),
            tray: None,
            tray_available: false,
            window_visible: false,
            install,
            update: None,
            update_folded: false,
            update_checking: false,
            update_failure: None,
            update_attempt: None,
        };
        model.show_account(&widgets);
        model.apply_theme(&widgets);
        ComponentParts { model, widgets }
    }

    fn update_with_view(
        &mut self,
        widgets: &mut Widgets,
        msg: Msg,
        sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        match msg {
            Msg::Start(args) => {
                root.present();
                if self.phase.busy() || self.after_game {
                    return;
                }
                if let Err(error) = launch::parse_launch_args(&args) {
                    self.fail(widgets, root, Message::from(&error));
                    return;
                }
                self.machine.dispatch(Intent::Reset);
                self.machine.dispatch(Intent::Start { args });
                self.prepare(widgets, &sender);
            }
            Msg::Progress(done, total) => {
                self.progress(widgets, Message::key("runtime.proton_downloading"), false);
                widgets.bar.set_fraction(done as f64 / total.max(1) as f64);
                widgets
                    .progress_left
                    .set_label(&logic::amount_text(done, total));
            }
            Msg::Prepared(result) => match result {
                Ok(()) => {
                    // Patching happens before login; the game cannot be running yet.
                    self.set_phase(widgets, Phase::Checking);
                    self.progress(widgets, Message::key("patch.checking"), true);
                    let request = self.patch_request();
                    let input = sender.input_sender().clone();
                    std::thread::spawn(move || {
                        input.emit(Msg::Checked(
                            patch::check(&request).map_err(|error| Message::from(&error)),
                        ))
                    });
                }
                Err(error) => self.fail(widgets, root, error),
            },
            Msg::Checked(result) => match result {
                Ok(check) => {
                    self.game_version = check.installed.game.map(|v| v.to_string());
                    let versions: Vec<_> = check
                        .patches
                        .iter()
                        .map(|patch| (patch.repository, patch.version.to_string()))
                        .collect();
                    self.patch_target = logic::patch_target(
                        versions
                            .iter()
                            .map(|(repo, version)| (*repo, version.as_str())),
                    );
                    if check.state != InstallState::Installed {
                        self.offer_install(widgets, &check);
                        return;
                    }
                    self.machine.dispatch(Intent::UpdateChecked {
                        needs_patch: check.needs_patch,
                    });
                    if !check.needs_patch {
                        self.patch_target = None;
                        self.synchronize(widgets, &sender, false, None);
                        return;
                    }
                    self.run_install(widgets, &sender, false);
                }
                Err(error) => self.patch_failed(widgets, root, ErrorKind::Network, error),
            },
            Msg::Patching(progress) => self.patch_progress(widgets, progress),
            Msg::Patched(result) => match result {
                Ok(()) => {
                    self.machine.dispatch(Intent::PatchFinished);
                    self.game_version = patch::version::InstalledVersions::read(Path::new(
                        &self.config.here().game_dir,
                    ))
                    .ok()
                    .and_then(|installed| installed.game)
                    .map(|v| v.to_string());
                    self.patch_target = None;
                    let version = self.game_version.as_deref();
                    let toast = if self.installing {
                        t("patch.installed").to_owned()
                    } else {
                        let version = version.unwrap_or(t("common.unknown"));
                        tf("patch.done", &[("version", version)])
                    };
                    widgets
                        .toasts
                        .add_toast(adw::Toast::builder().title(toast).timeout(4).build());
                    self.synchronize(widgets, &sender, false, None);
                }
                Err(error) => self.patch_failed(widgets, root, ErrorKind::Patch, error),
            },
            Msg::Web(raw) => self.page_message(widgets, &sender, root, &raw),
            Msg::SubmitTimeout(submit, armed) => {
                if submit == self.submit && self.phase.expires(armed) {
                    // Abandon the attempt so a late reply is dropped, and unlock the page's form.
                    self.submit += 1;
                    self.set_phase(widgets, Phase::Ready);
                    self.set_status(widgets, None);
                    self.login_error = Some(Message::key("login.verify_timeout"));
                    post(&widgets.web, logic::timeout_result());
                    self.fill_totp(&sender);
                }
            }
            Msg::Login(submit, _) if !self.phase.accepts_login_result(self.submit, submit) => {}
            Msg::Login(_, result) => match result {
                Err(error) => {
                    self.set_phase(widgets, Phase::Ready);
                    self.set_status(widgets, None);
                    let message = words::show(&error);
                    self.login_error = Some(error);
                    post(
                        &widgets.web,
                        json!({ "type": "login_result", "ok": false, "message": message }),
                    );
                    // The code just sent is used up; the next try needs the next one.
                    self.fill_totp(&sender);
                }
                Ok(session) => {
                    // The page's fields stay disabled while it signs in, so this email logged in.
                    let id = glib::uuid_string_random().to_string();
                    self.config.remember_account(id, &self.email);
                    save(&self.data, &self.config, widgets);
                    self.show_account(widgets);
                    self.refresh_accounts(widgets, &sender);
                    self.machine.dispatch(Intent::SubmitLogin {
                        email: String::new(),
                        password: String::new(),
                        otp: String::new(),
                        recaptcha_token: String::new(),
                    });
                    self.machine.dispatch(Intent::LoginSucceeded {
                        session_id: session.session_id.clone(),
                        remain_seconds: session.remain_seconds,
                        subscription_type: session.subscription_type,
                    });
                    let spec = LaunchSpec {
                        region: Region::Taiwan,
                        game_dir: self.config.here().game_dir.clone().into(),
                        user_path: Some(self.user_path()),
                        session_id: session.session_id,
                        runtime: Runtime::Proton,
                        data_dir: Some(self.data.clone()),
                        graphics: self.config.graphics,
                    };
                    self.set_phase(widgets, Phase::Launching);
                    self.set_status(widgets, logic::login_status(Phase::Launching));
                    let input = sender.input_sender().clone();
                    std::thread::spawn(move || {
                        let result =
                            launch::run_game(&spec, &mut |pid| input.emit(Msg::Started(pid)))
                                .map_err(|error| Message::from(&error));
                        input.emit(Msg::Exited(result));
                    });
                }
            },
            Msg::Started(pid) => {
                self.machine.dispatch(Intent::GameStarted { pid });
                if self.config.graphics.game_mode {
                    self.game_mode_pid = Some(pid);
                    std::thread::spawn(move || {
                        let _ = gamemode::register(pid);
                    });
                }
                post(&widgets.web, json!({ "type": "login_result", "ok": true }));
                self.set_phase(widgets, Phase::Running);
                self.set_status(widgets, None);
                widgets.stack.set_visible_child_name("running");
                widgets.pid.set_label(&format!("PID {pid}"));
                self.show_running_hint(widgets);
                self.started = Some(Instant::now());
                widgets.elapsed.set_label(&logic::elapsed_text(0));
                let input = sender.input_sender().clone();
                self.clock = Some(glib::timeout_add_seconds_local(1, move || {
                    input.emit(Msg::Tick);
                    glib::ControlFlow::Continue
                }));
                self.hold = root.application().map(|app| app.hold());
                // Without a tray icon a hidden window could not be brought back.
                if self.tray_available {
                    root.set_visible(false);
                }
            }
            Msg::Tick => {
                if let Some(started) = self.started {
                    widgets
                        .elapsed
                        .set_label(&logic::elapsed_text(started.elapsed().as_secs()));
                }
            }
            Msg::Exited(result) => {
                if let Some(pid) = self.game_mode_pid.take() {
                    std::thread::spawn(move || {
                        let _ = gamemode::unregister(pid);
                    });
                }
                if let Some(clock) = self.clock.take() {
                    clock.remove();
                }
                let seconds = self.started.take().map_or(0, |at| at.elapsed().as_secs());
                post(&widgets.web, json!({ "type": "reset" }));
                // The reset clears the password; a saved one goes back in for the next launch.
                self.fill_password(&sender);
                self.page_lock.page_unlocked();
                self.after_game = true;
                match result {
                    Ok(exit_code) => {
                        self.machine.dispatch(Intent::GameExited { exit_code });
                        // Settings are still pushed; then a short or failed run shows Failed.
                        self.game_error = logic::game_exit_error(seconds, exit_code);
                        self.synchronize(widgets, &sender, true, None);
                    }
                    Err(error) => {
                        self.after_game = false;
                        self.restart_machine();
                        self.retry = Retry::Prepare;
                        self.fail(widgets, root, error);
                    }
                }
            }
            Msg::Synced(generation, ..) if generation != self.sync_generation => {}
            Msg::Synced(_, result, after_game) => {
                self.after_game = after_game;
                match result {
                    Ok(SyncOutcome::Conflict { revision, files }) => {
                        self.conflict_revision = revision;
                        while let Some(child) = widgets.conflicts.first_child() {
                            widgets.conflicts.remove(&child);
                        }
                        widgets.choices.clear();
                        for file in files {
                            let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
                            let title = gtk::Label::new(Some(&file.path));
                            title.set_wrap(true);
                            title.set_xalign(0.0);
                            title.add_css_class("heading");
                            row.append(&title);
                            row.append(&ui::conflict_change(file.change));
                            let local = gtk::CheckButton::new();
                            let remote = gtk::CheckButton::new();
                            for (button, key) in
                                [(&local, "sync.this_computer"), (&remote, "sync.folder")]
                            {
                                live(button, move |button| button.set_label(Some(t(key))));
                            }
                            remote.set_group(Some(&local));
                            if (file.local != file.base) != (file.remote != file.base) {
                                if file.local != file.base {
                                    local.set_active(true);
                                } else {
                                    remote.set_active(true);
                                }
                            }
                            for button in [&local, &remote] {
                                let input = sender.input_sender().clone();
                                button.connect_toggled(move |_| input.emit(Msg::Choice));
                            }
                            row.append(&local);
                            row.append(&remote);
                            widgets.conflicts.append(&row);
                            widgets.choices.push((file.path, local, remote));
                        }
                        self.set_phase(widgets, Phase::Conflict);
                        self.set_status(widgets, None);
                        widgets.stack.set_visible_child_name("conflict");
                        self.announce(widgets, t("sync.conflict_each"));
                        if after_game {
                            attention(root, t("sync.conflict"));
                        }
                    }
                    Ok(_) if after_game => {
                        if let Some(error) = self.game_error.take() {
                            // The game failed on its own; Retry signs in again from the start.
                            self.after_game = false;
                            self.restart_machine();
                            self.retry = Retry::Prepare;
                            self.fail(widgets, root, error);
                            return;
                        }
                        self.machine.dispatch(Intent::SyncFinished);
                        if let Some(app) = root.application() {
                            app.quit();
                        }
                    }
                    Ok(_) => self.show_login(widgets, &sender),
                    Err(error) => {
                        let message = Message::key("sync.failed").with("error", error);
                        self.fail(widgets, root, message)
                    }
                }
            }
            Msg::Choice => self.refresh_button(widgets),
            Msg::Action => match self.phase {
                Phase::Offer { .. } => self.run_install(widgets, &sender, true),
                Phase::Ready => self.request_submit(widgets, &sender),
                Phase::Running if self.tray_available => root.set_visible(false),
                Phase::Conflict => self.resolve(widgets, &sender),
                Phase::Failed => match self.retry {
                    Retry::Prepare => self.prepare(widgets, &sender),
                    Retry::Pull => self.synchronize(widgets, &sender, false, None),
                    Retry::Push => self.synchronize(widgets, &sender, true, None),
                    Retry::Resolve => self.resolve(widgets, &sender),
                },
                _ => {}
            },
            Msg::Close | Msg::Quit => self.quit(root),
            Msg::Tray(handle) => {
                self.tray_available = handle.is_some();
                self.tray = handle;
                self.refresh_tray();
                self.refresh_button(widgets);
            }
            Msg::TrayAvailable(available) => {
                self.tray_available = available && self.tray.is_some();
                if !self.tray_available && !root.is_visible() {
                    root.present();
                }
                self.refresh_button(widgets);
            }
            Msg::TrayToggle => {
                if !root.is_visible() {
                    root.present();
                } else if self.tray_available {
                    root.set_visible(false);
                }
            }
            Msg::WindowVisible(visible) => {
                self.window_visible = visible;
                self.refresh_tray();
            }
            Msg::Theme => self.apply_theme(widgets),
            Msg::PickTheme(id) => {
                self.config.theme = id.to_owned();
                self.apply_theme(widgets);
                save(&self.data, &self.config, widgets);
            }
            Msg::PickLanguage(language) => {
                let saved = language.map_or("", Language::tag);
                if self.config.language != saved {
                    self.config.language = saved.to_owned();
                    save(&self.data, &self.config, widgets);
                    words::set_language(chosen_language(&self.config));
                    self.reword(widgets, &sender);
                }
            }
            Msg::PickFrameLimit(limit) => {
                self.config.graphics.frame_limit = limit;
                save(&self.data, &self.config, widgets);
            }
            Msg::ShowHud(shown) => {
                self.config.graphics.hud = shown;
                save(&self.data, &self.config, widgets);
            }
            Msg::GameMode(enabled) => {
                self.config.graphics.game_mode = enabled;
                save(&self.data, &self.config, widgets);
            }
            Msg::PageLoading => self.page_gone(widgets),
            Msg::ReloadPage => {
                self.page_gone(widgets);
                widgets.banner.set_revealed(false);
                widgets.web.reload();
            }
            Msg::Worlds(result) => self.show_worlds(widgets, result),
            Msg::WorldsOpened => match self.worlds_at {
                Some(at) => {
                    widgets
                        .worlds_updated
                        .set_label(&logic::updated_text(at.elapsed().as_secs()));
                    if at.elapsed() > Duration::from_secs(60) {
                        fetch_worlds(sender.input_sender().clone());
                    }
                }
                // The last fetch failed: try again now that someone is looking.
                None => fetch_worlds(sender.input_sender().clone()),
            },
            Msg::News(result) => self.show_news(widgets, &sender, result),
            Msg::BannerImage(index, bytes) => {
                if let (Some(picture), Ok(texture)) = (
                    self.pictures.get(index),
                    gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)),
                ) {
                    picture.set_paintable(Some(&texture));
                }
            }
            Msg::BannerTick => {
                let carousel = &widgets.carousel;
                let pages = carousel.n_pages();
                let paused = self.rotation_paused
                    || !gtk::Settings::default()
                        .is_some_and(|settings| settings.is_gtk_enable_animations())
                    || !root.is_visible()
                    || widgets
                        .hero
                        .state_flags()
                        .intersects(gtk::StateFlags::PRELIGHT | gtk::StateFlags::FOCUS_WITHIN);
                if pages > 1 && !paused {
                    let next = (carousel.position().round() as u32 + 1) % pages;
                    carousel.scroll_to(&carousel.nth_page(next), true);
                }
            }
            Msg::BannerStep(step) => {
                let carousel = &widgets.carousel;
                let pages = carousel.n_pages() as i32;
                if pages > 0 {
                    let page = (carousel.position().round() as i32 + step).rem_euclid(pages);
                    carousel.scroll_to(&carousel.nth_page(page as u32), true);
                }
            }
            Msg::BannerPaused(paused) => self.rotation_paused = paused,
            Msg::BannerActivated(index) => {
                if let Some(link) = self.banner_links.get(index) {
                    open_url(root, link);
                }
            }
            Msg::NewsActivated(index) => {
                if let Some(link) = usize::try_from(index)
                    .ok()
                    .and_then(|i| self.shown_links.get(i))
                {
                    open_url(root, link);
                }
            }
            Msg::MoreNews => {
                if let Some(links) = feeds::region_links(Region::Taiwan) {
                    open_url(root, links.news);
                }
            }
            Msg::Category(name) => self.fill_news(widgets, name.as_deref()),
            Msg::NewsFit(rows) => {
                self.news_limit = rows;
                self.fill_news(widgets, widgets.categories.active_name().as_deref());
            }
            Msg::OpenUrl(url) => open_url(root, &url),
            Msg::CheckUpdate => {
                if self.update.is_none() && !self.update_checking {
                    self.update_checking = true;
                    check_update(sender.input_sender().clone(), self.install);
                    self.show_update_checks(widgets);
                }
            }
            Msg::UpdateChecked(result) => {
                let now = glib::real_time() / 1_000_000;
                self.update_checking = false;
                self.update_attempt = Some(now);
                match result {
                    Err(kind) => self.update_failure = Some(kind),
                    Ok(found) => {
                        self.update_failure = None;
                        if let Ok(at) =
                            glib::DateTime::from_unix_utc(now).and_then(|t| t.format_iso8601())
                        {
                            self.config.last_update_check = at.into();
                            save(&self.data, &self.config, widgets);
                        }
                        if let (Some(available), None) = (found, &self.update) {
                            self.update = Some(*available);
                            self.show_update(widgets);
                        }
                    }
                }
                self.show_update_checks(widgets);
            }
            Msg::UpdateButton => {
                if self.update.is_some() {
                    if let Some(prefs) = &widgets.prefs {
                        prefs.dialog.close();
                    }
                    widgets.update.popover.popup();
                } else {
                    sender.input(Msg::CheckUpdate);
                }
            }
            Msg::UpdateLater => {
                widgets.update.popover.popdown();
                self.update_folded = true;
                self.show_update(widgets);
            }
            Msg::UpdateAction => {
                widgets.update.popover.popdown();
                if let Some(available) = &self.update {
                    let file = available.file.as_ref().and_then(|f| f.urls.first());
                    let target = self
                        .install
                        .target(&available.notes_url, file.map(String::as_str));
                    if logic::is_https(&target) || target.starts_with("appstream://") {
                        gtk::UriLauncher::new(&target).launch(
                            Some(root),
                            None::<&gio::Cancellable>,
                            |_| {},
                        );
                    }
                }
            }
            Msg::UpdateNotes => {
                if let Some(available) = &self.update {
                    open_url(root, &available.notes_url);
                }
            }
            Msg::OpenGameDir => {
                self.open_folder(widgets, root, PathBuf::from(&self.config.here().game_dir))
            }
            Msg::OpenGameSettings => {
                let folder = self.user_path();
                if folder.is_dir() {
                    self.open_folder(widgets, root, folder);
                } else {
                    // Nothing is created here; the game makes the folder on its first run.
                    let (title, body) = logic::missing_settings_folder(&home_relative(&folder));
                    let alert = adw::AlertDialog::new(Some(title), Some(&body));
                    alert.add_response("close", t("common.ok"));
                    alert.present(Some(root));
                }
            }
            Msg::OpenPrefix => {
                self.open_folder(widgets, root, ProtonLayout::new(&self.data).prefix)
            }
            Msg::OpenLogs => {
                let logs = self.data.join("logs");
                let _ = std::fs::create_dir_all(&logs);
                self.open_folder(widgets, root, logs);
            }
            Msg::OpenWinecfg => {
                if !self.can_change_settings() {
                    return;
                }
                if let Err(error) = ProtonLayout::new(&self.data).open_winecfg() {
                    widgets
                        .toasts
                        .add_toast(adw::Toast::new(&words::show(&Message::from(&error))));
                }
            }
            Msg::ConfirmRebuildPrefix => {
                if !self.can_change_settings() {
                    return;
                }
                let dialog = adw::AlertDialog::new(
                    Some(t("runtime.rebuild_confirm")),
                    Some(t("runtime.rebuild_confirm_about")),
                );
                dialog.add_response("cancel", t("common.cancel"));
                dialog.add_response("rebuild", t("runtime.rebuild_action"));
                dialog.set_response_appearance("rebuild", adw::ResponseAppearance::Destructive);
                dialog.set_default_response(Some("cancel"));
                dialog.set_close_response("cancel");
                let input = sender.input_sender().clone();
                dialog.connect_response(None, move |_, response| {
                    if response == "rebuild" {
                        input.emit(Msg::RebuildPrefix);
                    }
                });
                let parent: &gtk::Widget = widgets
                    .prefs
                    .as_ref()
                    .map_or(root.upcast_ref(), |p| p.dialog.upcast_ref());
                dialog.present(Some(parent));
            }
            Msg::RebuildPrefix => {
                if !self.can_change_settings() {
                    return;
                }
                widgets
                    .toasts
                    .add_toast(adw::Toast::new(t("runtime.rebuilding")));
                let data = self.data.clone();
                let input = sender.input_sender().clone();
                std::thread::spawn(move || {
                    let result = ProtonLayout::new(&data)
                        .rebuild_prefix()
                        .map_err(|error| Message::from(&error));
                    input.emit(Msg::PrefixRebuilt(result));
                });
            }
            Msg::PrefixRebuilt(result) => match result {
                Ok(()) => widgets
                    .toasts
                    .add_toast(adw::Toast::new(t("runtime.rebuilt"))),
                Err(error) => widgets
                    .toasts
                    .add_toast(adw::Toast::new(&words::show(&error))),
            },
            Msg::Preferences => {
                let prefix = ProtonLayout::new(&self.data).prefix;
                let prefs = ui::preferences(
                    sender.input_sender(),
                    &home_relative(&prefix),
                    logic::release_tag(proton::PROTON.url),
                    logic::release_tag(proton::UMU.url),
                    self.theme(),
                    &self.config.language,
                    self.config.graphics,
                );
                prefs.dialog.present(Some(root));
                widgets.prefs = Some(prefs);
                self.refresh_prefs(widgets);
                self.refresh_accounts(widgets, &sender);
            }
            Msg::PreferencesClosed => widgets.prefs = None,
            Msg::Shortcuts => ui::shortcuts().present(Some(root)),
            Msg::About => ui::about().present(Some(root)),
            Msg::PickFolder(folder) => {
                let (title, current) = match folder {
                    Folder::Game => (t("game.folder_pick"), self.config.here().game_dir.clone()),
                    Folder::Sync => (t("syncset.pick"), self.config.here().sync_dir.clone()),
                    Folder::UserDefault => (
                        t("userdir.pick"),
                        self.default_user_dir().to_string_lossy().into_owned(),
                    ),
                };
                let dialog = gtk::FileDialog::builder().title(title).modal(true).build();
                if !current.is_empty() && Path::new(&current).is_dir() {
                    dialog.set_initial_folder(Some(&gio::File::for_path(&current)));
                }
                let input = sender.input_sender().clone();
                dialog.select_folder(Some(root), None::<&gio::Cancellable>, move |result| {
                    if let Some(path) = result.ok().and_then(|file| file.path()) {
                        let path = path.to_string_lossy().into_owned();
                        input.emit(match folder {
                            Folder::Game => Msg::GameDir(path),
                            Folder::Sync => Msg::SyncDir(Some(path)),
                            Folder::UserDefault => Msg::UserDir(Some(path)),
                        });
                    }
                });
            }
            Msg::GameDir(path) => {
                if !self.can_change_settings() {
                    return;
                }
                let data = &self.data;
                if logic::change_or_restore(
                    &mut self.config,
                    |c| &mut c.here_mut().game_dir,
                    path,
                    |c| save(data, c, widgets),
                ) {
                    self.refresh_prefs(widgets);
                    self.restart_machine();
                    self.prepare(widgets, &sender);
                }
            }
            Msg::SyncDir(path) => {
                if !self.can_change_settings() {
                    return;
                }
                let data = &self.data;
                let path = path.unwrap_or_default();
                if logic::change_or_restore(
                    &mut self.config,
                    |c| &mut c.here_mut().sync_dir,
                    path,
                    |c| save(data, c, widgets),
                ) {
                    self.refresh_prefs(widgets);
                    self.sync_folder_changed(widgets, &sender);
                }
            }
            // Changing where settings live moves nothing; sync then pulls for the new folder.
            Msg::UserDir(path) => {
                if !self.can_change_settings() {
                    return;
                }
                let data = &self.data;
                if logic::change_or_restore(
                    &mut self.config,
                    |c| &mut c.here_mut().default_user_dir,
                    path.unwrap_or_default(),
                    |c| save(data, c, widgets),
                ) {
                    self.refresh_prefs(widgets);
                    self.sync_folder_changed(widgets, &sender);
                }
            }
            Msg::Profile(profile) => {
                // A link's profile rules this run; the picker is disabled then.
                let allowed = self.can_change_settings()
                    && self.machine.active_profile().is_none()
                    && profile != self.config.here().profile;
                let data = &self.data;
                if allowed
                    && logic::change_or_restore(
                        &mut self.config,
                        |c| &mut c.here_mut().profile,
                        profile,
                        |c| save(data, c, widgets),
                    )
                {
                    self.sync_folder_changed(widgets, &sender);
                }
                // Also puts the picker back when the change was refused.
                self.refresh_prefs(widgets);
            }
            Msg::PickAccount(id) => {
                // The page may hold a login in progress; switching then would change it.
                if self.can_change_settings()
                    && self.config.here().account != id
                    && self.config.account(&id).is_some()
                {
                    self.config.here_mut().account = id;
                    save(&self.data, &self.config, widgets);
                    self.refill(widgets, &sender, true);
                }
                self.show_account(widgets);
            }
            Msg::NewAccount => {
                let email = if self.config.selected().is_some() {
                    ""
                } else {
                    self.email.as_str()
                };
                let dialog = ui::add_account_dialog(sender.input_sender(), email);
                match &widgets.prefs {
                    Some(prefs) => dialog.present(Some(&prefs.dialog)),
                    None => dialog.present(Some(root)),
                }
            }
            Msg::ManageAccounts => {
                if widgets.prefs.is_none() {
                    sender.input(Msg::Preferences);
                }
                sender.input(Msg::ShowAccountsPage);
            }
            Msg::ShowAccountsPage => {
                if let Some(prefs) = &widgets.prefs {
                    prefs.dialog.set_visible_page(&prefs.accounts_page);
                }
            }
            Msg::AddAccount(form) => {
                let id = glib::uuid_string_random().to_string();
                self.config.add_account(id.clone(), &form.name, &form.email);
                save(&self.data, &self.config, widgets);
                self.show_account(widgets);
                self.refresh_accounts(widgets, &sender);
                if form.password.is_none() && form.totp_key.is_none() {
                    self.refill(widgets, &sender, true);
                }
                // SecretStored fills the page once each is saved.
                let input = sender.input_sender();
                if form.password.is_some() {
                    store_secret(
                        input.clone(),
                        id.clone(),
                        SecretKind::Password,
                        form.password,
                    );
                }
                if form.totp_key.is_some() {
                    store_secret(input.clone(), id, SecretKind::Totp, form.totp_key);
                }
            }
            Msg::EditAccount(id, part) => {
                if let (Some(account), Some(prefs)) = (self.config.account(&id), &widgets.prefs) {
                    let input = sender.input_sender();
                    match part {
                        AccountPart::Name => ui::name_dialog(input, account),
                        AccountPart::Password => ui::password_dialog(input, account),
                        AccountPart::Totp if account.saved_totp => ui::totp_dialog(input, account),
                        AccountPart::Totp => {
                            // A first key is taken only once the risk is accepted.
                            let next = ui::totp_dialog(input, account);
                            let parent = prefs.dialog.clone();
                            ui::totp_risk_dialog(move |accepted| {
                                if accepted {
                                    next.present(Some(&parent));
                                }
                            })
                        }
                    }
                    .present(Some(&prefs.dialog));
                }
            }
            Msg::RenameAccount { id, name, email } => {
                if self.config.edit_account(&id, &name, &email) {
                    save(&self.data, &self.config, widgets);
                    self.show_account(widgets);
                    self.refresh_accounts(widgets, &sender);
                    if self.config.here().account == id {
                        self.refill(widgets, &sender, true);
                    }
                }
            }
            Msg::StoreSecret(id, kind, value) => {
                if self.config.account(&id).is_some() {
                    store_secret(sender.input_sender().clone(), id, kind, value);
                }
            }
            Msg::AskRemoveAccount(id) => {
                if let (Some(account), Some(prefs)) = (self.config.account(&id), &widgets.prefs) {
                    ui::remove_account_dialog(sender.input_sender(), account)
                        .present(Some(&prefs.dialog));
                }
            }
            Msg::RemoveAccount(id) => {
                let Some(account) = self.config.account(&id).cloned() else {
                    return;
                };
                let selected = self.account_fill.removed(&id, &self.config.here().account);
                self.config.remove_account(&id);
                save(&self.data, &self.config, widgets);
                if selected {
                    self.totp_generation.set(self.totp_generation.get() + 1);
                    post(
                        &widgets.web,
                        json!({ "type": "prefill", "password": "", "otp": "", "otpExpiresAt": null }),
                    );
                }
                self.show_account(widgets);
                self.refresh_accounts(widgets, &sender);
                let input = sender.input_sender();
                if account.saved_password {
                    store_secret(input.clone(), id.clone(), SecretKind::Password, None);
                }
                if account.saved_totp {
                    store_secret(input.clone(), id, SecretKind::Totp, None);
                }
            }
            Msg::SecretRead(id, result) => match result {
                // Only the picked account's password, and only into a page waiting for a login.
                Ok(Some(password))
                    if self.config.here().account == id
                        && self.page_ready
                        && self.phase == Phase::Ready =>
                {
                    if let Some(account) = self.config.selected() {
                        post(
                            &widgets.web,
                            json!({ "type": "prefill", "email": account.email, "password": password }),
                        );
                    }
                }
                Ok(_) => {}
                Err(kind) => widgets
                    .toasts
                    .add_toast(adw::Toast::new(logic::keyring_error(kind))),
            },
            Msg::TotpRead(id, result) => match result {
                // Only the picked account's code, and only until a login is sent.
                Ok(Some(code)) if self.config.here().account == id && self.phase.wants_otp() => {
                    if self.page_ready {
                        post(
                            &widgets.web,
                            json!({ "type": "prefill", "otp": code.code, "otpExpiresAt": code.expires_at }),
                        );
                    }
                    let generation = self.totp_generation.get();
                    let input = sender.input_sender().clone();
                    let wait = code.expires_at.saturating_sub(unix_ms());
                    // A little past the end of the step, so the clock has surely moved on.
                    glib::timeout_add_local_once(Duration::from_millis(wait + 250), move || {
                        input.emit(Msg::TotpRefresh(generation))
                    });
                }
                Ok(_) => {}
                Err(kind) => widgets
                    .toasts
                    .add_toast(adw::Toast::new(logic::keyring_error(kind))),
            },
            Msg::TotpRefresh(generation) => {
                if generation == self.totp_generation.get() {
                    self.fill_totp(&sender);
                }
            }
            Msg::SecretStored(id, kind, result) => {
                match result {
                    Ok(saved) => {
                        if let Some(account) = self.config.account_mut(&id) {
                            match kind {
                                SecretKind::Password => account.saved_password = saved,
                                SecretKind::Totp => account.saved_totp = saved,
                                // Only macOS and Windows encrypt secrets themselves.
                                SecretKind::SealedPassword | SecretKind::SealedTotp => {}
                            }
                            save(&self.data, &self.config, widgets);
                        }
                    }
                    Err(kind) => widgets
                        .toasts
                        .add_toast(adw::Toast::new(logic::keyring_error(kind))),
                }
                self.refresh_accounts(widgets, &sender);
                if self.config.here().account == id {
                    self.refill(widgets, &sender, true);
                }
            }
            Msg::NewProfile => {
                if let Some(prefs) = &widgets.prefs {
                    ui::new_profile(sender.input_sender(), profile_names(&self.layout.profiles))
                        .present(Some(&prefs.dialog));
                }
            }
            Msg::CreateProfile(name) => {
                if !self.can_change_settings()
                    || name.is_empty()
                    || logic::check_new_profile(&name, &profile_names(&self.layout.profiles))
                        .is_err()
                {
                    return;
                }
                let folder = self.layout.profiles.join(&name).join("ffxivConfig");
                let created = logic::forget_sync(&self.layout, &name)
                    .and_then(|()| std::fs::create_dir_all(&folder));
                if let Err(error) = created {
                    widgets.toasts.add_toast(adw::Toast::new(&tf(
                        "profile.create_failed",
                        &[("error", &error.to_string())],
                    )));
                    return;
                }
                sender.input(Msg::Profile(name));
            }
            Msg::AskRenameProfile(name) => {
                if let Some(prefs) = &widgets.prefs {
                    let others = profile_names(&self.layout.profiles)
                        .into_iter()
                        .filter(|other| *other != name)
                        .collect();
                    let syncs = !self.config.here().sync_dir.is_empty();
                    ui::rename_profile(sender.input_sender(), &name, others, syncs)
                        .present(Some(&prefs.dialog));
                }
            }
            Msg::RenameProfile { from, to } => {
                let mut others = profile_names(&self.layout.profiles);
                others.retain(|other| *other != from);
                if !self.can_change_profiles()
                    || from == to
                    || to.is_empty()
                    || logic::check_new_profile(&to, &others).is_err()
                {
                    return;
                }
                if let Err(error) = logic::rename_profile(&self.layout, &from, &to) {
                    widgets.toasts.add_toast(adw::Toast::new(&tf(
                        "profile.rename_failed",
                        &[("error", &error.to_string())],
                    )));
                    return;
                }
                if self.config.here().profile == from {
                    sender.input(Msg::Profile(to));
                } else {
                    self.refresh_prefs(widgets);
                }
            }
            Msg::AskDeleteProfile(name) => {
                if let Some(prefs) = &widgets.prefs {
                    let syncs = !self.config.here().sync_dir.is_empty();
                    ui::delete_profile(sender.input_sender(), &name, syncs)
                        .present(Some(&prefs.dialog));
                }
            }
            Msg::DeleteProfile(name) => {
                if !self.can_change_profiles() {
                    return;
                }
                let folder = gio::File::for_path(self.layout.profiles.join(&name));
                let trashed = logic::forget_sync(&self.layout, &name)
                    .map_err(|error| error.to_string())
                    .and_then(|()| {
                        folder
                            .trash(None::<&gio::Cancellable>)
                            .map_err(|error| error.to_string())
                    });
                if let Err(error) = trashed {
                    widgets.toasts.add_toast(adw::Toast::new(&tf(
                        "profile.delete_failed",
                        &[("error", &error.to_string())],
                    )));
                    return;
                }
                if self.config.here().profile == name {
                    sender.input(Msg::Profile(String::new()));
                } else {
                    self.refresh_prefs(widgets);
                }
            }
        }
    }
}

impl App {
    /// The old page's login must not finish once a new load starts or its process dies.
    fn page_gone(&mut self, widgets: &Widgets) {
        self.submit += 1;
        let next = self.phase.after_page_gone();
        if next != self.phase {
            self.set_phase(widgets, next);
            self.set_status(widgets, None);
        }
        self.page_ready = false;
        self.page_lock.forget();
        self.refresh_button(widgets);
    }

    /// The single path for a sync-folder change before launch; see logic::after_sync_folder_change.
    fn sync_folder_changed(&mut self, widgets: &mut Widgets, sender: &ComponentSender<Self>) {
        self.sync_generation += 1;
        self.conflict_revision.clear();
        while let Some(child) = widgets.conflicts.first_child() {
            widgets.conflicts.remove(&child);
        }
        widgets.choices.clear();
        let step = logic::after_sync_folder_change(self.phase, self.retry);
        if matches!(self.retry, Retry::Pull | Retry::Resolve) {
            self.retry = Retry::Prepare;
        }
        if step == Some(Retry::Pull) {
            self.synchronize(widgets, sender, false, None);
        }
    }

    fn can_change_settings(&self) -> bool {
        !self.phase.busy() && !self.after_game
    }

    /// A link's profile holds for its run, and a running flow uses the folders.
    fn can_change_profiles(&self) -> bool {
        self.can_change_settings() && self.machine.active_profile().is_none()
    }

    /// Back to CheckingUpdate with the same profile, as a fresh start would.
    fn restart_machine(&mut self) {
        let args = self
            .machine
            .active_profile()
            .map(|profile| vec![format!("--profile={profile}")])
            .unwrap_or_default();
        self.machine.dispatch(Intent::Reset);
        self.machine.dispatch(Intent::Start { args });
    }

    fn prepare(&mut self, widgets: &mut Widgets, sender: &ComponentSender<Self>) {
        // A restart or profile switch abandons any login attempt.
        self.submit += 1;
        self.retry = Retry::Prepare;
        self.after_game = false;
        self.set_phase(widgets, Phase::Runtime);
        self.progress(
            widgets,
            Message::key("runtime.preparing")
                .with("proton", logic::release_tag(proton::PROTON.url))
                .with("umu", logic::release_tag(proton::UMU.url)),
            true,
        );
        let data = self.data.clone();
        let input = sender.input_sender().clone();
        std::thread::spawn(move || {
            let result = proton::install(&data, &mut |done, total| {
                input.emit(Msg::Progress(done, total))
            })
            .map_err(|error| Message::from(&error));
            input.emit(Msg::Prepared(result));
        });
    }

    fn patch_request(&self) -> PatchRequest {
        PatchRequest {
            region: Region::Taiwan,
            game_dir: self.config.here().game_dir.clone().into(),
            install_game: false,
        }
    }

    /// Installing the whole game waits for the user: it is about 100 GB.
    fn offer_install(&mut self, widgets: &Widgets, check: &CheckResult) {
        let resume = check.state == InstallState::Installing;
        self.set_phase(widgets, Phase::Offer { resume });
        self.progress(
            widgets,
            Message::key(if resume {
                "patch.install_offer_resume"
            } else {
                "patch.install_offer"
            })
            .with("folder", self.config.here().game_dir.as_str())
            .with("download", logic::size_text(check.total_bytes))
            .with("size", logic::size_text(check.installed_bytes)),
            false,
        );
        widgets.bar.set_visible(false);
    }

    /// Updates, or with `install_game` installs, the game on a worker thread.
    fn run_install(
        &mut self,
        widgets: &Widgets,
        sender: &ComponentSender<Self>,
        install_game: bool,
    ) {
        if install_game {
            self.machine
                .dispatch(Intent::UpdateChecked { needs_patch: true });
        }
        self.installing = install_game;
        self.set_phase(widgets, Phase::Patching);
        self.progress(widgets, self.patch_title(), true);
        let request = PatchRequest {
            install_game,
            ..self.patch_request()
        };
        let input = sender.input_sender().clone();
        std::thread::spawn(move || {
            let result = patch::install(&request, &mut |progress| {
                input.emit(Msg::Patching(progress))
            })
            .map_err(|error| Message::from(&error));
            input.emit(Msg::Patched(result));
        });
    }

    fn patch_title(&self) -> Message {
        Message::key(if self.installing {
            "patch.installing"
        } else {
            "patch.updating"
        })
    }

    fn patch_progress(&mut self, widgets: &Widgets, progress: PatchProgress) {
        match progress {
            PatchProgress::Checking => self.progress(widgets, Message::key("patch.checking"), true),
            PatchProgress::Downloading {
                index,
                count,
                downloaded,
                total,
                bytes_per_second,
                eta_seconds,
                ..
            } => {
                let title = Message::key("patch.file")
                    .with("progress", self.patch_title())
                    .with("n", (index + 1).to_string())
                    .with("total", count.to_string());
                self.progress(widgets, title, false);
                widgets
                    .bar
                    .set_fraction(downloaded as f64 / total.max(1) as f64);
                widgets
                    .progress_left
                    .set_label(&logic::amount_text(downloaded, total));
                let mut right = Vec::new();
                if bytes_per_second > 0 {
                    right.push(format!("{}/s", logic::size_text(bytes_per_second)));
                }
                if let Some(eta) = eta_seconds {
                    right.push(logic::remaining_text(eta));
                }
                widgets.progress_right.set_label(&right.join(" · "));
            }
            PatchProgress::Applying {
                index,
                count,
                name,
                downloaded,
                total,
            } => {
                let title = Message::key("patch.applying")
                    .with("n", (index + 1).to_string())
                    .with("total", count.to_string());
                self.progress(widgets, title, false);
                widgets
                    .bar
                    .set_fraction(downloaded as f64 / total.max(1) as f64);
                widgets.progress_left.set_label(&name);
                widgets.progress_right.set_label("");
            }
        }
    }

    /// Login stays closed until the game is current; Retry runs the whole preparation again.
    fn patch_failed(
        &mut self,
        widgets: &Widgets,
        root: &adw::ApplicationWindow,
        kind: ErrorKind,
        error: Message,
    ) {
        self.machine.dispatch(Intent::Fail {
            kind,
            message: words::show(&error),
        });
        self.retry = Retry::Prepare;
        let message = Message::key("patch.failed").with("error", error);
        self.fail(widgets, root, message);
    }

    /// The profile for this run: a link's, else the saved one; None is 預設.
    fn profile(&self) -> Option<&str> {
        logic::effective_profile(self.machine.active_profile(), &self.config.here().profile)
    }

    /// The game always gets a user folder; launching creates it if it is missing.
    fn user_path(&self) -> PathBuf {
        logic::user_folder(
            &self.layout,
            self.profile(),
            &self.config.here().default_user_dir,
        )
    }

    fn default_user_dir(&self) -> PathBuf {
        logic::user_folder(&self.layout, None, &self.config.here().default_user_dir)
    }

    fn sync_spec(&self) -> Option<SyncSpec> {
        if self.config.here().sync_dir.is_empty() {
            return None;
        }
        let profile = logic::sync_key(self.profile()).to_owned();
        Some(SyncSpec {
            user_path: self.user_path(),
            store: self.config.here().sync_dir.clone().into(),
            state_file: self.layout.sync_state.join(format!("{profile}.json")),
            profile,
            machine: glib::host_name().to_string(),
        })
    }

    fn synchronize(
        &mut self,
        widgets: &Widgets,
        sender: &ComponentSender<Self>,
        after_game: bool,
        resolution: Option<(String, BTreeMap<String, Side>)>,
    ) {
        self.retry = if resolution.is_some() {
            Retry::Resolve
        } else if after_game {
            Retry::Push
        } else {
            Retry::Pull
        };
        self.set_phase(widgets, Phase::Syncing);
        self.progress(widgets, Message::key("sync.running"), true);
        let input = sender.input_sender().clone();
        let spec = self.sync_spec();
        let generation = self.sync_generation;
        std::thread::spawn(move || {
            let result = match spec {
                None => Ok(SyncOutcome::UpToDate),
                Some(spec) => match resolution {
                    Some((revision, choices)) => sync::resolve(&spec, &revision, &choices),
                    None if after_game => sync::push(&spec),
                    None => sync::pull(&spec),
                },
            }
            .map_err(|error| Message::from(&error));
            input.emit(Msg::Synced(generation, result, after_game));
        });
    }

    fn resolve(&mut self, widgets: &Widgets, sender: &ComponentSender<Self>) {
        let mut choices = BTreeMap::new();
        for (path, local, remote) in &widgets.choices {
            let side = if local.is_active() {
                Side::Local
            } else if remote.is_active() {
                Side::Remote
            } else {
                return;
            };
            choices.insert(path.clone(), side);
        }
        let resolution = (self.conflict_revision.clone(), choices);
        self.synchronize(widgets, sender, self.after_game, Some(resolution));
    }

    /// Launch is reserved now, before the page answers, so a relaunch cannot slip in.
    fn request_submit(&mut self, widgets: &Widgets, sender: &ComponentSender<Self>) {
        if self.phase != Phase::Ready || !self.form_ready() {
            return;
        }
        self.submit += 1;
        self.set_phase(widgets, Phase::Submitting);
        self.set_status(widgets, None);
        post(
            &widgets.web,
            json!({ "type": "request_submit", "attempt": self.submit }),
        );
        self.arm_timeout(sender, Phase::Submitting, SUBMIT_TIMEOUT);
    }

    fn arm_timeout(&self, sender: &ComponentSender<Self>, phase: Phase, after: Duration) {
        let input = sender.input_sender().clone();
        let submit = self.submit;
        glib::timeout_add_local_once(after, move || input.emit(Msg::SubmitTimeout(submit, phase)));
    }

    /// Launch only needs a ready page; the page itself reports bad fields or a missing reCAPTCHA.
    fn form_ready(&self) -> bool {
        self.page_ready
    }

    fn page_message(
        &mut self,
        widgets: &mut Widgets,
        sender: &ComponentSender<Self>,
        root: &adw::ApplicationWindow,
        raw: &str,
    ) {
        if widgets.web.uri().as_deref() != Some(PAGE) {
            return;
        }
        let Some(message) = logic::parse_page_message(raw) else {
            return;
        };
        let next = self.phase.after_page(self.submit, &message);
        match message {
            PageMessage::Ready { recaptcha } => {
                if let Some(next) = next {
                    // Any reply to the old page's login is dropped by its generation.
                    self.submit += 1;
                    self.set_phase(widgets, next);
                    self.set_status(widgets, None);
                }
                self.page_ready = true;
                // A fresh page knows nothing: tell it everything, the lock included.
                let locked = self.phase.locks_fields();
                self.page_lock.forget();
                self.page_lock.want(locked);
                let email = self
                    .config
                    .selected()
                    .map_or(self.email.clone(), |a| a.email.clone());
                for message in logic::ready_messages(theme_message(self.theme()), locked, &email) {
                    post(&widgets.web, message);
                }
                self.fill_password(sender);
                widgets.banner.set_revealed(!recaptcha);
                self.refresh_button(widgets);
            }
            PageMessage::Validity { email, .. } => {
                self.email = email;
                self.show_account_label(widgets);
                if let Some(next) = next {
                    self.set_phase(widgets, next);
                }
                self.refresh_button(widgets);
            }
            PageMessage::Size(height) => {
                let height = height.ceil() as i32;
                widgets.web.set_height_request(height);
                widgets.web_height.set_maximum_size(height);
                widgets.web_height.set_tightening_threshold(height);
            }
            PageMessage::SubmitIntent => self.request_submit(widgets, sender),
            PageMessage::Verifying { .. } => {
                if let Some(next) = next {
                    self.set_phase(widgets, next);
                    self.set_status(widgets, logic::login_status(next));
                    self.arm_timeout(sender, Phase::Verifying, VERIFY_TIMEOUT);
                }
            }
            PageMessage::SubmitError { .. } => {
                if let Some(next) = next {
                    self.set_phase(widgets, next);
                    // The page shows its own error; the status line does not repeat it.
                    self.set_status(widgets, logic::login_status(next));
                }
            }
            PageMessage::OpenUrl(url) => open_url(root, &url),
            PageMessage::SubmitLogin { fields: value, .. } => {
                // Anything but the login Launch reserved is stale and dropped.
                let Some(next) = next else {
                    return;
                };
                self.set_phase(widgets, next);
                self.set_status(widgets, logic::login_status(Phase::LoggingIn));
                let game = Path::new(&self.config.here().game_dir).join("game/ffxiv_dx11.exe");
                if !game.is_file() {
                    let missing =
                        Message::key("login.exe_missing").with("path", game.display().to_string());
                    sender.input(Msg::Login(self.submit, Err(missing)));
                    return;
                }
                let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
                let credentials = LoginCredentials {
                    region: Region::Taiwan,
                    email: field("email"),
                    password: field("password"),
                    otp: field("otp"),
                    recaptcha_token: field("recaptchaToken"),
                    pre_encoded_hex: true,
                };
                let input = sender.input_sender().clone();
                let submit = self.submit;
                std::thread::spawn(move || {
                    input.emit(Msg::Login(
                        submit,
                        auth::login(&credentials).map_err(|error| Message::from(&error)),
                    ))
                });
            }
        }
    }

    fn set_phase(&mut self, widgets: &Widgets, phase: Phase) {
        self.phase = phase;
        widgets
            .account_button
            .set_sensitive(self.can_change_settings());
        if let Some(locked) = self.page_lock.want(phase.locks_fields()) {
            post(&widgets.web, json!({ "type": "lock", "value": locked }));
        }
        if matches!(
            phase,
            Phase::Ready | Phase::Submitting | Phase::Verifying | Phase::LoggingIn
        ) {
            widgets.stack.set_visible_child_name("form");
        }
        self.refresh_button(widgets);
        self.refresh_prefs(widgets);
        self.refresh_tray();
    }

    fn refresh_line(&self, widgets: &Widgets) {
        let version = logic::version_line(
            self.game_version.as_deref(),
            self.patch_target.as_deref(),
            self.phase == Phase::Patching,
        );
        let line = logic::card_line(self.phase, version, self.page_ready, self.after_game);
        widgets
            .version
            .set_label(line.as_deref().unwrap_or_default());
        widgets.version.set_visible(line.is_some());
    }

    /// The button and the line above it, which says why the button waits when it does.
    /// The tray menu follows the phase, the game session and the window.
    fn refresh_tray(&self) {
        if let Some(tray) = &self.tray {
            let (phase, after_game, visible) = (self.phase, self.after_game, self.window_visible);
            tray.update(move |tray| {
                tray.phase = phase;
                tray.after_game = after_game;
                tray.window_visible = visible;
            });
        }
    }

    fn show_update(&self, widgets: &Widgets) {
        let u = &widgets.update;
        let Some(available) = &self.update else {
            u.pill.set_visible(false);
            return;
        };
        let version = &available.version;
        u.pill.set_visible(true);
        u.label
            .set_label(&tf("update.pill", &[("version", version)]));
        u.label.set_visible(!self.update_folded);
        u.dot.set_visible(self.update_folded);
        u.pill.set_class_active("folded", self.update_folded);
        let name = tf("update.released", &[("version", version)]);
        u.pill.set_tooltip_text(Some(&name));
        u.pill
            .update_property(&[gtk::accessible::Property::Label(&name)]);
        u.title.set_label(&name);
        u.subtitle.set_label(&tf(
            "update.current",
            &[("version", env!("CARGO_PKG_VERSION"))],
        ));
        while let Some(child) = u.notes.first_child() {
            u.notes.remove(&child);
        }
        for line in logic::update_highlights(&available.notes, words::language()) {
            let row = gtk::Label::builder()
                .label(format!("• {line}"))
                .wrap(true)
                .xalign(0.0)
                .build();
            u.notes.append(&row);
        }
        u.notes_scroll.vadjustment().set_value(0.0);
        u.note.set_label(self.install.note());
        u.action.set_label(self.install.action());
    }

    /// Closing the window or 結束 quits; during a game session only after the user confirms.
    fn quit(&self, root: &adw::ApplicationWindow) {
        let Some(app) = root.application() else {
            return;
        };
        if !logic::quit_needs_confirm(self.phase, self.after_game) {
            app.quit();
            return;
        }
        if root
            .visible_dialog()
            .is_some_and(|dialog| dialog.is::<adw::AlertDialog>())
        {
            root.present();
            return;
        }
        let alert =
            ui::destructive_dialog(None, t("app.quit_running"), "quit", t("app.quit_short"));
        alert.set_default_response(Some("cancel"));
        alert.connect_response(Some("quit"), move |_, _| app.quit());
        root.present();
        alert.present(Some(root));
    }

    fn refresh_button(&self, widgets: &Widgets) {
        self.refresh_line(widgets);
        let choices = widgets
            .choices
            .iter()
            .all(|(_, local, remote)| local.is_active() || remote.is_active());
        let button = self.phase.button(self.form_ready(), choices);
        widgets.action.set_label(button.label);
        widgets
            .action
            .set_sensitive(button.enabled || self.phase == Phase::Ready);
        // Hiding needs a tray icon to come back from; without one the button says so.
        let stranded = self.phase == Phase::Running && !self.tray_available;
        widgets
            .action
            .set_tooltip_text(stranded.then(|| t("running.no_tray")));
        // The split button's menu stays usable; only the main half follows the phase.
        if let Some(main) = widgets.action.first_child() {
            main.set_sensitive(button.enabled && !stranded);
        }
        widgets
            .action
            .set_class_active("suggested-action", button.primary);
    }

    /// The account card and menu: the picked account, else the email typed into the page.
    fn show_account(&self, widgets: &Widgets) {
        widgets.set_accounts(self.config.accounts_here(), &self.config.here().account);
        self.show_account_label(widgets);
        widgets
            .account_button
            .set_sensitive(self.can_change_settings());
    }

    // Typing changes the fallback label, never the menu or its selected action.
    fn show_account_label(&self, widgets: &Widgets) {
        let name = self
            .config
            .selected()
            .map(Account::label)
            .or_else(|| (!self.email.is_empty()).then_some(self.email.as_str()));
        widgets
            .account
            .set_label(name.unwrap_or_else(|| t("login.no_account")));
        widgets.avatar.set_text(name);
    }

    fn refresh_accounts(&self, widgets: &Widgets, sender: &ComponentSender<Self>) {
        if let Some(prefs) = &widgets.prefs {
            let accounts: Vec<&Account> = self.config.accounts_here().collect();
            prefs.set_accounts(sender.input_sender(), &accounts);
        }
    }

    /// Reads the picked account's saved password and one-time password into the page.
    fn fill_password(&mut self, sender: &ComponentSender<Self>) {
        if let Some(account) = self.config.selected().filter(|a| a.saved_password)
            && self.account_fill.password_now(self.phase)
        {
            read_password(sender.input_sender().clone(), account.id.clone());
        }
        self.fill_totp(sender);
    }

    /// Reads the picked account's current code; TotpRead fills it and times the next one.
    fn fill_totp(&self, sender: &ComponentSender<Self>) {
        self.totp_generation.set(self.totp_generation.get() + 1);
        if let Some(account) = self.config.selected().filter(|a| a.saved_totp) {
            read_totp(sender.input_sender().clone(), account.id.clone());
        }
    }

    /// Sends the picked account's email again and its password, after either changed.
    fn refill(&mut self, widgets: &Widgets, sender: &ComponentSender<Self>, changed: bool) {
        if self.account_fill.due(self.phase, changed)
            && let Some(account) = self.config.selected()
        {
            post(
                &widgets.web,
                json!({ "type": "prefill", "email": account.email, "password": "", "otp": "", "otpExpiresAt": null }),
            );
            self.fill_password(sender);
        }
    }

    fn refresh_prefs(&self, widgets: &Widgets) {
        let Some(prefs) = &widgets.prefs else {
            return;
        };
        let allowed = self.can_change_settings();
        prefs
            .game
            .set_subtitle(if self.config.here().game_dir.is_empty() {
                t("common.none_chosen")
            } else {
                &self.config.here().game_dir
            });
        prefs
            .sync
            .set_subtitle(if self.config.here().sync_dir.is_empty() {
                t("syncset.off")
            } else {
                &self.config.here().sync_dir
            });
        prefs
            .sync_hint
            .set_label(&logic::sync_caption(self.profile()));
        let default = self.default_user_dir();
        prefs.user_dir.set_subtitle(&home_relative(&default));
        prefs
            .restore_user_dir
            .set_visible(default != self.layout.default_user_dir);
        prefs.restore_user_dir.set_sensitive(allowed);
        let link = self.machine.active_profile();
        let current = self.profile();
        prefs.set_profiles(&profile_names(&self.layout.profiles), current);
        prefs.profile_info.set_label(&logic::profile_info(
            link.map(|link| current.map_or(t("common.default"), |_| link)),
        ));
        prefs.profile_action.set_enabled(allowed && link.is_none());
        prefs
            .profile_button
            .set_sensitive(allowed && link.is_none());
        for button in &prefs.buttons {
            button.set_sensitive(allowed);
        }
        prefs
            .clear
            .set_sensitive(allowed && !self.config.here().sync_dir.is_empty());
        self.show_update_checks(widgets);
    }

    /// Preferences' update row; also drawn when they open, so 今天 and 昨天 stay true.
    fn show_update_checks(&self, widgets: &Widgets) {
        let Some(prefs) = &widgets.prefs else {
            return;
        };
        let last_checked = glib::DateTime::from_iso8601(&self.config.last_update_check, None)
            .ok()
            .map(|t| local_seconds(t.to_unix()));
        let checks = logic::UpdateChecks {
            checking: self.update_checking,
            found: self.update.as_ref().map(|u| u.version.as_str()),
            failure: self.update_failure,
            last_checked,
            last_attempt: self.update_attempt.map(local_seconds),
        };
        let status = logic::update_status(&checks, local_seconds(glib::real_time() / 1_000_000));
        prefs.update_row.set_title(&status.line);
        prefs
            .update_row
            .set_subtitle(status.detail.as_deref().unwrap_or_default());
        prefs.update_label.set_label(status.action);
        prefs.update_button.set_sensitive(status.enabled);
        prefs.update_spinner.set_visible(self.update_checking);
        prefs
            .update_button
            .set_class_active("suggested-action", status.opens_update);
    }

    /// Replaces the fields with a centred message; `spinner` shows work without a known size.
    fn progress(&mut self, widgets: &Widgets, title: Message, spinner: bool) {
        let text = words::show(&title);
        self.title = title;
        widgets.stack.set_visible_child_name("progress");
        widgets.progress_title.set_label(&text);
        widgets.spinner.set_visible(spinner);
        widgets.bar.set_visible(!spinner);
        widgets.progress_left.set_visible(!spinner);
        widgets.progress_right.set_visible(!spinner);
        if spinner {
            widgets.progress_left.set_label("");
            widgets.progress_right.set_label("");
        }
        self.set_status(widgets, None);
        self.announce(widgets, &text);
    }

    /// Launch progress is shown on the card line by set_phase; this only announces it.
    fn set_status(&mut self, widgets: &Widgets, text: Option<&str>) {
        if let Some(text) = text {
            self.announce(widgets, text);
        }
    }

    /// Screen readers hear each new state once, not every progress tick.
    fn announce(&mut self, widgets: &Widgets, text: &str) {
        if self.announced != text {
            self.announced = text.to_owned();
            widgets
                .stack
                .announce(text, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }

    fn show_login(&mut self, widgets: &Widgets, sender: &ComponentSender<Self>) {
        self.retry = Retry::Prepare;
        self.set_phase(widgets, Phase::Ready);
        self.refill(widgets, sender, false);
        self.set_status(widgets, None);
    }

    /// Puts what the window shows now into a newly picked language; `live` widgets did it themselves.
    fn reword(&mut self, widgets: &Widgets, sender: &ComponentSender<Self>) {
        widgets.progress_title.set_label(&words::show(&self.title));
        self.show_running_hint(widgets);
        self.refresh_button(widgets);
        self.refresh_prefs(widgets);
        self.refresh_tray();
        self.show_account(widgets);
        self.refresh_accounts(widgets, sender);
        self.show_update(widgets);
        if widgets.worlds.is_visible() {
            self.draw_worlds(widgets);
        }
        self.fill_news(widgets, widgets.categories.active_name().as_deref());
        if self.page_ready {
            let message = logic::locale_message(self.login_error.as_ref());
            post(&widgets.web, message);
        }
    }

    fn show_running_hint(&self, widgets: &Widgets) {
        widgets
            .running_hint
            .set_label(logic::running_hint(self.sync_spec().is_some()));
    }

    fn fail(&mut self, widgets: &Widgets, root: &adw::ApplicationWindow, message: Message) {
        let text = words::show(&message);
        self.set_phase(widgets, Phase::Failed);
        self.progress(widgets, message, false);
        widgets.bar.set_visible(false);
        widgets.progress_left.set_visible(false);
        widgets.progress_right.set_visible(false);
        attention(root, &text);
    }

    fn theme(&self) -> &'static Theme {
        theme::theme(Some(&self.config.theme))
    }

    /// Recolours the window, its drawings and the login page; also after a system change.
    fn apply_theme(&self, widgets: &Widgets) {
        let theme = self.theme();
        let style = adw::StyleManager::default();
        style.set_color_scheme(match theme.scheme {
            None => adw::ColorScheme::Default,
            Some(Scheme::Light) => adw::ColorScheme::ForceLight,
            Some(Scheme::Dark) => adw::ColorScheme::ForceDark,
        });
        let css = logic::theme_css(theme, style.is_dark(), style.is_high_contrast());
        widgets.theme_css.load_from_string(&css);
        widgets.festival.set(theme.art);
        if self.page_ready {
            post(&widgets.web, theme_message(theme));
        }
    }

    fn show_worlds(&mut self, widgets: &Widgets, result: Result<Vec<World>, String>) {
        let (worlds, fresh) = logic::worlds_after_fetch(self.worlds.take(), result);
        self.worlds = worlds;
        if fresh {
            self.worlds_at = Some(Instant::now());
        } else if self.worlds.is_none() {
            self.worlds_at = None;
        }
        self.draw_worlds(widgets);
    }

    fn draw_worlds(&self, widgets: &Widgets) {
        while let Some(child) = widgets.world_list.first_child() {
            widgets.world_list.remove(&child);
        }
        let tone = logic::WorldTone::overall(self.worlds.as_deref());
        match &self.worlds {
            Some(worlds) => {
                for world in worlds {
                    widgets.world_list.append(&ui::world_row(
                        &world.name,
                        world.status,
                        world.can_create,
                    ));
                }
                let age = self.worlds_at.map_or(0, |at| at.elapsed().as_secs());
                widgets.worlds_updated.set_label(&logic::updated_text(age));
            }
            None => {
                let message = gtk::Label::new(Some(t("worlds.unavailable")));
                message.set_wrap(true);
                message.add_css_class("dim-label");
                widgets.world_list.append(&message);
                widgets.worlds_updated.set_label("");
            }
        }
        widgets.worlds.set_tooltip_text(Some(tone.summary()));
        widgets
            .worlds
            .update_property(&[gtk::accessible::Property::Label(tone.summary())]);
        for other in [
            logic::WorldTone::Down,
            logic::WorldTone::Normal,
            logic::WorldTone::Unknown,
        ] {
            widgets
                .worlds
                .set_class_active(other.css_class(), other == tone);
        }
        widgets.worlds.set_visible(true);
    }

    fn show_news(
        &mut self,
        widgets: &Widgets,
        sender: &ComponentSender<Self>,
        result: Result<News, String>,
    ) {
        let Ok(news) = result else {
            // Only the 更多消息 link to the official site remains.
            widgets.hero.set_visible(false);
            return;
        };
        let count = news.banners.len();
        for (index, banner) in news.banners.iter().enumerate() {
            let (slide, picture) = ui::banner_slide(index, count, sender.input_sender());
            widgets.carousel.append(&slide);
            self.pictures.push(picture);
            self.banner_links.push(banner.link.clone());
            if logic::is_https(&banner.image) {
                let input = sender.input_sender().clone();
                let url = banner.image.clone();
                std::thread::spawn(move || {
                    if let Some(bytes) = fetch_bytes(&url) {
                        input.emit(Msg::BannerImage(index, bytes));
                    }
                });
            }
        }
        if count > 0 {
            widgets.slides.set_visible_child_name("banners");
        } else {
            widgets.hero.set_visible(false);
        }
        for control in &widgets.banner_controls {
            control.set_visible(count > 1);
        }
        if count > 1 && self.rotation.is_none() {
            let input = sender.input_sender().clone();
            self.rotation = Some(glib::timeout_add_seconds_local(
                BANNER_INTERVAL,
                move || {
                    input.emit(Msg::BannerTick);
                    glib::ControlFlow::Continue
                },
            ));
        }
        let has_items = !news.items.is_empty();
        self.news = Some(news);
        widgets.categories.set_visible(has_items);
        widgets.news_frame.set_visible(has_items);
        self.fill_news(widgets, widgets.categories.active_name().as_deref());
    }

    fn fill_news(&mut self, widgets: &Widgets, name: Option<&str>) {
        let Some(news) = &self.news else {
            return;
        };
        let category = match name {
            Some("event") => Some(NewsCategory::Event),
            Some("update") => Some(NewsCategory::Update),
            Some("maint") => Some(NewsCategory::Maint),
            _ => None,
        };
        widgets.news.remove_all();
        self.shown_links.clear();
        for item in logic::filter_news(&news.items, category)
            .into_iter()
            .take(self.news_limit)
        {
            let title = if item.pinned {
                tf("news.pinned", &[("title", &item.title)])
            } else {
                item.title.clone()
            };
            widgets
                .news
                .append(&ui::news_row(item.category, &title, &item.date));
            self.shown_links.push(item.link.clone());
        }
    }

    fn open_folder(&self, widgets: &Widgets, root: &adw::ApplicationWindow, folder: PathBuf) {
        if !folder.is_dir() {
            let path = home_relative(&folder);
            let missing = tf("login.folder_missing", &[("path", &path)]);
            widgets.toasts.add_toast(adw::Toast::new(&missing));
            return;
        }
        gtk::FileLauncher::new(Some(&gio::File::for_path(folder))).launch(
            Some(root),
            None::<&gio::Cancellable>,
            |_| {},
        );
    }
}

fn install_actions(input: &relm4::Sender<Msg>) {
    let app = relm4::main_application();
    let simple = |name: &str, msg: fn() -> Msg| {
        let action = gio::SimpleAction::new(name, None);
        let input = input.clone();
        action.connect_activate(move |_, _| input.emit(msg()));
        app.add_action(&action);
    };
    simple("preferences", || Msg::Preferences);
    simple("shortcuts", || Msg::Shortcuts);
    simple("about", || Msg::About);
    simple("open-game-dir", || Msg::OpenGameDir);
    simple("open-game-settings", || Msg::OpenGameSettings);
    simple("new-account", || Msg::NewAccount);
    simple("manage-accounts", || Msg::ManageAccounts);
    let account =
        gio::SimpleAction::new_stateful("account", Some(glib::VariantTy::STRING), &"".to_variant());
    let sender = input.clone();
    account.connect_activate(move |_, value| {
        if let Some(id) = value.and_then(|value| value.get::<String>()) {
            sender.emit(Msg::PickAccount(id));
        }
    });
    app.add_action(&account);
    app.set_accels_for_action("app.preferences", &["<Control>comma"]);
    app.set_accels_for_action("app.shortcuts", &["<Control>question"]);
    app.set_accels_for_action("window.close", &["<Control>w"]);
}

/// The keyring may block while it asks to be unlocked, so it is read off the main thread.
fn read_password(input: relm4::Sender<Msg>, id: String) {
    std::thread::spawn(move || {
        let result = secrets::get(&id, SecretKind::Password).map_err(|error| error.kind());
        input.emit(Msg::SecretRead(id, result));
    });
}

fn read_totp(input: relm4::Sender<Msg>, id: String) {
    std::thread::spawn(move || {
        let result = secrets::totp_code(&id).map_err(|error| error.kind());
        input.emit(Msg::TotpRead(id, result));
    });
}

/// Saves a secret, or deletes the saved one for None; answers whether one is now saved.
fn store_secret(input: relm4::Sender<Msg>, id: String, kind: SecretKind, value: Option<String>) {
    std::thread::spawn(move || {
        let result = match &value {
            Some(value) => secrets::set(&id, kind, value).map(|()| true),
            None => secrets::delete(&id, kind).map(|()| false),
        };
        input.emit(Msg::SecretStored(
            id,
            kind,
            result.map_err(|error| error.kind()),
        ));
    });
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn fetch_worlds(input: relm4::Sender<Msg>) {
    std::thread::spawn(move || {
        input.emit(Msg::Worlds(
            feeds::fetch_worlds(Region::Taiwan).map_err(|error| error.to_string()),
        ))
    });
}

/// Asks the core; a failure leaves the pill hidden, and Preferences says why.
fn check_update(input: relm4::Sender<Msg>, install: logic::Install) {
    std::thread::spawn(move || {
        let request = update::CheckRequest {
            current: env!("CARGO_PKG_VERSION").to_owned(),
            file: install.file_key().map(str::to_owned),
        };
        let result = match update::check(&request) {
            Ok(found) => Ok(found.map(Box::new)),
            Err(error) => Err(error.kind()),
        };
        input.emit(Msg::UpdateChecked(result));
    });
}

/// Unix time as local wall-clock seconds, which logic::update_time_label reads.
fn local_seconds(unix: i64) -> i64 {
    glib::DateTime::from_unix_utc(unix)
        .and_then(|t| t.to_local())
        .map_or(unix, |t| unix + t.utc_offset().as_seconds())
}

fn fetch_bytes(url: &str) -> Option<Vec<u8>> {
    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(15))
        .build()
        .ok()?
        .get(url)
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    response.bytes().ok().map(|bytes| bytes.to_vec())
}

/// The profiles the picker offers, read from disk each time so new folders show up.
fn profile_names(profiles: &Path) -> Vec<String> {
    let names = std::fs::read_dir(profiles)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok());
    logic::listed_profiles(names)
}

fn home_relative(path: &Path) -> String {
    match path.strip_prefix(glib::home_dir()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Only https links reach the browser, through the portal under Flatpak.
fn open_url(root: &adw::ApplicationWindow, url: &str) {
    if logic::is_https(url) {
        gtk::UriLauncher::new(url).launch(Some(root), None::<&gio::Cancellable>, |_| {});
    }
}

/// Failures and conflicts bring the window forward over any open dialog.
fn attention(root: &adw::ApplicationWindow, message: &str) {
    while let Some(dialog) = root.visible_dialog() {
        if !dialog.close() {
            dialog.force_close();
        }
    }
    root.present();
    if let Some(app) = root.application() {
        let notification = gio::Notification::new("Aetheryte");
        notification.set_body(Some(message));
        app.send_notification(Some("attention"), &notification);
    }
}

fn post(web: &webkit6::WebView, payload: Value) {
    web.evaluate_javascript(
        &format!("window.__aetheryteReceive?.({payload})"),
        None,
        None,
        None::<&gio::Cancellable>,
        |_| {},
    );
}

fn web_root() -> PathBuf {
    std::env::var_os("AETHERYTE_WEB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let binary = std::env::current_exe().unwrap_or_default();
            let beside = binary.parent().unwrap_or(Path::new(".")).join("web");
            if beside.is_dir() {
                beside
            } else {
                PathBuf::from("/app/share/aetheryte/web")
            }
        })
}

fn login_view(input: relm4::Sender<Msg>) -> webkit6::WebView {
    let context = webkit6::WebContext::new();
    let security = context.security_manager().expect("WebKit security manager");
    security.register_uri_scheme_as_secure("aetheryte-web");
    security.register_uri_scheme_as_cors_enabled("aetheryte-web");
    let root = web_root();
    context.register_uri_scheme("aetheryte-web", move |request| {
        let result = request
            .uri()
            .and_then(|uri| url::Url::parse(&uri).ok())
            .and_then(|url| {
                if url.host_str() != Some("aetheryte.ffxiv.com.tw") {
                    return None;
                }
                let relative = url.path().trim_start_matches('/');
                let relative = if relative.is_empty() {
                    "index.html"
                } else {
                    relative
                };
                let path = root.join(relative).canonicalize().ok()?;
                if !path.starts_with(root.canonicalize().ok()?) {
                    return None;
                }
                let bytes = std::fs::read(&path).ok()?;
                let mime = match path.extension().and_then(|ext| ext.to_str()) {
                    Some("html") => "text/html",
                    Some("js") => "text/javascript",
                    Some("css") => "text/css",
                    Some("svg") => "image/svg+xml",
                    Some("png") => "image/png",
                    Some("woff2") => "font/woff2",
                    _ => "application/octet-stream",
                };
                Some((bytes, mime))
            });
        if let Some((bytes, mime)) = result {
            let length = bytes.len() as i64;
            let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
            request.finish(&stream, length, Some(mime));
        } else {
            request.finish_error(&mut glib::Error::new(
                gio::IOErrorEnum::NotFound,
                t("login.page_missing"),
            ));
        }
    });
    let reload = input.clone();
    let loading = input.clone();
    let manager = webkit6::UserContentManager::new();
    manager.connect_script_message_received(Some("aetheryte"), move |_, value| {
        input.emit(Msg::Web(value.to_str().into()))
    });
    assert!(manager.register_script_message_handler("aetheryte", None));
    let view = webkit6::WebView::builder()
        .web_context(&context)
        .user_content_manager(&manager)
        .build();
    // A crashed web process leaves a blank card; its fresh page then sends ready.
    view.connect_web_process_terminated(move |_, _| reload.emit(Msg::ReloadPage));
    view.connect_load_changed(move |_, event| {
        if event == webkit6::LoadEvent::Started {
            loading.emit(Msg::PageLoading);
        }
    });
    // The card behind the fields is drawn by GTK.
    view.set_background_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.0));
    // A zero-height view never renders, so the page could not report its size.
    view.set_height_request(180);
    view.load_uri(PAGE);
    view
}

/// The theme message for the style in effect; high contrast keeps the system's colours.
fn theme_message(theme: &Theme) -> serde_json::Value {
    let style = adw::StyleManager::default();
    let dark = style.is_dark();
    let own = !style.is_high_contrast();
    let surfaces = theme.surfaces.filter(|_| own);
    if let Some(accent) = if dark { theme.dark } else { theme.light }.filter(|_| own) {
        return logic::theme_message(dark, accent.link, surfaces);
    }
    let accent = style.accent_color().to_standalone_rgba(dark);
    let hex = format!(
        "#{:02x}{:02x}{:02x}",
        (accent.red() * 255.0).round() as u8,
        (accent.green() * 255.0).round() as u8,
        (accent.blue() * 255.0).round() as u8
    );
    logic::theme_message(dark, &hex, surfaces)
}

/// The saved language, or the one the desktop session uses.
fn chosen_language(config: &Config) -> Language {
    let system = glib::language_names_with_category("LC_MESSAGES");
    let system = system.first().map_or("", |name| name.as_str());
    Language::choose(Some(&config.language), system)
}

/// Writes config.json; a failure is shown as a toast.
fn save(data: &Path, config: &Config, widgets: &Widgets) -> bool {
    let result: Result<(), Box<dyn std::error::Error>> = (|| {
        std::fs::create_dir_all(data)?;
        std::fs::write(data.join("config.json"), serde_json::to_vec(config)?)?;
        Ok(())
    })();
    if let Err(error) = &result {
        widgets.toasts.add_toast(adw::Toast::new(&tf(
            "settings.save_failed",
            &[("error", &error.to_string())],
        )));
    }
    result.is_ok()
}

pub fn run() {
    adw::init().expect("initialize GTK and libadwaita");
    // The application finds icons under its resource base path, /com/progamesigner/Aetheryte.
    let icons =
        glib::Bytes::from_static(include_bytes!(concat!(env!("OUT_DIR"), "/icons.gresource")));
    gio::resources_register(&gio::Resource::from_data(&icons).expect("bundled icons"));
    gtk::Window::set_default_icon_name(APP_ID);
    let application = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    application.connect_command_line(|_, command| {
        BROKER.send(Msg::Start(
            command
                .arguments()
                .iter()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
        ));
        glib::ExitCode::SUCCESS
    });
    RelmApp::from_app(application)
        .with_broker(&BROKER)
        .visible_on_activate(false)
        .run::<App>(());
}
