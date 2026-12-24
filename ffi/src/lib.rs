use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Mutex;

use aetheryte_core::auth::{self, LoginCredentials};
use aetheryte_core::feeds;
use aetheryte_core::launch::{self, LaunchSpec};
use aetheryte_core::layout;
use aetheryte_core::machine::StateMachine;
use aetheryte_core::patch::{self, PatchRequest};
use aetheryte_core::protocol::{ErrorKind, Event, Intent};
use aetheryte_core::region::Region;
use aetheryte_core::scatter::{self, Layout};
use aetheryte_core::secrets::{self, SecretError, SecretKind};
use aetheryte_core::sync::{self, Side, SyncOutcome, SyncSpec};
use aetheryte_core::text::{self, Language, Message, Platform};
use aetheryte_core::theme;
use aetheryte_core::totp;
use aetheryte_core::update::{self, CheckRequest, DownloadRequest};
use aetheryte_core::wine::{self, WineRequest};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Receives a borrowed JSON event; the string is only valid during the call.
pub type AetheryteEventFn = Option<extern "C" fn(event_json: *const c_char, context: *mut c_void)>;

pub struct AetheryteHandle {
    machine: Mutex<StateMachine>,
}

fn into_c_string(text: String) -> *mut c_char {
    // Strip interior NUL bytes so CString conversion never panics across FFI.
    let clean = text.replace('\0', "");
    CString::new(clean)
        .expect("interior NUL stripped")
        .into_raw()
}

fn read_c_str<'a>(ptr: *const c_char) -> Result<&'a str, &'static str> {
    if ptr.is_null() {
        return Err("null pointer");
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|_| "invalid UTF-8")
}

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_create() -> *mut AetheryteHandle {
    Box::into_raw(Box::new(AetheryteHandle {
        machine: Mutex::new(StateMachine::new()),
    }))
}

/// # Safety
///
/// `handle` must be null or a live handle from `aetheryte_create`; it is invalid afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_destroy(handle: *mut AetheryteHandle) {
    if !handle.is_null() {
        unsafe {
            drop(Box::from_raw(handle));
        }
    }
}

/// # Safety
///
/// `handle` must be null or a live handle from `aetheryte_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_state_json(handle: *mut AetheryteHandle) -> *mut c_char {
    if handle.is_null() {
        return into_c_string(json!({ "error": "null handle" }).to_string());
    }
    let handle = unsafe { &*handle };
    let Ok(machine) = handle.machine.lock() else {
        return into_c_string(json!({ "error": "state lock poisoned" }).to_string());
    };
    let payload = json!({
        "state": machine.state(),
        "profile": machine.active_profile(),
    });
    into_c_string(payload.to_string())
}

/// # Safety
///
/// `handle` must be null or a live handle from `aetheryte_create`.
/// `intent_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_dispatch_json(
    handle: *mut AetheryteHandle,
    intent_json: *const c_char,
) -> *mut c_char {
    if handle.is_null() {
        return into_c_string(
            serde_json::to_string(&vec![Event::ErrorOccurred {
                kind: ErrorKind::Internal,
                message: "null handle".into(),
            }])
            .unwrap_or_default(),
        );
    }

    let raw = match read_c_str(intent_json) {
        Ok(s) => s,
        Err(msg) => {
            return into_c_string(
                serde_json::to_string(&vec![Event::ErrorOccurred {
                    kind: ErrorKind::Validation,
                    message: msg.into(),
                }])
                .unwrap_or_default(),
            );
        }
    };

    let intent: Intent = match serde_json::from_str(raw) {
        Ok(intent) => intent,
        Err(err) => {
            return into_c_string(
                serde_json::to_string(&vec![Event::ErrorOccurred {
                    kind: ErrorKind::Validation,
                    message: format!("invalid intent JSON: {err}"),
                }])
                .unwrap_or_default(),
            );
        }
    };

    let handle = unsafe { &*handle };
    let Ok(mut machine) = handle.machine.lock() else {
        return into_c_string(
            serde_json::to_string(&vec![Event::ErrorOccurred {
                kind: ErrorKind::Internal,
                message: "state lock poisoned".into(),
            }])
            .unwrap_or_default(),
        );
    };

    let events = machine.dispatch(intent);
    into_c_string(serde_json::to_string(&events).unwrap_or_else(|_| "[]".into()))
}

