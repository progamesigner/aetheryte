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
use aetheryte_core::sync::{self, Side, SyncSpec};
use aetheryte_core::text::{self, Language, Message, Platform};
use aetheryte_core::theme;
use aetheryte_core::totp;
use aetheryte_core::update::{self, CheckRequest, DownloadRequest};
use aetheryte_core::wine::{self, WineRequest};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Receives a borrowed JSON event; the string is only valid during the call.
pub type AetheryteEventFn = Option<extern "C" fn(event_json: *const c_char, context: *mut c_void)>;

pub struct AetheryteHandle {
    machine: Mutex<StateMachine>,
}

fn c_string(text: String) -> CString {
    CString::new(text).unwrap_or_else(|err| {
        let mut bytes = err.into_vec();
        bytes.retain(|&b| b != 0);
        CString::new(bytes).expect("interior NUL stripped")
    })
}

fn into_c_string(text: String) -> *mut c_char {
    c_string(text).into_raw()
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
    let error = |kind, message: String| {
        let event = Event::ErrorOccurred { kind, message };
        into_c_string(serde_json::to_string(&[event]).unwrap_or_default())
    };
    let Some(handle) = (unsafe { handle.as_ref() }) else {
        return error(ErrorKind::Internal, "null handle".into());
    };
    let raw = match read_c_str(intent_json) {
        Ok(raw) => raw,
        Err(msg) => return error(ErrorKind::Validation, msg.into()),
    };
    let intent = match serde_json::from_str::<Intent>(raw) {
        Ok(intent) => intent,
        Err(err) => return error(ErrorKind::Validation, format!("invalid intent JSON: {err}")),
    };
    let Ok(mut machine) = handle.machine.lock() else {
        return error(ErrorKind::Internal, "state lock poisoned".into());
    };
    let events = machine.dispatch(intent);
    into_c_string(serde_json::to_string(&events).unwrap_or_else(|_| "[]".into()))
}

fn parse_request<T: DeserializeOwned>(ptr: *const c_char, name: &str) -> Result<T, Message> {
    let raw = read_c_str(ptr).map_err(Message::internal)?;
    serde_json::from_str(raw).map_err(|err| Message::internal(format!("invalid {name}: {err}")))
}

fn success(result: impl Serialize) -> Value {
    json!({ "ok": true, "result": result })
}

fn reply<T, E>(result: Result<T, E>, ok: impl FnOnce(T) -> Value) -> Value
where
    for<'a> Message: From<&'a E>,
{
    match result {
        Ok(value) => ok(value),
        Err(err) => json!({ "ok": false, "error": Message::from(&err) }),
    }
}

fn done(_: ()) -> Value {
    json!({ "ok": true })
}

fn progress<T: Serialize>(callback: AetheryteEventFn, context: *mut c_void) -> impl FnMut(T) {
    move |event| {
        if let Some(callback) = callback {
            let text = c_string(serde_json::to_value(event).unwrap_or_default().to_string());
            callback(text.as_ptr(), context);
        }
    }
}

