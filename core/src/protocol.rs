use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppState {
    #[default]
    Idle,
    CheckingUpdate,
    Patching,
    AwaitingLogin,
    LoggingIn,
    GameRunning,
    Syncing,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Validation,
    Auth,
    Network,
    Patch,
    Runtime,
    Sync,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Intent {
    Start {
        #[serde(default)]
        args: Vec<String>,
    },
    UpdateChecked {
        needs_patch: bool,
    },
    PatchFinished,
    SubmitLogin {
        email: String,
        password: String,
        otp: String,
        recaptcha_token: String,
    },
    LoginSucceeded {
        session_id: String,
        remain_seconds: i64,
        subscription_type: i64,
    },
    GameStarted {
        pid: u32,
    },
    GameExited {
        exit_code: i32,
    },
    SyncFinished,
    Fail {
        kind: ErrorKind,
        message: String,
    },
    Retry,
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    StateChanged {
        state: AppState,
    },
    LaunchRequested {
        profile: Option<String>,
    },
    LoginReady {
        session_id: String,
        remain_seconds: i64,
        subscription_type: i64,
    },
    ErrorOccurred {
        kind: ErrorKind,
        message: String,
    },
}