/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_login_json(request_json: *const c_char) -> *mut c_char {
    let raw = match read_c_str(request_json) {
        Ok(s) => s,
        Err(msg) => {
            return into_c_string(
                json!({ "ok": false, "error": Message::internal(msg) }).to_string(),
            );
        }
    };

    let creds: LoginCredentials = match serde_json::from_str(raw) {
        Ok(c) => c,
        Err(err) => {
            return into_c_string(
                json!({ "ok": false, "error": Message::internal(format!("invalid login request: {err}")) })
                    .to_string(),
            );
        }
    };

    match auth::login(&creds) {
        Ok(session) => into_c_string(json!({ "ok": true, "session": session }).to_string()),
        Err(err) => into_c_string(json!({ "ok": false, "error": Message::from(&err) }).to_string()),
    }
}

/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_prepare_launch_json(request_json: *const c_char) -> *mut c_char {
    let raw = match read_c_str(request_json) {
        Ok(s) => s,
        Err(msg) => {
            return into_c_string(
                json!({ "ok": false, "error": Message::internal(msg) }).to_string(),
            );
        }
    };

    let spec: LaunchSpec = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return into_c_string(
                json!({ "ok": false, "error": Message::internal(format!("invalid launch request: {err}")) })
                    .to_string(),
            );
        }
    };

    match launch::prepare_game_launch(&spec) {
        Ok(resolved) => into_c_string(json!({ "ok": true, "launch": resolved }).to_string()),
        Err(err) => into_c_string(json!({ "ok": false, "error": Message::from(&err) }).to_string()),
    }
}

/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_launch_game_json(request_json: *const c_char) -> *mut c_char {
    let raw = match read_c_str(request_json) {
        Ok(s) => s,
        Err(msg) => {
            return into_c_string(
                json!({ "ok": false, "error": Message::internal(msg) }).to_string(),
            );
        }
    };

    let spec: LaunchSpec = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return into_c_string(
                json!({ "ok": false, "error": Message::internal(format!("invalid launch request: {err}")) })
                    .to_string(),
            );
        }
    };

    match launch::spawn_game(&spec) {
        Ok(pid) => into_c_string(json!({ "ok": true, "pid": pid }).to_string()),
        Err(err) => into_c_string(json!({ "ok": false, "error": Message::from(&err) }).to_string()),
    }
}

fn parse_request<T: DeserializeOwned>(ptr: *const c_char) -> Result<T, Message> {
    let raw = read_c_str(ptr).map_err(Message::internal)?;
    serde_json::from_str(raw).map_err(|err| Message::internal(format!("invalid request: {err}")))
}

fn emit(callback: AetheryteEventFn, context: *mut c_void, event: Value) {
    if let Some(callback) = callback {
        let text = CString::new(event.to_string().replace('\0', "")).expect("NUL stripped");
        callback(text.as_ptr(), context);
    }
}