// Keep the exported signatures and ownership rules together, with each reply beside its operation.
macro_rules! requests {
    ($(
        $(#[$doc:meta])* $name:ident $(, $kind:literal)?,
        |$req:ident: $ty:ty $(, $callback:ident, $context:ident)?| $body:expr;
    )+) => { $(
        $(#[$doc])*
        /// # Safety
        ///
        /// `request_json` must be null or a NUL-terminated string valid during the call.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(
            request_json: *const c_char,
            $($callback: AetheryteEventFn, $context: *mut c_void,)?
        ) -> *mut c_char {
            let name = concat!($($kind, " ",)? "request");
            let payload = match parse_request::<$ty>(request_json, name) {
                Ok($req) => $body,
                Err(err) => json!({ "ok": false, "error": err }),
            };
            into_c_string(payload.to_string())
        }
    )+ };
}

requests! {
    aetheryte_login_json, "login", |req: LoginCredentials| {
        reply(auth::login(&req), |session| json!({ "ok": true, "session": session }))
    };

    aetheryte_prepare_launch_json, "launch", |spec: LaunchSpec| {
        reply(launch::prepare_game_launch(&spec), |launch| json!({ "ok": true, "launch": launch }))
    };

    aetheryte_launch_game_json, "launch", |spec: LaunchSpec| {
        reply(launch::spawn_game(&spec), |pid| json!({ "ok": true, "pid": pid }))
    };

    aetheryte_wine_status_json, |req: WineRequest| {
        json!({ "ok": true, "status": wine::status(&req) })
    };

    /// Blocks until the runtime is installed. Call it off the UI thread.
    aetheryte_wine_install_json, |req: WineRequest, on_progress, context| {
        reply(wine::install(&req, &mut progress(on_progress, context)), done)
    };

    /// Spawns `winecfg` for the installed prefix.
    aetheryte_wine_open_winecfg_json, |req: WineRequest| {
        reply(wine::open_winecfg(&req), done)
    };

    /// Removes and re-initializes the Wine prefix. Blocks; call off the UI thread.
    aetheryte_wine_rebuild_prefix_json, |req: WineRequest| {
        reply(wine::rebuild_prefix(&req), done)
    };

    /// Blocks until the game and its Wine prefix exit. Emits `game_started` with the pid first.
    aetheryte_run_game_json, |spec: LaunchSpec, on_event, context| {
        let mut emit = progress(on_event, context);
        let result = launch::run_game(&spec, &mut |pid| {
            emit(json!({ "type": "game_started", "pid": pid }))
        });
        reply(result, |code| json!({ "ok": true, "exit_code": code }))
    };

    /// Asks the patch server what the installation needs. Blocks on the network.
    aetheryte_patch_check_json, |req: PatchRequest| reply(patch::check(&req), success);
}

#[derive(Deserialize)]
struct RegionRequest {
    #[serde(default)]
    region: Region,
}

requests! {
    /// The folder to suggest for a new installation, or null.
    aetheryte_default_game_dir_json, |req: RegionRequest| success(req.region.default_install_dir());
}

#[derive(Deserialize)]
struct LayoutRequest {
    #[serde(default)]
    region: Region,
    home: std::path::PathBuf,
    data: std::path::PathBuf,
}

requests! {
    /// Moves Taiwan's pre-0.4.0 folders before returning profile, settings and sync paths.
    aetheryte_region_layout_json, |req: LayoutRequest| {
        success(layout::region_layout(req.region, &req.home, &req.data))
    };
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
    let reply = match parse_request::<SecretRequest>(request_json, "request") {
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

requests! {
    /// World status list. Blocks on the network.
    aetheryte_worlds_json, |req: RegionRequest| reply(feeds::fetch_worlds(req.region), success);

    /// Launcher banners and news. Blocks on the network.
    aetheryte_news_json, |req: RegionRequest| reply(feeds::fetch_news(req.region), success);

    /// Official site links, or null. No network access.
    aetheryte_region_links_json, |req: RegionRequest| success(feeds::region_links(req.region));
}

#[derive(Deserialize)]
struct TextsRequest {
    saved: Option<String>,
    #[serde(default)]
    system: String,
    platform: Platform,
}

requests! {
    /// The interface in the saved language or the one that suits the system.
    aetheryte_texts_json, |req: TextsRequest| {
        let language = Language::choose(req.saved.as_deref(), &req.system);
        json!({ "ok": true, "result": {
            "language": language,
            "texts": text::texts(language, req.platform),
            "languages": Language::ALL.map(|l| json!({ "tag": l.tag(), "name": l.name() })),
        } })
    };
}

/// Every theme in the order to list them, the default first; no network access.
#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_themes_json() -> *mut c_char {
    into_c_string(json!({ "ok": true, "result": theme::THEMES }).to_string())
}

requests! {
    /// Where a festival's motifs go in a main window of this layout. No network access.
    aetheryte_theme_spots_json, |layout: Layout| success(scatter::spots(&layout));

    /// Downloads and applies every pending patch, blocking and emitting progress until done.
    aetheryte_patch_install_json, |req: PatchRequest, on_progress, context| {
        reply(patch::install(&req, &mut progress(on_progress, context)), done)
    };

    /// Whether a newer launcher exists. Blocks on the network.
    aetheryte_update_check_json, |req: CheckRequest| match update::check(&req) {
        Ok(result) => success(result),
        Err(err) => json!({ "ok": false, "error": Message::from(&err), "kind": err.kind() }),
    };

    /// Downloads and verifies an update file, blocking and emitting progress until done.
    aetheryte_update_download_json, |req: DownloadRequest, on_progress, context| {
        reply(update::download(&req, &mut progress(on_progress, context)), done)
    };
}

#[derive(Deserialize)]
struct ResolveRequest {
    #[serde(flatten)]
    spec: SyncSpec,
    revision: String,
    choices: BTreeMap<String, Side>,
}

requests! {
    aetheryte_sync_pull_json, |spec: SyncSpec| reply(sync::pull(&spec), success);

    aetheryte_sync_push_json, |spec: SyncSpec| reply(sync::push(&spec), success);

    aetheryte_sync_resolve_json, |req: ResolveRequest| {
        reply(sync::resolve(&req.spec, &req.revision, &req.choices), success)
    };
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
        let reply = take(aetheryte_themes_json());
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
        let reply = take(unsafe { aetheryte_theme_spots_json(request.as_ptr()) });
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
    fn malformed_requests_preserve_each_endpoints_error_format() {
        type Request = unsafe extern "C" fn(*const c_char) -> *mut c_char;
        let calls: &[(Request, &str)] = &[
            (aetheryte_login_json, "login request"),
            (aetheryte_prepare_launch_json, "launch request"),
            (aetheryte_launch_game_json, "launch request"),
            (aetheryte_wine_status_json, "request"),
            (aetheryte_patch_check_json, "request"),
            (aetheryte_default_game_dir_json, "request"),
            (aetheryte_region_layout_json, "request"),
            (aetheryte_worlds_json, "request"),
            (aetheryte_news_json, "request"),
            (aetheryte_region_links_json, "request"),
            (aetheryte_texts_json, "request"),
            (aetheryte_theme_spots_json, "request"),
            (aetheryte_update_check_json, "request"),
            (aetheryte_sync_pull_json, "request"),
            (aetheryte_sync_push_json, "request"),
            (aetheryte_sync_resolve_json, "request"),
        ];
        for (ptr, detail, malformed) in [
            (std::ptr::null(), "null pointer", false),
            (c"\xff".as_ptr(), "invalid UTF-8", false),
            (
                c"".as_ptr(),
                "EOF while parsing a value at line 1 column 0",
                true,
            ),
        ] {
            let expected = |name: &str| {
                let detail = if malformed {
                    format!("invalid {name}: {detail}")
                } else {
                    detail.to_owned()
                };
                json!({"ok":false,"error":{"key":"error.internal","args":{"detail":detail}}})
            };
            for &(call, name) in calls {
                assert_eq!(take(unsafe { call(ptr) }), expected(name));
            }
            let mut secret = expected("request");
            secret["kind"] = json!("failed");
            assert_eq!(take(unsafe { aetheryte_secret_json(ptr) }), secret);
            for call in [
                aetheryte_wine_install_json,
                aetheryte_run_game_json,
                aetheryte_patch_install_json,
                aetheryte_update_download_json,
            ] {
                let out = unsafe { call(ptr, None, std::ptr::null_mut()) };
                assert_eq!(take(out), expected("request"));
            }
        }
    }

    #[test]
    fn replies_outlive_the_handle_and_can_be_released_in_any_order() {
        let handle = aetheryte_create();
        unsafe {
            let state = aetheryte_state_json(handle);
            let other = aetheryte_state_json(handle);
            assert_ne!(state, other);
            let invalid = aetheryte_dispatch_json(handle, std::ptr::null());
            aetheryte_destroy(handle);
            aetheryte_destroy(std::ptr::null_mut());
            aetheryte_free_string(std::ptr::null_mut());
            assert_eq!(take(other), json!({"state":"idle","profile":null}));
            assert_eq!(
                take(invalid),
                json!([{
                    "type":"error_occurred","kind":"validation","message":"null pointer"
                }])
            );
            assert_eq!(take(state), json!({"state":"idle","profile":null}));
            let null = std::ptr::null_mut();
            assert_eq!(
                take(aetheryte_state_json(null)),
                json!({"error":"null handle"})
            );
            assert_eq!(
                take(aetheryte_dispatch_json(null, std::ptr::null())),
                json!([{
                    "type":"error_occurred","kind":"internal","message":"null handle"
                }])
            );
        }
    }

    #[test]
    fn verified_update_borrows_progress_and_returns_an_owned_reply() {
        extern "C" fn record(event: *const c_char, context: *mut c_void) {
            let events = unsafe { &mut *context.cast::<Vec<CString>>() };
            events.push(unsafe { CStr::from_ptr(event) }.to_owned());
        }

        let dest =
            std::env::temp_dir().join(format!("aetheryte-ffi-update-{}", std::process::id()));
        std::fs::File::create_new(&dest).unwrap();
        let request = CString::new(
            json!({
                "file": {
                    "urls": [], "size": 0,
                    "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                },
                "dest":dest
            })
            .to_string(),
        )
        .unwrap();
        let mut events = Vec::<CString>::new();
        let context = std::ptr::from_mut(&mut events).cast();
        let reply =
            unsafe { aetheryte_update_download_json(request.as_ptr(), Some(record), context) };
        std::fs::remove_file(dest).unwrap();
        assert_eq!(take(reply), json!({"ok":true}));
        assert_eq!(events.len(), 1);
        assert_eq!(
            serde_json::from_slice::<Value>(events[0].as_bytes()).unwrap(),
            json!({"downloaded":0,"total":0})
        );
    }

    #[test]
    fn returned_strings_strip_only_interior_nuls() {
        for text in ["", "hello", "設定", "🎮"] {
            for i in (0..=text.len()).filter(|&i| text.is_char_boundary(i)) {
                let mut input = text.to_owned();
                input.insert_str(i, "\0\0");
                let ptr = into_c_string(input);
                assert_eq!(unsafe { CStr::from_ptr(ptr) }.to_bytes(), text.as_bytes());
                unsafe { aetheryte_free_string(ptr) };
            }
        }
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
            "ffxiv-wine-12.0-rc3-x86_64-v2026.12.27-1.tar.xz"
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

    fn sync_spec(root: &std::path::Path, name: &str) -> Value {
        json!({
            "user_path": root.join(name).join("ffxivConfig"),
            "store": root.join("store"),
            "profile": "main",
            "state_file": root.join(name).join("state.json"),
            "machine": name,
        })
    }

    fn sync_call(f: unsafe extern "C" fn(*const c_char) -> *mut c_char, req: Value) -> Value {
        let req = CString::new(req.to_string()).unwrap();
        take(unsafe { f(req.as_ptr()) })
    }

    #[test]
    fn an_edit_becoming_a_deletion_requires_a_new_choice() {
        for (side, key) in [
            ("local", "sync.here_deleted"),
            ("remote", "sync.there_deleted"),
        ] {
            review_deletion(side, key);
        }
    }

    fn review_deletion(side: &str, key: &str) {
        let root = std::env::temp_dir().join(format!("aetheryte-review-{}", std::process::id()));
        let remote = root.join("a/ffxivConfig/HOTBAR.DAT");
        let local = root.join("b/ffxivConfig/HOTBAR.DAT");
        std::fs::create_dir_all(root.join("a/ffxivConfig")).unwrap();
        std::fs::write(&remote, "base").unwrap();
        sync_call(aetheryte_sync_push_json, sync_spec(&root, "a"));
        sync_call(aetheryte_sync_pull_json, sync_spec(&root, "b"));
        std::fs::write(&remote, "offered").unwrap();
        sync_call(aetheryte_sync_push_json, sync_spec(&root, "a"));
        std::fs::write(&local, "private").unwrap();
        let prompt = sync_call(aetheryte_sync_pull_json, sync_spec(&root, "b"));
        assert_eq!(prompt["result"]["outcome"], "conflict");
        let mut request = sync_spec(&root, "b");
        request["choices"] = json!({ "HOTBAR.DAT": side });
        request["revision"] = prompt["result"]["revision"].clone();
        if side == "remote" {
            std::fs::remove_file(&remote).unwrap();
            sync_call(aetheryte_sync_push_json, sync_spec(&root, "a"));
        } else {
            std::fs::remove_file(&local).unwrap();
        }
        let state = || std::fs::read(root.join("b/state.json")).unwrap();
        let count = || std::fs::read_dir(root.join("store")).unwrap().count();
        let before = (state(), count());
        let refreshed = sync_call(aetheryte_sync_resolve_json, request.clone());
        let preserved = std::fs::read_to_string(&local).ok();
        let after = (state(), count());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            preserved.as_deref(),
            (side == "remote").then_some("private")
        );
        assert_eq!(after, before);
        assert_eq!(refreshed["result"]["outcome"], "conflict");
        assert!(refreshed["result"]["files"][0][side].is_null());
        assert_eq!(
            prompt["result"]["files"][0]["change"]["key"],
            "sync.both_changed"
        );
        assert_eq!(refreshed["result"]["files"][0]["change"]["key"], key);
        assert_ne!(refreshed["result"]["revision"], request["revision"]);
    }

    #[test]
    fn syncs_between_two_profiles_over_c_abi() {
        let root = std::env::temp_dir().join(format!("aetheryte-ffi-sync-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/ffxivConfig")).unwrap();
        std::fs::write(root.join("a/ffxivConfig/MACROSYS.DAT"), "a").unwrap();
        std::fs::create_dir_all(root.join("b/ffxivConfig")).unwrap();
        std::fs::write(root.join("b/ffxivConfig/MACROSYS.DAT"), "b").unwrap();

        let pushed = sync_call(aetheryte_sync_push_json, sync_spec(&root, "a"));
        let conflict = sync_call(aetheryte_sync_pull_json, sync_spec(&root, "b"));
        let mut resolve = sync_spec(&root, "b");
        resolve["choices"] = json!({ "MACROSYS.DAT": "remote" });
        let missing = sync_call(aetheryte_sync_resolve_json, resolve.clone());
        assert_eq!(missing["ok"], false);
        resolve["revision"] = conflict["result"]["revision"].clone();
        let resolved = sync_call(aetheryte_sync_resolve_json, resolve);
        let after = std::fs::read_to_string(root.join("b/ffxivConfig/MACROSYS.DAT")).unwrap();
        let bad = sync_call(aetheryte_sync_push_json, json!({}));
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(pushed["result"]["outcome"], "pushed");
        assert_eq!(conflict["result"]["outcome"], "conflict");
        assert_eq!(conflict["result"]["files"][0]["path"], "MACROSYS.DAT");
        assert_eq!(resolved["result"]["outcome"], "pushed");
        assert_eq!(after, "a");
        assert_eq!(bad["ok"], false);
    }
}
