use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aetheryte_core::auth::{self, LoginCredentials, LoginSession};
use aetheryte_core::launch::{self, LaunchSpec};
use aetheryte_core::machine::StateMachine;
use aetheryte_core::patch::{self, CheckResult, InstallState, PatchProgress, PatchRequest};
use aetheryte_core::protocol::{ErrorKind, Intent};
use aetheryte_core::proton;
use aetheryte_core::region::Region;
use aetheryte_core::runtime::Runtime;
use aetheryte_core::sync::{self, Side, SyncOutcome, SyncSpec};
use relm4::MessageBroker;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gio, glib};
use relm4::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use webkit6::prelude::*;

const APP_ID: &str = "com.progamesigner.Aetheryte";
const PAGE: &str = "aetheryte-web://aetheryte.ffxiv.com.tw/index.html";
static BROKER: MessageBroker<Msg> = MessageBroker::new();

#[derive(Default, Deserialize, Serialize)]
struct Config {
    game_dir: String,
    sync_dir: String,
}

// Messages contain credentials and session IDs, so Relm4 tracing must never print their payloads.
enum Msg {
    Start(Vec<String>),
    Configure,
    Prepare,
    Prepared(Result<(), String>),
    Progress(u64, u64),
    Checked(Result<CheckResult, String>),
    Install,
    Patching(PatchProgress),
    Patched(Result<(), String>),
    Web(String),
    Login(Result<LoginSession, String>),
    Started(u32),
    Exited(Result<i32, String>),
    Synced(Result<SyncOutcome, String>, bool),
    Resolve,
    Retry,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Start(_) => "Start",
            Self::Configure => "Configure",
            Self::Prepare => "Prepare",
            Self::Prepared(_) => "Prepared",
            Self::Progress(_, _) => "Progress",
            Self::Checked(_) => "Checked",
            Self::Install => "Install",
            Self::Patching(_) => "Patching",
            Self::Patched(_) => "Patched",
            Self::Web(_) => "Web",
            Self::Login(_) => "Login",
            Self::Started(_) => "Started",
            Self::Exited(_) => "Exited",
            Self::Synced(_, _) => "Synced",
            Self::Resolve => "Resolve",
            Self::Retry => "Retry",
        })
    }
}

#[derive(Clone, Copy)]
enum Retry {
    Prepare,
    Pull,
    Push,
    Resolve,
}

struct App {
    machine: StateMachine,
    config: Config,
    data: PathBuf,
    busy: bool,
    ready: bool,
    after_game: bool,
    game_error: Option<String>,
    game_version: Option<String>,
    retry: Retry,
    hold: Option<gio::ApplicationHoldGuard>,
}

