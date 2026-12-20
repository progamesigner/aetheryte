use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::header::USER_AGENT;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::region::{Region, TAIWAN_LOGIN_BASE_URL};

const LAUNCHER_UA: &str = concat!("Mozilla/5.0 (Aetheryte/", env!("CARGO_PKG_VERSION"), ")");
const ERROR_KEYS: [&str; 6] = [
    "error",
    "errMsg",
    "errorMessage",
    "errorMsg",
    "err",
    "message",
];

#[derive(Debug, Clone, Deserialize)]
pub struct LoginCredentials {
    #[serde(default)]
    pub region: Region,
    pub email: String,
    pub password: String,
    pub otp: String,
    pub recaptcha_token: String,
    #[serde(default)]
    pub pre_encoded_hex: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginSession {
    pub session_id: String,
    pub remain_seconds: i64,
    pub subscription_type: i64,
}

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("region not implemented yet: {0:?}")]
    UnsupportedRegion(Region),
    #[error("missing required login field: {0}")]
    MissingField(&'static str),
    #[error("OTP must be 6 ASCII digits")]
    InvalidOtp,
    #[error("無法連線到登入伺服器，請確認網路連線。")]
    Network(String),
    #[error("{0}")]
    Rejected(String),
}

pub fn to_hex(input: impl AsRef<[u8]>) -> String {
    let input = input.as_ref();
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn build_login_payload(creds: &LoginCredentials) -> Result<Value, AuthError> {
    if creds.email.trim().is_empty() {
        return Err(AuthError::MissingField("email"));
    }
    if creds.password.is_empty() {
        return Err(AuthError::MissingField("password"));
    }
    if creds.recaptcha_token.trim().is_empty() {
        return Err(AuthError::MissingField("recaptcha_token"));
    }
    let otp = creds.otp.trim();
    if otp.len() != 6 || !otp.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AuthError::InvalidOtp);
    }

    let email = if creds.pre_encoded_hex {
        creds.email.trim().to_string()
    } else {
        to_hex(creds.email.trim())
    };
    let password = if creds.pre_encoded_hex {
        creds.password.clone()
    } else {
        to_hex(&creds.password)
    };

    Ok(json!({
        "email": email,
        "password": password,
        "code": otp,
        "token": creds.recaptcha_token.trim(),
    }))
}

pub fn login(creds: &LoginCredentials) -> Result<LoginSession, AuthError> {
    match creds.region {
        Region::Taiwan => login_taiwan(creds),
        other => Err(AuthError::UnsupportedRegion(other)),
    }
}

fn login_taiwan(creds: &LoginCredentials) -> Result<LoginSession, AuthError> {
    let payload = build_login_payload(creds)?;
    // Disable redirects so credentials are never forwarded to another host.
    let client = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| AuthError::Network(e.to_string()))?;

    let first = post_json(&client, TAIWAN_LOGIN_BASE_URL, "launcherLogin", &payload)?;
    let login_token = first
        .get("token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AuthError::Rejected("登入伺服器沒有回傳登入憑證。".into()))?;

    let second = post_json(
        &client,
        TAIWAN_LOGIN_BASE_URL,
        "launcherSession",
        &json!({ "token": login_token }),
    )?;
    let session_id = second
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AuthError::Rejected("登入伺服器沒有回傳工作階段。".into()))?;

    Ok(LoginSession {
        session_id: session_id.to_string(),
        remain_seconds: first.get("remain").and_then(Value::as_i64).unwrap_or(0),
        subscription_type: first.get("sub").and_then(Value::as_i64).unwrap_or(0),
    })
}

fn post_json(
    client: &Client,
    base_url: &str,
    endpoint: &str,
    payload: &Value,
) -> Result<Value, AuthError> {
    let resp = client
        .post(format!("{base_url}{endpoint}"))
        .header(USER_AGENT, LAUNCHER_UA)
        .json(payload)
        .send()
        .map_err(|e| AuthError::Network(e.to_string()))?;

    let status = resp.status();
    let data: Value = resp.json().map_err(|_| {
        AuthError::Rejected(format!("登入伺服器回應異常（HTTP {}）。", status.as_u16()))
    })?;

    if let Some(reason) = ERROR_KEYS.iter().find_map(|key| {
        data.get(*key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    }) {
        return Err(AuthError::Rejected(reason.to_string()));
    }

    if !status.is_success() || !data.is_object() {
        return Err(AuthError::Rejected(format!(
            "登入伺服器回應異常（HTTP {}）。",
            status.as_u16()
        )));
    }

    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_credentials_as_lowercase_utf8_hex() {
        let payload = build_login_payload(&LoginCredentials {
            region: Region::Taiwan,
            email: "ab".into(),
            password: "cd".into(),
            otp: "012345".into(),
            recaptcha_token: "tok".into(),
            pre_encoded_hex: false,
        })
        .unwrap();

        assert_eq!(
            payload,
            json!({
                "email": "6162",
                "password": "6364",
                "code": "012345",
                "token": "tok",
            })
        );
    }

    #[test]
    fn rejects_non_six_digit_otp() {
        let err = build_login_payload(&LoginCredentials {
            region: Region::Taiwan,
            email: "a@b.c".into(),
            password: "pw".into(),
            otp: "12345".into(),
            recaptcha_token: "tok".into(),
            pre_encoded_hex: false,
        })
        .unwrap_err();

        assert!(matches!(err, AuthError::InvalidOtp));
    }

    #[test]
    fn login_errors_read_as_plain_chinese() {
        // The server's reason is already user-facing; the apps show it as-is.
        assert_eq!(
            AuthError::Rejected("驗證碼錯誤。".into()).to_string(),
            "驗證碼錯誤。"
        );
        assert_eq!(
            AuthError::Network("dns error".into()).to_string(),
            "無法連線到登入伺服器，請確認網路連線。"
        );
    }
}
