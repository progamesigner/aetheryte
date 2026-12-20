//! Account secrets in the system's credential store: the macOS Keychain, the Windows Credential
//! Manager or a Secret Service keyring. Calls may block while the system asks to unlock it.

use keyring_core::{Entry, Error};
use serde::{Deserialize, Serialize};

const SERVICE: &str = "Aetheryte";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    Password,
}

impl SecretKind {
    fn name(self) -> &'static str {
        match self {
            SecretKind::Password => "password",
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
}

impl SecretError {
    /// A stable name for the UI to choose its message by.
    pub fn kind(&self) -> &'static str {
        match self {
            SecretError::Unavailable(_) => "unavailable",
            SecretError::Failed(_) | SecretError::BadAccount(_) => "failed",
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

pub fn set(account: &str, kind: SecretKind, value: &str) -> Result<(), SecretError> {
    Ok(entry(account, kind)?.set_password(value)?)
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
    fn refuses_ids_that_could_name_another_entry() {
        for id in ["", "a/password", "../x", &"a".repeat(65)] {
            assert_eq!(get(id, SecretKind::Password).unwrap_err().kind(), "failed");
        }
    }
}
