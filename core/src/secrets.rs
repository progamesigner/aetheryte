//! Account secrets in the system's credential store: the macOS Keychain, the Windows Credential
//! Manager or a Secret Service keyring. Calls may block while the system asks to unlock it.

use keyring_core::{Entry, Error};
use serde::{Deserialize, Serialize};

use crate::totp::{self, Code, TotpError};

const SERVICE: &str = "Aetheryte";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    Password,
    /// A one-time password key, kept as unpadded Base32.
    Totp,
    /// A password the app encrypted with a system key; stored as given.
    SealedPassword,
    /// A one-time password key the app encrypted with a system key; stored as given.
    SealedTotp,
}

impl SecretKind {
    fn name(self) -> &'static str {
        match self {
            SecretKind::Password => "password",
            SecretKind::Totp => "totp",
            SecretKind::SealedPassword => "sealed-password",
            SecretKind::SealedTotp => "sealed-totp",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("no credential store: {0}")]
    Unavailable(String),
    #[error("credential store failed: {0}")]
    Failed(String),
    #[error("not an account id: {0:?}")]
    BadAccount(String),
    #[error(transparent)]
    Invalid(#[from] TotpError),
}

impl SecretError {
    /// A stable name for the UI to choose its message by.
    pub fn kind(&self) -> &'static str {
        match self {
            SecretError::Unavailable(_) => "unavailable",
            SecretError::Failed(_) | SecretError::BadAccount(_) => "failed",
            SecretError::Invalid(_) => "invalid",
        }
    }
}

impl From<Error> for SecretError {
    fn from(err: Error) -> Self {
        match err {
            Error::NoDefaultStore | Error::NoStorageAccess(_) | Error::PlatformFailure(_) => {
                SecretError::Unavailable(err.to_string())
            }
            other => SecretError::Failed(other.to_string()),
        }
    }
}

/// A one-time password key is checked and normalized first, so a stored key always works.
pub fn set(account: &str, kind: SecretKind, value: &str) -> Result<(), SecretError> {
    let value = match kind {
        SecretKind::Totp => totp::normalize(value)?,
        SecretKind::Password | SecretKind::SealedPassword | SecretKind::SealedTotp => {
            value.to_owned()
        }
    };
    Ok(entry(account, kind)?.set_password(&value)?)
}

/// The account's current one-time password, without handing its key out; None when it has none.
pub fn totp_code(account: &str) -> Result<Option<Code>, SecretError> {
    get(account, SecretKind::Totp)?
        .map(|key| totp::code_now(&key).map_err(SecretError::from))
        .transpose()
}

/// None when the account has no such secret.
pub fn get(account: &str, kind: SecretKind) -> Result<Option<String>, SecretError> {
    match entry(account, kind)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoEntry) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Deleting a secret that is not there succeeds.
pub fn delete(account: &str, kind: SecretKind) -> Result<(), SecretError> {
    match entry(account, kind)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(err) => Err(err.into()),
    }
}

/// Entries are named `<account id>/<kind>` under one service, so an account's secrets list together.
fn entry(account: &str, kind: SecretKind) -> Result<Entry, SecretError> {
    let valid = !account.is_empty()
        && account.len() <= 64
        && account
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !valid {
        return Err(SecretError::BadAccount(account.to_owned()));
    }
    install_platform_store()?;
    Ok(Entry::new(SERVICE, &format!("{account}/{}", kind.name()))?)
}

/// Installs the platform's store on first use; tests install a mock store instead.
#[cfg(not(test))]
fn install_platform_store() -> Result<(), SecretError> {
    keyring::Entry::store_status()
        .as_ref()
        .map_err(|err| SecretError::Unavailable(err.to_string()))
        .copied()
}

#[cfg(test)]
fn install_platform_store() -> Result<(), SecretError> {
    static MOCK: std::sync::Once = std::sync::Once::new();
    MOCK.call_once(|| keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_reads_and_deletes_a_password() {
        let id = "8d9a0c1e-0000-4000-8000-000000000001";
        assert_eq!(get(id, SecretKind::Password).unwrap(), None);
        set(id, SecretKind::Password, "hunter2").unwrap();
        assert_eq!(
            get(id, SecretKind::Password).unwrap().as_deref(),
            Some("hunter2")
        );
        set(id, SecretKind::Password, "new").unwrap();
        assert_eq!(
            get(id, SecretKind::Password).unwrap().as_deref(),
            Some("new")
        );
        delete(id, SecretKind::Password).unwrap();
        assert_eq!(get(id, SecretKind::Password).unwrap(), None);
        delete(id, SecretKind::Password).unwrap();
    }

    #[test]
    fn keeps_a_one_time_password_key_normalized_and_gives_codes() {
        let id = "8d9a0c1e-0000-4000-8000-000000000002";
        assert_eq!(totp_code(id).unwrap(), None);
        let err = set(id, SecretKind::Totp, "123456").unwrap_err();
        assert_eq!(err.kind(), "invalid");
        assert_eq!(get(id, SecretKind::Totp).unwrap(), None);
        set(
            id,
            SecretKind::Totp,
            "gezd gnbv gy3t qojq gezd gnbv gy3t qojq",
        )
        .unwrap();
        assert_eq!(
            get(id, SecretKind::Totp).unwrap().as_deref(),
            Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ")
        );
        assert_eq!(totp_code(id).unwrap().unwrap().code.len(), 6);
        delete(id, SecretKind::Totp).unwrap();
        assert_eq!(totp_code(id).unwrap(), None);
    }

    #[test]
    fn keeps_encrypted_secrets_as_given_beside_the_plain_ones() {
        let id = "8d9a0c1e-0000-4000-8000-000000000003";
        set(id, SecretKind::SealedPassword, "b64/+=").unwrap();
        set(id, SecretKind::SealedTotp, "not base32 !").unwrap();
        assert_eq!(get(id, SecretKind::Password).unwrap(), None);
        assert_eq!(totp_code(id).unwrap(), None);
        assert_eq!(
            get(id, SecretKind::SealedPassword).unwrap().as_deref(),
            Some("b64/+=")
        );
        assert_eq!(
            get(id, SecretKind::SealedTotp).unwrap().as_deref(),
            Some("not base32 !")
        );
    }

    #[test]
    fn refuses_ids_that_could_name_another_entry() {
        for id in ["", "a/password", "../x", &"a".repeat(65)] {
            assert_eq!(get(id, SecretKind::Password).unwrap_err().kind(), "failed");
        }
    }
}
