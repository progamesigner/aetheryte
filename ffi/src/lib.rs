use std::ffi::{CStr, CString, c_char};
use std::sync::Mutex;

use aetheryte_core::auth::{self, LoginCredentials};
use aetheryte_core::launch::{self, LaunchSpec};
use aetheryte_core::machine::StateMachine;
use aetheryte_core::protocol::{ErrorKind, Event, Intent};
use serde_json::json;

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

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_destroy(handle: *mut AetheryteHandle) {
    if !handle.is_null() {
        unsafe {
            drop(Box::from_raw(handle));
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_state_json(handle: *mut AetheryteHandle) -> *mut c_char {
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

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_dispatch_json(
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

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_login_json(request_json: *const c_char) -> *mut c_char {
    let raw = match read_c_str(request_json) {
        Ok(s) => s,
        Err(msg) => return into_c_string(json!({ "ok": false, "error": msg }).to_string()),
    };

    let creds: LoginCredentials = match serde_json::from_str(raw) {
        Ok(c) => c,
        Err(err) => {
            return into_c_string(
                json!({ "ok": false, "error": format!("invalid login request: {err}") }).to_string(),
            );
        }
    };

    match auth::login(&creds) {
        Ok(session) => into_c_string(json!({ "ok": true, "session": session }).to_string()),
        Err(err) => into_c_string(json!({ "ok": false, "error": err.to_string() }).to_string()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_prepare_launch_json(request_json: *const c_char) -> *mut c_char {
    let raw = match read_c_str(request_json) {
        Ok(s) => s,
        Err(msg) => return into_c_string(json!({ "ok": false, "error": msg }).to_string()),
    };

    let spec: LaunchSpec = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return into_c_string(
                json!({ "ok": false, "error": format!("invalid launch request: {err}") })
                    .to_string(),
            );
        }
    };

    match launch::prepare_game_launch(&spec) {
        Ok(resolved) => into_c_string(json!({ "ok": true, "launch": resolved }).to_string()),
        Err(err) => into_c_string(json!({ "ok": false, "error": err.to_string() }).to_string()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_launch_game_json(request_json: *const c_char) -> *mut c_char {
    let raw = match read_c_str(request_json) {
        Ok(s) => s,
        Err(msg) => return into_c_string(json!({ "ok": false, "error": msg }).to_string()),
    };

    let spec: LaunchSpec = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(err) => {
            return into_c_string(
                json!({ "ok": false, "error": format!("invalid launch request: {err}") })
                    .to_string(),
            );
        }
    };

    match launch::spawn_game(&spec) {
        Ok(pid) => into_c_string(json!({ "ok": true, "pid": pid }).to_string()),
        Err(err) => into_c_string(json!({ "ok": false, "error": err.to_string() }).to_string()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn aetheryte_free_string(ptr: *mut c_char) {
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
    fn dispatches_intent_over_c_abi_and_frees_memory() {
        let handle = aetheryte_create();
        assert!(!handle.is_null());

        let intent = CString::new(r#"{"type":"start","args":["--profile","main"]}"#).unwrap();
        let out_ptr = aetheryte_dispatch_json(handle, intent.as_ptr());
        let out_str = unsafe { CStr::from_ptr(out_ptr) }.to_str().unwrap().to_string();
        aetheryte_free_string(out_ptr);

        assert!(out_str.contains("checking_update"));
        assert!(out_str.contains("main"));

        let state_ptr = aetheryte_state_json(handle);
        let state_str = unsafe { CStr::from_ptr(state_ptr) }.to_str().unwrap().to_string();
        aetheryte_free_string(state_ptr);
        assert!(state_str.contains("checking_update"));

        aetheryte_destroy(handle);
    }
}