struct Widgets {
    settings: gtk::Box,
    game: gtk::Entry,
    store: gtk::Entry,
    status: gtk::Label,
    progress: gtk::ProgressBar,
    install: gtk::Button,
    retry: gtk::Button,
    web: webkit6::WebView,
    conflicts: gtk::Box,
    choices: Vec<(String, gtk::CheckButton, gtk::CheckButton)>,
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
            .default_width(500)
            .default_height(720)
            .build()
    }

    fn init(_: (), root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let data = glib::user_data_dir().join("aetheryte");
        let mut config: Config = std::fs::read(data.join("config.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if config.game_dir.is_empty() {
            // Suggested only; it is saved once the user applies the settings.
            config.game_dir = Region::Taiwan
                .default_install_dir()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        let model = Self {
            machine: StateMachine::new(),
            config,
            data,
            busy: false,
            ready: false,
            after_game: false,
            game_error: None,
            game_version: None,
            retry: Retry::Prepare,
            hold: None,
        };
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.append(&adw::HeaderBar::new());
        let settings = gtk::Box::new(gtk::Orientation::Vertical, 8);
        settings.set_margin_all(12);
        let game = gtk::Entry::builder()
            .placeholder_text("遊戲目錄（包含 game 資料夾）")
            .text(&model.config.game_dir)
            .build();
        let store = gtk::Entry::builder()
            .placeholder_text("同步資料夾（留空則不同步）")
            .text(&model.config.sync_dir)
            .build();
        settings.append(&gtk::Label::new(Some("遊戲目錄")));
        settings.append(&folder_row(&root, &game));
        settings.append(&gtk::Label::new(Some("角色設定同步資料夾")));
        settings.append(&folder_row(&root, &store));
        let hint = gtk::Label::new(Some(
            "指定 --profile main 或 aetheryte://launch?profile=main 才會同步。",
        ));
        hint.set_wrap(true);
        settings.append(&hint);
        let apply = gtk::Button::with_label("套用設定並準備登入");
        let input = sender.input_sender().clone();
        apply.connect_clicked(move |_| input.emit(Msg::Prepare));
        settings.append(&apply);
        for entry in [&game, &store] {
            let input = sender.input_sender().clone();
            entry.connect_changed(move |_| input.emit(Msg::Configure));
        }
        content.append(&settings);
        let status = gtk::Label::new(None);
        status.set_wrap(true);
        status.set_margin_all(12);
        content.append(&status);
        let progress = gtk::ProgressBar::new();
        progress.set_visible(false);
        content.append(&progress);
        let install = gtk::Button::with_label("安裝遊戲");
        install.add_css_class("suggested-action");
        install.set_visible(false);
        let input = sender.input_sender().clone();
        install.connect_clicked(move |_| input.emit(Msg::Install));
        content.append(&install);
        let retry = gtk::Button::with_label("重試");
        retry.set_visible(false);
        let input = sender.input_sender().clone();
        retry.connect_clicked(move |_| input.emit(Msg::Retry));
        content.append(&retry);
        let conflicts = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&conflicts)
            .build();
        content.append(&scroll);
        scroll.set_visible(false);
        let web = login_view(sender.input_sender().clone());
        web.set_vexpand(true);
        web.set_visible(false);
        content.append(&web);
        root.set_content(Some(&content));
        root.connect_close_request(|window| {
            if let Some(app) = window.application() {
                app.quit();
            }
            glib::Propagation::Proceed
        });
        ComponentParts {
            model,
            widgets: Widgets {
                settings,
                game,
                store,
                status,
                progress,
                install,
                retry,
                web,
                conflicts,
                choices: Vec::new(),
            },
        }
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
                if self.busy || self.after_game {
                    return;
                }
                root.present();
                if let Err(error) = launch::parse_launch_args(&args) {
                    self.fail(widgets, root, &error.to_string());
                    return;
                }
                self.machine.dispatch(Intent::Reset);
                self.machine.dispatch(Intent::Start { args });
                sender.input(Msg::Prepare);
            }
            Msg::Configure => {
                if self.busy || self.after_game {
                    return;
                }
                self.ready = false;
                widgets.web.set_visible(false);
                widgets.status.set_label("請套用設定後再登入");
            }
            Msg::Prepare => {
                if self.busy || self.after_game {
                    return;
                }
                let args = self
                    .machine
                    .active_profile()
                    .map(|profile| vec![format!("--profile={profile}")])
                    .unwrap_or_default();
                self.machine.dispatch(Intent::Reset);
                self.machine.dispatch(Intent::Start { args });
                self.config.game_dir = widgets.game.text().trim().into();
                self.config.sync_dir = widgets.store.text().trim().into();
                if let Err(error) = self.save_config() {
                    self.fail(widgets, root, &format!("無法儲存設定：{error}"));
                    return;
                }
                self.retry = Retry::Prepare;
                self.working(widgets, "正在準備 GE-Proton11-16 與 umu 1.4.4…");
                let data = self.data.clone();
                let input = sender.input_sender().clone();
                std::thread::spawn(move || {
                    let result = proton::install(&data, &mut |done, total| {
                        input.emit(Msg::Progress(done, total))
                    })
                    .map_err(|error| error.to_string());
                    input.emit(Msg::Prepared(result));
                });
            }
            Msg::Progress(done, total) => {
                widgets.progress.set_visible(true);
                widgets
                    .progress
                    .set_fraction(done as f64 / total.max(1) as f64);
                widgets.status.set_label(&format!(
                    "正在下載執行環境：{} / {} MiB",
                    done / 1_048_576,
                    total / 1_048_576
                ));
            }
            Msg::Prepared(result) => match result {
                Ok(()) => {
                    // Patching happens before login; the game cannot be running yet.
                    self.working(widgets, "正在確認遊戲版本…");
                    let request = self.patch_request();
                    let input = sender.input_sender().clone();
                    std::thread::spawn(move || {
                        input.emit(Msg::Checked(
                            patch::check(&request).map_err(|error| error.to_string()),
                        ))
                    });
                }
                Err(error) => self.fail(widgets, root, &error),
            },
            Msg::Checked(result) => match result {
                Ok(check) => {
                    self.game_version = check.installed.game.map(|v| v.to_string());
                    if check.state != InstallState::Installed {
                        self.offer_install(widgets, &check);
                        return;
                    }
                    self.machine.dispatch(Intent::UpdateChecked {
                        needs_patch: check.needs_patch,
                    });
                    if !check.needs_patch {
                        self.synchronize(widgets, &sender, false, None);
                        return;
                    }
                    self.working(widgets, "正在更新遊戲…");
                    self.run_install(&sender, false);
                }
                Err(error) => self.patch_failed(widgets, root, ErrorKind::Network, &error),
            },
            Msg::Install => {
                self.working(widgets, "正在安裝遊戲…");
                self.machine
                    .dispatch(Intent::UpdateChecked { needs_patch: true });
                self.run_install(&sender, true);
            }
            Msg::Patching(progress) => {
                let (label, fraction) = match progress {
                    PatchProgress::Checking => ("正在確認遊戲版本…".to_owned(), None),
                    PatchProgress::Downloading {
                        index,
                        count,
                        downloaded,
                        total,
                        bytes_per_second,
                        eta_seconds,
                        ..
                    } => {
                        let mut label = format!(
                            "正在下載更新 {}/{count}：{} / {}",
                            index + 1,
                            size_text(downloaded),
                            size_text(total)
                        );
                        if bytes_per_second > 0 {
                            label += &format!("，每秒 {}", size_text(bytes_per_second));
                        }
                        if let Some(eta) = eta_seconds {
                            label += &format!("，約還要 {}", duration_text(eta));
                        }
                        (label, Some(downloaded as f64 / total.max(1) as f64))
                    }
                    PatchProgress::Applying {
                        index,
                        count,
                        name,
                        downloaded,
                        total,
                    } => (
                        format!("正在套用更新 {}/{count}：{name}", index + 1),
                        Some(downloaded as f64 / total.max(1) as f64),
                    ),
                };
                widgets.status.set_label(&label);
                if let Some(fraction) = fraction {
                    widgets.progress.set_visible(true);
                    widgets.progress.set_fraction(fraction);
                }
            }
            Msg::Patched(result) => match result {
                Ok(()) => {
                    self.machine.dispatch(Intent::PatchFinished);
                    self.game_version =
                        patch::version::InstalledVersions::read(Path::new(&self.config.game_dir))
                            .ok()
                            .and_then(|installed| installed.game)
                            .map(|v| v.to_string());
                    widgets.progress.set_visible(false);
                    self.synchronize(widgets, &sender, false, None);
                }
                Err(error) => self.patch_failed(widgets, root, ErrorKind::Patch, &error),
            },
            Msg::Web(raw) => {
                if widgets.web.uri().as_deref() != Some(PAGE) {
                    return;
                }
                let Ok(value) = serde_json::from_str::<Value>(&raw) else {
                    return;
                };
                match value["type"].as_str() {
                    Some("ready") if value["recaptchaLoaded"] != true => {
                        widgets
                            .status
                            .set_label("無法載入 reCAPTCHA Enterprise，請檢查網路後重新開啟");
                    }
                    Some("submit_login") if self.ready && !self.busy => {
                        if !Path::new(&self.config.game_dir)
                            .join("game/ffxiv_dx11.exe")
                            .is_file()
                        {
                            reply(
                                &widgets.web,
                                false,
                                Some("找不到 game/ffxiv_dx11.exe，請確認遊戲目錄"),
                            );
                            return;
                        }
                        let field =
                            |name: &str| value[name].as_str().unwrap_or_default().to_owned();
                        let credentials = LoginCredentials {
                            region: Region::Taiwan,
                            email: field("email"),
                            password: field("password"),
                            otp: field("otp"),
                            recaptcha_token: field("recaptchaToken"),
                            pre_encoded_hex: true,
                        };
                        self.working(widgets, "正在登入…");
                        let input = sender.input_sender().clone();
                        std::thread::spawn(move || {
                            input.emit(Msg::Login(
                                auth::login(&credentials).map_err(|error| error.to_string()),
                            ))
                        });
                    }
                    _ => {}
                }
            }
            Msg::Login(result) => match result {
                Err(error) => {
                    self.show_login(widgets);
                    widgets.status.set_label(&error);
                    reply(&widgets.web, false, Some(&error));
                }
                Ok(session) => {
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
                        game_dir: self.config.game_dir.clone().into(),
                        user_path: self.user_path(),
                        session_id: session.session_id,
                        runtime: Runtime::Proton,
                        data_dir: Some(self.data.clone()),
                    };
                    self.working(widgets, "正在啟動遊戲…");
                    let input = sender.input_sender().clone();
                    std::thread::spawn(move || {
                        let result =
                            launch::run_game(&spec, &mut |pid| input.emit(Msg::Started(pid)))
                                .map_err(|error| error.to_string());
                        input.emit(Msg::Exited(result));
                    });
                }
            },
            Msg::Started(pid) => {
                self.machine.dispatch(Intent::GameStarted { pid });
                reply(&widgets.web, true, None);
                self.hold = root.application().map(|app| app.hold());
                root.set_visible(false);
            }
            Msg::Exited(result) => {
                self.after_game = true;
                match result {
                    Ok(exit_code) => {
                        self.machine.dispatch(Intent::GameExited { exit_code });
                        self.game_error =
                            (exit_code != 0).then(|| format!("遊戲結束，exit code：{exit_code}"));
                        self.synchronize(widgets, &sender, true, None);
                    }
                    Err(error) => {
                        self.after_game = false;
                        self.machine.dispatch(Intent::Reset);
                        self.machine.dispatch(Intent::Start {
                            args: self
                                .machine
                                .active_profile()
                                .map(|profile| vec![format!("--profile={profile}")])
                                .unwrap_or_default(),
                        });
                        self.retry = Retry::Prepare;
                        reply(&widgets.web, false, Some(&error));
                        self.fail(widgets, root, &error);
                    }
                }
            }
            Msg::Synced(result, after_game) => {
                self.after_game = after_game;
                match result {
                    Ok(SyncOutcome::Conflict { files }) => {
                        self.busy = false;
                        widgets.settings.set_sensitive(false);
                        widgets.progress.set_visible(false);
                        widgets.web.set_visible(false);
                        widgets.status.set_label("請逐一選擇要保留的角色設定版本");
                        while let Some(child) = widgets.conflicts.first_child() {
                            widgets.conflicts.remove(&child);
                        }
                        widgets.choices.clear();
                        for file in files {
                            let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
                            let title = gtk::Label::new(Some(&file.path));
                            title.set_wrap(true);
                            row.append(&title);
                            let local = gtk::CheckButton::with_label("這台電腦");
                            let remote = gtk::CheckButton::with_label("同步資料夾");
                            remote.set_group(Some(&local));
                            if (file.local != file.base) != (file.remote != file.base) {
                                if file.local != file.base {
                                    local.set_active(true);
                                } else {
                                    remote.set_active(true);
                                }
                            }
                            row.append(&local);
                            row.append(&remote);
                            widgets.conflicts.append(&row);
                            widgets.choices.push((file.path, local, remote));
                        }
                        let apply = gtk::Button::with_label("套用選擇");
                        let input = sender.input_sender().clone();
                        apply.connect_clicked(move |_| input.emit(Msg::Resolve));
                        widgets.conflicts.append(&apply);
                        widgets.conflicts.parent().unwrap().set_visible(true);
                        if after_game {
                            attention(root, "角色設定在其他電腦上也改過，請選擇要保留的版本");
                        }
                    }
                    Ok(_) if after_game => {
                        if let Some(error) = self.game_error.take() {
                            self.fail(widgets, root, &error);
                            widgets.retry.set_visible(false);
                            return;
                        }
                        self.machine.dispatch(Intent::SyncFinished);
                        if let Some(app) = root.application() {
                            app.quit();
                        }
                    }
                    Ok(_) => self.show_login(widgets),
                    Err(error) => self.fail(widgets, root, &format!("角色設定同步失敗：{error}")),
                }
            }
            Msg::Resolve => {
                if self.busy {
                    return;
                }
                let mut choices = BTreeMap::new();
                for (path, local, remote) in &widgets.choices {
                    let side = if local.is_active() {
                        Side::Local
                    } else if remote.is_active() {
                        Side::Remote
                    } else {
                        widgets.status.set_label("每個檔案都必須選擇一個版本");
                        return;
                    };
                    choices.insert(path.clone(), side);
                }
                self.synchronize(widgets, &sender, self.after_game, Some(choices));
            }
            Msg::Retry => match self.retry {
                Retry::Prepare => sender.input(Msg::Prepare),
                Retry::Pull => self.synchronize(widgets, &sender, false, None),
                Retry::Push => self.synchronize(widgets, &sender, true, None),
                Retry::Resolve => sender.input(Msg::Resolve),
            },
        }
    }
}