/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_wine_status_json(request_json: *const c_char) -> *mut c_char {
    let payload = match parse_request::<WineRequest>(request_json) {
        Ok(req) => json!({ "ok": true, "status": wine::status(&req) }),
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// Blocks until the runtime is installed; call it off the UI thread.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_wine_install_json(
    request_json: *const c_char,
    on_progress: AetheryteEventFn,
    context: *mut c_void,
) -> *mut c_char {
    let payload = match parse_request::<WineRequest>(request_json) {
        Ok(req) => match wine::install(&req, &mut |p| {
            emit(
                on_progress,
                context,
                serde_json::to_value(p).unwrap_or_default(),
            )
        }) {
            Ok(()) => json!({ "ok": true }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// Blocks until the game and its Wine prefix exit; emits `game_started` with the pid first.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_run_game_json(
    request_json: *const c_char,
    on_event: AetheryteEventFn,
    context: *mut c_void,
) -> *mut c_char {
    let payload = match parse_request::<LaunchSpec>(request_json) {
        Ok(spec) => match launch::run_game(&spec, &mut |pid| {
            emit(
                on_event,
                context,
                json!({ "type": "game_started", "pid": pid }),
            )
        }) {
            Ok(code) => json!({ "ok": true, "exit_code": code }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// Asks the patch server what the installation needs; blocks on the network.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_patch_check_json(request_json: *const c_char) -> *mut c_char {
    let payload = match parse_request::<PatchRequest>(request_json) {
        Ok(req) => match patch::check(&req) {
            Ok(result) => json!({ "ok": true, "result": result }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

#[derive(Deserialize)]
struct RegionRequest {
    #[serde(default)]
    region: Region,
}

/// The folder to suggest for a new installation: `{"ok":true,"result":"<path>"|null}`.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_default_game_dir_json(
    request_json: *const c_char,
) -> *mut c_char {
    let payload = match parse_request::<RegionRequest>(request_json) {
        Ok(req) => json!({ "ok": true, "result": req.region.default_install_dir() }),
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

#[derive(Deserialize)]
struct LayoutRequest {
    #[serde(default)]
    region: Region,
    home: std::path::PathBuf,
    data: std::path::PathBuf,
}

/// The region's profile, default settings and sync record folders, moving Taiwan's pre-0.4.0
/// folders first: `{"ok":true,"result":{"profiles","default_user_dir","sync_state"}}`.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_region_layout_json(request_json: *const c_char) -> *mut c_char {
    let payload = match parse_request::<LayoutRequest>(request_json) {
        Ok(req) => {
            json!({ "ok": true, "result": layout::region_layout(req.region, &req.home, &req.data) })
        }
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum SecretRequest {
    Get {
        account: String,
        kind: SecretKind,
    },
    Set {
        account: String,
        kind: SecretKind,
        value: String,
    },
    Delete {
        account: String,
        kind: SecretKind,
    },
    /// The account's current one-time password.
    Code {
        account: String,
    },
    /// The current one-time password for a key not stored yet, to compare with the phone's.
    Preview {
        value: String,
    },
}

/// Reads, stores or deletes an account secret in the system's credential store; may block while
/// the system asks to unlock it. `get` answers `{"ok":true,"result":"<secret>"|null}`; `code`
/// and `preview` answer `{"code","expiresAt"}` (`code`: null without a key). Failures carry a
/// `kind` of "unavailable", "failed" or, for a key that is not a usable TOTP key, "invalid".
/// The kinds `sealed_password` and `sealed_totp` hold what the app encrypted itself.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_secret_json(request_json: *const c_char) -> *mut c_char {
    let reply = match parse_request::<SecretRequest>(request_json) {
        Ok(SecretRequest::Get { account, kind }) => secrets::get(&account, kind).map(|v| json!(v)),
        Ok(SecretRequest::Set {
            account,
            kind,
            value,
        }) => secrets::set(&account, kind, &value).map(|()| json!(null)),
        Ok(SecretRequest::Delete { account, kind }) => {
            secrets::delete(&account, kind).map(|()| json!(null))
        }
        Ok(SecretRequest::Code { account }) => secrets::totp_code(&account).map(|c| json!(c)),
        Ok(SecretRequest::Preview { value }) => totp::code_now(&value)
            .map(|c| json!(c))
            .map_err(SecretError::from),
        Err(err) => {
            return into_c_string(
                json!({ "ok": false, "error": err, "kind": "failed" }).to_string(),
            );
        }
    };
    let payload = match reply {
        Ok(result) => json!({ "ok": true, "result": result }),
        Err(err) => json!({ "ok": false, "error": Message::from(&err), "kind": err.kind() }),
    };
    into_c_string(payload.to_string())
}

fn feed_reply<T: serde::Serialize>(
    request_json: *const c_char,
    fetch: impl FnOnce(Region) -> Result<T, feeds::FeedError>,
) -> *mut c_char {
    let payload = match parse_request::<RegionRequest>(request_json) {
        Ok(req) => match fetch(req.region) {
            Ok(result) => json!({ "ok": true, "result": result }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// World status list; blocks on the network.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_worlds_json(request_json: *const c_char) -> *mut c_char {
    feed_reply(request_json, feeds::fetch_worlds)
}

/// Launcher banners and news; blocks on the network.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_news_json(request_json: *const c_char) -> *mut c_char {
    feed_reply(request_json, feeds::fetch_news)
}

/// Official site links: `{"ok":true,"result":{...}|null}`; no network access.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_region_links_json(request_json: *const c_char) -> *mut c_char {
    feed_reply(request_json, |region| Ok(feeds::region_links(region)))
}

#[derive(Deserialize)]
struct TextsRequest {
    saved: Option<String>,
    #[serde(default)]
    system: String,
    platform: Platform,
}

/// The interface's words in the saved language, or the one that suits the system's:
/// `{"ok":true,"result":{"language","texts":{key: text},"languages":[{"tag","name"}]}}`.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_texts_json(request_json: *const c_char) -> *mut c_char {
    let payload = match parse_request::<TextsRequest>(request_json) {
        Ok(req) => {
            let language = Language::choose(req.saved.as_deref(), &req.system);
            json!({ "ok": true, "result": {
                "language": language,
                "texts": text::texts(language, req.platform),
                "languages": Language::ALL.map(|l| json!({ "tag": l.tag(), "name": l.name() })),
            } })
        }
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// Every theme in the order to list them, the default first; no network access.
#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_themes_json() -> *mut c_char {
    into_c_string(json!({ "ok": true, "result": theme::THEMES }).to_string())
}

/// Where a festival's motifs go in a main window of this layout; no network access.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_theme_spots_json(request_json: *const c_char) -> *mut c_char {
    let reply = match parse_request::<Layout>(request_json) {
        Ok(layout) => json!({ "ok": true, "result": scatter::spots(&layout) }),
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(reply.to_string())
}

/// Downloads and applies every pending patch; blocks until done, emitting progress events.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_patch_install_json(
    request_json: *const c_char,
    on_progress: AetheryteEventFn,
    context: *mut c_void,
) -> *mut c_char {
    let payload = match parse_request::<PatchRequest>(request_json) {
        Ok(req) => match patch::install(&req, &mut |p| {
            emit(
                on_progress,
                context,
                serde_json::to_value(p).unwrap_or_default(),
            )
        }) {
            Ok(()) => json!({ "ok": true }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// Whether a newer launcher exists: `{"ok":true,"result":null|{...}}`; blocks on the network.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_update_check_json(request_json: *const c_char) -> *mut c_char {
    let payload = match parse_request::<CheckRequest>(request_json) {
        Ok(req) => match update::check(&req) {
            Ok(result) => json!({ "ok": true, "result": result }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err), "kind": err.kind() }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// Downloads and verifies an update file; blocks until done, emitting progress events.
///
/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_update_download_json(
    request_json: *const c_char,
    on_progress: AetheryteEventFn,
    context: *mut c_void,
) -> *mut c_char {
    let payload = match parse_request::<DownloadRequest>(request_json) {
        Ok(req) => match update::download(&req, &mut |p| {
            emit(
                on_progress,
                context,
                serde_json::to_value(p).unwrap_or_default(),
            )
        }) {
            Ok(()) => json!({ "ok": true }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

#[derive(Deserialize)]
struct ResolveRequest {
    #[serde(flatten)]
    spec: SyncSpec,
    choices: BTreeMap<String, Side>,
}

fn sync_reply<T: DeserializeOwned>(
    request_json: *const c_char,
    run: impl FnOnce(T) -> sync::Result<SyncOutcome>,
) -> *mut c_char {
    let payload = match parse_request::<T>(request_json) {
        Ok(req) => match run(req) {
            Ok(result) => json!({ "ok": true, "result": result }),
            Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
        },
        Err(err) => json!({ "ok": false, "error": err }),
    };
    into_c_string(payload.to_string())
}

/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_sync_pull_json(request_json: *const c_char) -> *mut c_char {
    sync_reply(request_json, |spec: SyncSpec| sync::pull(&spec))
}

/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_sync_push_json(request_json: *const c_char) -> *mut c_char {
    sync_reply(request_json, |spec: SyncSpec| sync::push(&spec))
}

/// # Safety
///
/// `request_json` must be null or a NUL-terminated string that stays valid during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_sync_resolve_json(request_json: *const c_char) -> *mut c_char {
    sync_reply(request_json, |req: ResolveRequest| {
        sync::resolve(&req.spec, &req.choices)
    })
}

/// The full version every app shows, prerelease included; static, so never freed.
#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// # Safety
///
/// `ptr` must be null or a string this library returned that has not been freed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheryte_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            drop(CString::from_raw(ptr));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_the_full_crate_version() {
        let version = unsafe { CStr::from_ptr(aetheryte_version()) };
        assert_eq!(version.to_str().unwrap(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn themes_reach_the_apps_with_the_default_first() {
        let text = unsafe { CStr::from_ptr(aetheryte_themes_json()) };
        let reply: Value = serde_json::from_str(text.to_str().unwrap()).unwrap();
        let themes = reply["result"].as_array().unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(themes[0]["id"], "system");
        assert_eq!(themes[0]["scheme"], Value::Null);
        let classic = themes.iter().find(|t| t["id"] == "classic-ff").unwrap();
        assert_eq!(classic["group"], "game");
        assert_eq!(classic["scheme"], "dark");
        assert_eq!(classic["surfaces"]["window"], "#22009C");
        assert_eq!(classic["dark"]["on_accent"], "#FFFFFF");
    }

    #[test]
    fn texts_come_in_the_saved_language_or_the_systems() {
        let ask = |request: Value| {
            let request = CString::new(request.to_string()).unwrap();
            take(unsafe { aetheryte_texts_json(request.as_ptr()) })["result"].clone()
        };
        let system = ask(json!({ "saved": null, "system": "zh-Hant-TW", "platform": "mac" }));
        assert_eq!(system["language"], "zh-TW");
        assert_eq!(system["texts"]["app.settings"], "設定");
        assert_eq!(
            system["languages"][1],
            json!({ "tag": "en", "name": "English" })
        );
        let saved = ask(json!({ "saved": "en", "system": "zh-Hant-TW", "platform": "win" }));
        assert_eq!(saved["texts"]["app.settings"], "Settings");
    }

    #[test]
    fn theme_spots_follow_the_layout() {
        let request = CString::new(
            json!({
                "width": 1200, "height": 860, "title_height": 48, "title_taken": [[0, 90], [920, 1200]],
                "banner": { "x": 24, "y": 48, "w": 1152, "h": 384 },
                "news": { "x": 24, "y": 448, "w": 776, "h": 388 },
                "login": { "x": 816, "y": 448, "w": 360, "h": 388 },
            })
            .to_string(),
        )
        .unwrap();
        let text = unsafe { CStr::from_ptr(aetheryte_theme_spots_json(request.as_ptr())) };
        let reply: Value = serde_json::from_str(text.to_str().unwrap()).unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["result"].as_array().unwrap().len(), 29);
        assert_eq!(
            reply["result"][0],
            json!({
                "x": 1132.0, "y": 492.0, "size": 156.0, "turn": 14.0, "line": 2.6,
                "opacity": 0.4, "card_opacity": 0.4,
            })
        );
    }

    #[test]
    fn dispatches_intent_over_c_abi_and_frees_memory() {
        let handle = aetheryte_create();
        assert!(!handle.is_null());

        let intent = CString::new(r#"{"type":"start","args":["--profile","main"]}"#).unwrap();
        let out_ptr = unsafe { aetheryte_dispatch_json(handle, intent.as_ptr()) };
        let out_str = unsafe { CStr::from_ptr(out_ptr) }
            .to_str()
            .unwrap()
            .to_string();
        unsafe { aetheryte_free_string(out_ptr) };

        assert!(out_str.contains("checking_update"));
        assert!(out_str.contains("main"));

        let state_ptr = unsafe { aetheryte_state_json(handle) };
        let state_str = unsafe { CStr::from_ptr(state_ptr) }
            .to_str()
            .unwrap()
            .to_string();
        unsafe { aetheryte_free_string(state_ptr) };
        assert!(state_str.contains("checking_update"));

        unsafe { aetheryte_destroy(handle) };
    }

    fn take(ptr: *mut c_char) -> Value {
        let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
        unsafe { aetheryte_free_string(ptr) };
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn previews_a_one_time_password_and_names_a_bad_key() {
        let req =
            CString::new(r#"{"op":"preview","value":"GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"}"#).unwrap();
        let out = take(unsafe { aetheryte_secret_json(req.as_ptr()) });
        assert_eq!(out["ok"], true);
        assert_eq!(out["result"]["code"].as_str().unwrap().len(), 6);
        assert!(
            out["result"]["expiresAt"]
                .as_u64()
                .unwrap()
                .is_multiple_of(30_000)
        );

        let bad = CString::new(r#"{"op":"preview","value":"123456"}"#).unwrap();
        let out = take(unsafe { aetheryte_secret_json(bad.as_ptr()) });
        assert_eq!(out["ok"], false);
        assert_eq!(out["kind"], "invalid");
    }

    #[test]
    fn reports_wine_status_and_rejects_bad_requests() {
        let req = CString::new(r#"{"data_dir":"/nonexistent","arch":"x86_64_rosetta"}"#).unwrap();
        let out = take(unsafe { aetheryte_wine_status_json(req.as_ptr()) });
        assert_eq!(out["ok"], true);
        assert_eq!(out["status"]["runtime_ready"], false);
        assert_eq!(
            out["status"]["archive"],
            "ffxiv-wine-11.23-x86_64-v2026.12.12.tar.xz"
        );

        let bad = CString::new("{}").unwrap();
        let out =
            take(unsafe { aetheryte_wine_install_json(bad.as_ptr(), None, std::ptr::null_mut()) });
        assert_eq!(out["ok"], false);
    }

    #[test]
    fn run_game_reports_missing_wine_runtime() {
        let dir = std::env::temp_dir().join(format!("aetheryte-ffi-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("game/game")).unwrap();
        std::fs::write(dir.join("game/game/ffxiv_dx11.exe"), "").unwrap();
        let req = json!({
            "game_dir": dir.join("game"),
            "session_id": "SID",
            "runtime": { "kind": "wine_mac", "arch": "x86_64_rosetta" },
            "data_dir": dir.join("data"),
            "use_wine": true,
        });
        let req = CString::new(req.to_string()).unwrap();
        let out =
            take(unsafe { aetheryte_run_game_json(req.as_ptr(), None, std::ptr::null_mut()) });
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(out["ok"], false);
        assert_eq!(out["error"]["key"], "error.wine_missing");
    }

    #[test]
    fn patch_calls_report_errors_without_touching_the_network() {
        let dir = std::env::temp_dir().join(format!("aetheryte-ffi-patch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let req = CString::new(json!({ "game_dir": dir }).to_string()).unwrap();
        let checked = take(unsafe { aetheryte_patch_check_json(req.as_ptr()) });
        let global =
            CString::new(json!({ "region": "global", "game_dir": dir }).to_string()).unwrap();
        let installed = take(unsafe {
            aetheryte_patch_install_json(global.as_ptr(), None, std::ptr::null_mut())
        });
        let bad = take(unsafe { aetheryte_patch_check_json(std::ptr::null()) });
        let taiwan = CString::new(r#"{"region":"taiwan"}"#).unwrap();
        let default_dir = take(unsafe { aetheryte_default_game_dir_json(taiwan.as_ptr()) });
        let other = CString::new(r#"{"region":"global"}"#).unwrap();
        let no_default = take(unsafe { aetheryte_default_game_dir_json(other.as_ptr()) });
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(checked["ok"], false);
        assert_eq!(checked["error"]["key"], "error.not_game_folder");
        assert_eq!(installed["ok"], false);
        let detail = &installed["error"]["args"]["detail"];
        assert!(detail.as_str().unwrap().contains("Global"));
        assert_eq!(bad["ok"], false);
        let default_dir = default_dir["result"].as_str().unwrap();
        assert!(default_dir.ends_with("FINAL FANTASY XIV TC"));
        assert_eq!(no_default["result"], serde_json::Value::Null);
    }

    #[test]
    fn feed_calls_reject_other_regions_without_the_network() {
        let call = |f: unsafe extern "C" fn(*const c_char) -> *mut c_char, req: &str| {
            let req = CString::new(req).unwrap();
            take(unsafe { f(req.as_ptr()) })
        };
        let global = r#"{"region":"global"}"#;
        let worlds = call(aetheryte_worlds_json, global);
        let news = call(aetheryte_news_json, global);
        let none = call(aetheryte_region_links_json, global);
        let links = call(aetheryte_region_links_json, "{}");
        let bad = take(unsafe { aetheryte_worlds_json(std::ptr::null()) });

        assert_eq!(worlds["ok"], false);
        assert_eq!(worlds["error"]["args"]["detail"], "unsupported region");
        assert_eq!(news["error"], worlds["error"]);
        assert_eq!(none["ok"], true);
        assert_eq!(none["result"], Value::Null);
        assert!(
            links["result"]["upgrade"]
                .as_str()
                .unwrap()
                .ends_with("suid=launcher")
        );
        assert!(
            links["result"]["news"]
                .as_str()
                .unwrap()
                .ends_with("/web/news/")
        );
        assert_eq!(bad["ok"], false);
    }

    #[test]
    fn syncs_between_two_profiles_over_c_abi() {
        let root = std::env::temp_dir().join(format!("aetheryte-ffi-sync-{}", std::process::id()));
        let spec = |name: &str| {
            json!({
                "user_path": root.join(name).join("ffxivConfig"),
                "store": root.join("store"),
                "profile": "main",
                "state_file": root.join(name).join("state.json"),
                "machine": name,
            })
        };
        let call = |f: unsafe extern "C" fn(*const c_char) -> *mut c_char, req: Value| {
            let req = CString::new(req.to_string()).unwrap();
            take(unsafe { f(req.as_ptr()) })
        };
        std::fs::create_dir_all(root.join("a/ffxivConfig")).unwrap();
        std::fs::write(root.join("a/ffxivConfig/MACROSYS.DAT"), "a").unwrap();
        std::fs::create_dir_all(root.join("b/ffxivConfig")).unwrap();
        std::fs::write(root.join("b/ffxivConfig/MACROSYS.DAT"), "b").unwrap();

        let pushed = call(aetheryte_sync_push_json, spec("a"));
        let conflict = call(aetheryte_sync_pull_json, spec("b"));
        let mut resolve = spec("b");
        resolve["choices"] = json!({ "MACROSYS.DAT": "remote" });
        let resolved = call(aetheryte_sync_resolve_json, resolve);
        let after = std::fs::read_to_string(root.join("b/ffxivConfig/MACROSYS.DAT")).unwrap();
        let bad = call(aetheryte_sync_push_json, json!({}));
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(pushed["result"]["outcome"], "pushed");
        assert_eq!(conflict["result"]["outcome"], "conflict");
        assert_eq!(conflict["result"]["files"][0]["path"], "MACROSYS.DAT");
        assert_eq!(resolved["result"]["outcome"], "pushed");
        assert_eq!(after, "a");
        assert_eq!(bad["ok"], false);
    }
}
