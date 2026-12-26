use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacArch {
    #[default]
    X86_64Rosetta,
    Arm64Fex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Runtime {
    #[default]
    Native,
    WineMac {
        arch: MacArch,
    },
    Proton,
}

pub(crate) fn download(url: &str, https_only: bool) -> reqwest::Result<Response> {
    Client::builder()
        .https_only(https_only)
        .connect_timeout(Duration::from_secs(30))
        .timeout(None)
        .build()?
        .get(url)
        .send()?
        .error_for_status()
}

pub(crate) enum VerifyError {
    Io(io::Error),
    Size(u64),
    Checksum(String),
}

impl From<io::Error> for VerifyError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub(crate) enum Reports {
    EveryRead,
    EveryMiBAndEnd,
}

pub(crate) fn write_verified(
    source: impl Read,
    dest: &Path,
    size: u64,
    sha256: &str,
    reports: Reports,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), VerifyError> {
    // Read one byte past the pin to distinguish an oversized response from EOF.
    let mut source = source.take(size + 1);
    let mut file = File::create(dest)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    let mut downloaded = 0;
    let mut reported = 0;
    progress(0, size);
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        file.write_all(&buffer[..count])?;
        hash.update(&buffer[..count]);
        downloaded += count as u64;
        if matches!(reports, Reports::EveryRead) || downloaded - reported >= 1 << 20 {
            reported = downloaded;
            progress(downloaded, size);
        }
    }
    file.sync_all()?;
    if matches!(reports, Reports::EveryMiBAndEnd) {
        progress(downloaded, size);
    }
    if downloaded != size {
        return Err(VerifyError::Size(downloaded));
    }
    let actual = crate::auth::to_hex(hash.finalize());
    if actual != sha256 {
        return Err(VerifyError::Checksum(actual));
    }
    Ok(())
}