impl App {
    fn save_config(&self) -> Result<(), Box<dyn std::error::Error>> {
        for path in [&self.config.game_dir, &self.config.sync_dir] {
            if !path.is_empty() && !Path::new(path).is_absolute() {
                return Err("請使用完整的資料夾路徑".into());
            }
        }
        std::fs::create_dir_all(&self.data)?;
        std::fs::write(
            self.data.join("config.json"),
            serde_json::to_vec(&self.config)?,
        )?;
        Ok(())
    }

    fn patch_request(&self) -> PatchRequest {
        PatchRequest {
            region: Region::Taiwan,
            game_dir: self.config.game_dir.clone().into(),
            install_game: false,
        }
    }

    /// Installing the whole game waits for the user: it is about 100 GB.
    fn offer_install(&mut self, widgets: &Widgets, check: &CheckResult) {
        self.busy = false;
        widgets.settings.set_sensitive(true);
        widgets.progress.set_visible(false);
        let resume = check.state == InstallState::Installing;
        let action = if resume { "繼續安裝" } else { "安裝" };
        widgets.status.set_label(&format!(
            "{} 還沒有安裝遊戲。{action}需要下載 {}，安裝後約佔 {}。",
            self.config.game_dir,
            size_text(check.total_bytes),
            size_text(check.installed_bytes)
        ));
        widgets.install.set_label(if resume {
            "繼續安裝遊戲"
        } else {
            "安裝遊戲"
        });
        widgets.install.set_visible(true);
    }

    /// Updates, or with `install_game` installs, the game on a worker thread.
    fn run_install(&self, sender: &ComponentSender<Self>, install_game: bool) {
        let request = PatchRequest {
            install_game,
            ..self.patch_request()
        };
        let input = sender.input_sender().clone();
        std::thread::spawn(move || {
            let result = patch::install(&request, &mut |progress| {
                input.emit(Msg::Patching(progress))
            })
            .map_err(|error| error.to_string());
            input.emit(Msg::Patched(result));
        });
    }

    /// Login stays closed until the game is current; Retry runs the whole preparation again.
    fn patch_failed(
        &mut self,
        widgets: &Widgets,
        root: &adw::ApplicationWindow,
        kind: ErrorKind,
        error: &str,
    ) {
        self.machine.dispatch(Intent::Fail {
            kind,
            message: error.to_owned(),
        });
        self.retry = Retry::Prepare;
        self.fail(widgets, root, &format!("遊戲更新失敗：{error}"));
    }

    fn user_path(&self) -> Option<PathBuf> {
        self.machine.active_profile().map(|profile| {
            glib::home_dir()
                .join(".aetheryte/profiles")
                .join(profile)
                .join("ffxivConfig")
        })
    }

    fn sync_spec(&self) -> Option<SyncSpec> {
        if self.config.sync_dir.is_empty() {
            return None;
        }
        let profile = self.machine.active_profile()?.to_owned();
        Some(SyncSpec {
            user_path: self.user_path()?,
            store: self.config.sync_dir.clone().into(),
            state_file: self.data.join("sync").join(format!("{profile}.json")),
            profile,
            machine: glib::host_name().to_string(),
        })
    }

    fn synchronize(
        &mut self,
        widgets: &mut Widgets,
        sender: &ComponentSender<Self>,
        after_game: bool,
        choices: Option<BTreeMap<String, Side>>,
    ) {
        self.retry = if choices.is_some() {
            Retry::Resolve
        } else if after_game {
            Retry::Push
        } else {
            Retry::Pull
        };
        self.working(widgets, "正在同步角色設定…");
        let input = sender.input_sender().clone();
        let spec = self.sync_spec();
        std::thread::spawn(move || {
            let result = match spec {
                None => Ok(SyncOutcome::UpToDate),
                Some(spec) => match choices {
                    Some(choices) => sync::resolve(&spec, &choices),
                    None if after_game => sync::push(&spec),
                    None => sync::pull(&spec),
                },
            }
            .map_err(|error| error.to_string());
            input.emit(Msg::Synced(result, after_game));
        });
    }

    fn working(&mut self, widgets: &Widgets, message: &str) {
        self.busy = true;
        self.ready = false;
        widgets.settings.set_sensitive(false);
        widgets.install.set_visible(false);
        widgets.retry.set_visible(false);
        widgets.web.set_sensitive(false);
        widgets.status.set_label(message);
        widgets.conflicts.parent().unwrap().set_visible(false);
    }

    fn show_login(&mut self, widgets: &Widgets) {
        self.busy = false;
        self.ready = true;
        widgets.settings.set_sensitive(true);
        widgets.progress.set_visible(false);
        widgets.retry.set_visible(false);
        widgets.conflicts.parent().unwrap().set_visible(false);
        widgets.web.set_visible(true);
        widgets.web.set_sensitive(true);
        widgets.status.set_label(&match &self.game_version {
            Some(version) => format!("準備就緒，請登入（遊戲版本 {version}）"),
            None => "準備就緒，請登入".to_owned(),
        });
    }

    fn fail(&mut self, widgets: &Widgets, root: &adw::ApplicationWindow, message: &str) {
        self.busy = false;
        self.ready = false;
        widgets.settings.set_sensitive(!self.after_game);
        widgets.progress.set_visible(false);
        widgets.install.set_visible(false);
        widgets.web.set_visible(false);
        widgets.status.set_label(message);
        widgets.retry.set_visible(true);
        attention(root, message);
    }
}

/// Bytes as GB above one GiB, else MB, in the binary units file managers show.
fn size_text(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1_073_741_824.0 {
        format!("{:.1} GB", bytes / 1_073_741_824.0)
    } else {
        format!("{:.1} MB", bytes / 1_048_576.0)
    }
}

fn duration_text(seconds: u64) -> String {
    match seconds {
        0..60 => "不到 1 分鐘".to_owned(),
        60..3600 => format!("{} 分鐘", seconds.div_ceil(60)),
        _ => format!("{} 小時 {} 分", seconds / 3600, seconds % 3600 / 60),
    }
}

fn folder_row(root: &adw::ApplicationWindow, entry: &gtk::Entry) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    entry.set_hexpand(true);
    row.append(entry);
    let browse = gtk::Button::with_label("選擇…");
    let root = root.clone();
    let entry = entry.clone();
    browse.connect_clicked(move |_| {
        let chooser = gtk::FileChooserNative::new(
            Some("選擇資料夾"),
            Some(&root),
            gtk::FileChooserAction::SelectFolder,
            Some("選擇"),
            Some("取消"),
        );
        let entry = entry.clone();
        chooser.connect_response(move |chooser, response| {
            if response == gtk::ResponseType::Accept
                && let Some(path) = chooser.file().and_then(|file| file.path())
            {
                entry.set_text(&path.to_string_lossy());
            }
            chooser.destroy();
        });
        chooser.show();
    });
    row.append(&browse);
    row
}

fn attention(root: &adw::ApplicationWindow, message: &str) {
    root.present();
    if let Some(app) = root.application() {
        let notification = gio::Notification::new("Aetheryte");
        notification.set_body(Some(message));
        app.send_notification(Some("attention"), &notification);
    }
}

fn reply(web: &webkit6::WebView, ok: bool, message: Option<&str>) {
    let payload = json!({ "type": "login_result", "ok": ok, "message": message });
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
                "找不到登入頁面資源",
            ));
        }
    });
    let manager = webkit6::UserContentManager::new();
    manager.connect_script_message_received(Some("aetheryte"), move |_, value| {
        input.emit(Msg::Web(value.to_str().into()))
    });
    assert!(manager.register_script_message_handler("aetheryte", None));
    let view = webkit6::WebView::builder()
        .web_context(&context)
        .user_content_manager(&manager)
        .build();
    view.load_uri(PAGE);
    view
}

pub fn run() {
    adw::init().expect("initialize GTK and libadwaita");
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
