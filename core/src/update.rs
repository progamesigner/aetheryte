//! Launcher self-update. Each release publishes `update.json`, which names the newest version
//! and its files with their SHA-256, and `update.json.sig`, one `<algorithm> <hex>` signature
//! per line. A source that fails in any way (network, signature, format) passes the check on to
//! the next one.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use fips205::slh_dsa_sha2_128s;
use fips205::traits::{SerDes, Verifier};
use reqwest::blocking::{Client, Response};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Where to look for `update.json`, in order. The GitHub release stays as the fallback once the
/// website hosts a copy too.
pub const SOURCES: &[&str] =
    &["https://github.com/progamesigner/aetheryte/releases/latest/download/update.json"];

/// Overrides `SOURCES` with one URL, to try a staged release; its manifest must still be signed.
pub const SOURCE_ENV: &str = "AETHERYTE_UPDATE_URL";

/// The trusted keys, `<algorithm>:<hex>` separated by whitespace or commas, from the build's
/// environment. A build without them fails every check with `NotConfigured` and shows nothing.
pub const PUBLIC_KEYS: &str = match option_env!("AUTO_UPDATE_SIGNING_PUBLIC_KEYS") {
    Some(keys) => keys,
    None => "",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Algorithm {
    Ed25519,
    /// SLH-DSA (FIPS 205), pure mode with an empty context, as `openssl pkeyutl -rawin` signs.
    SlhDsaSha2_128s,
}

impl Algorithm {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ed25519 => "ed25519",
            Self::SlhDsaSha2_128s => "slh-dsa-sha2-128s",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [Self::Ed25519, Self::SlhDsaSha2_128s]
            .into_iter()
            .find(|algorithm| algorithm.name() == name)
    }

    fn key_len(self) -> usize {
        match self {
            Self::Ed25519 => 32,
            Self::SlhDsaSha2_128s => slh_dsa_sha2_128s::PK_LEN,
        }
    }

    fn verify(self, key: &[u8], message: &[u8], signature: &[u8]) -> bool {
        match self {
            Self::Ed25519 => UnparsedPublicKey::new(&ED25519, key)
                .verify(message, signature)
                .is_ok(),
            Self::SlhDsaSha2_128s => {
                let (Ok(key), Ok(signature)) = (key.try_into(), signature.try_into()) else {
                    return false;
                };
                slh_dsa_sha2_128s::PublicKey::try_from_bytes(key)
                    .is_ok_and(|key| key.verify(message, signature, b""))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    pub algorithm: Algorithm,
    pub bytes: Vec<u8>,
}

/// Every entry must parse: a typo must not quietly drop one of the required signatures.
pub fn parse_keys(text: &str) -> Result<Vec<PublicKey>> {
    let keys = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let (name, hex) = entry.split_once(':')?;
            let algorithm = Algorithm::parse(name)?;
            let bytes = from_hex(hex).filter(|bytes| bytes.len() == algorithm.key_len())?;
            Some(PublicKey { algorithm, bytes })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(UpdateError::NotConfigured)?;
    if keys.is_empty() {
        return Err(UpdateError::NotConfigured);
    }
    Ok(keys)
}

const MANIFEST_LIMIT: u64 = 1024 * 1024;
const BUFFER: usize = 256 * 1024;

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("update signing key is not configured")]
    NotConfigured,
    #[error("network error: {0}")]
    Network(String),
    #[error("update manifest signature does not verify")]
    BadSignature,
    #[error("unrecognized update manifest: {0}")]
    Parse(String),
    #[error("downloaded update does not match: {0}")]
    Mismatch(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl UpdateError {
    /// A stable name for the launchers, which word each failure their own way.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::Network(_) => "network",
            Self::BadSignature => "signature",
            Self::Parse(_) => "format",
            Self::Mismatch(_) => "mismatch",
            Self::Io(_) => "io",
        }
    }
}

pub type Result<T> = std::result::Result<T, UpdateError>;

/// A version as releases tag it: `MAJOR.MINOR.PATCH`, optionally `-prerelease`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<String>,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let mut parts = core.split('.').map(number);
        let (major, minor, patch) = (parts.next()??, parts.next()??, parts.next()??);
        if parts.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(pre) => {
                let ids: Vec<String> = pre.split('.').map(str::to_owned).collect();
                let valid = |id: &String| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                };
                if !ids.iter().all(valid) {
                    return None;
                }
                ids
            }
        };
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

/// A numeric field: digits only, no leading zero.
fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

impl Ord for Version {
    /// Semantic Versioning precedence: a prerelease sorts before its release.
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => compare_pre(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_pre(a: &[String], b: &[String]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// One downloadable file: every URL serves the same bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateFile {
    pub urls: Vec<String>,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    /// The release page, for the full notes and manual downloads.
    pub notes_url: String,
    /// Highlights by language tag, such as `zh-TW`.
    #[serde(default)]
    pub notes: BTreeMap<String, Vec<String>>,
    /// Keyed by build: `macos`, `windows-x64`, `windows-x64-slim`, `windows-x64-portable`, …
    #[serde(default)]
    pub files: BTreeMap<String, UpdateFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CheckRequest {
    /// The running launcher's version; the apps share the core's.
    #[serde(default = "own_version")]
    pub current: String,
    /// The build to download, if this launcher can install updates itself.
    #[serde(default)]
    pub file: Option<String>,
}

fn own_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Available {
    pub version: String,
    pub notes_url: String,
    pub notes: BTreeMap<String, Vec<String>>,
    /// The requested build's file; None when the release has no such build.
    pub file: Option<UpdateFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DownloadRequest {
    pub file: UpdateFile,
    /// Where the verified file ends up; nothing appears there unless it matches.
    pub dest: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
}

/// Something that serves bytes by URL: HTTPS in production, a map in tests.
pub trait Fetch {
    fn get(&self, url: &str) -> std::result::Result<Box<dyn Read + '_>, String>;
}

impl Fetch for Client {
    fn get(&self, url: &str) -> std::result::Result<Box<dyn Read + '_>, String> {
        let response = Client::get(self, url)
            .send()
            .and_then(Response::error_for_status)
            .map_err(|e| e.to_string())?;
        Ok(Box::new(response))
    }
}

fn client() -> Result<Client> {
    Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        // The blocking client applies this to every read, so it only fires on a stalled transfer.
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("Aetheryte/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| UpdateError::Network(e.to_string()))
}

/// Asks the update sources whether a newer launcher exists; blocks on the network.
pub fn check(request: &CheckRequest) -> Result<Option<Available>> {
    let keys = parse_keys(PUBLIC_KEYS)?;
    let override_url = std::env::var(SOURCE_ENV).ok().filter(|url| !url.is_empty());
    let sources: &[&str] = match &override_url {
        Some(url) => &[url.as_str()],
        None => SOURCES,
    };
    check_with(&client()?, sources, &keys, request)
}

pub fn check_with(
    fetch: &dyn Fetch,
    sources: &[&str],
    keys: &[PublicKey],
    request: &CheckRequest,
) -> Result<Option<Available>> {
    let current = Version::parse(&request.current)
        .ok_or_else(|| UpdateError::Parse(format!("current version {}", request.current)))?;
    let mut manifest = first_success(sources, "no update source", |url| {
        fetch_one(fetch, url, keys)
    })?;
    let latest = Version::parse(&manifest.version)
        .ok_or_else(|| UpdateError::Parse(format!("version {}", manifest.version)))?;
    if latest <= current {
        return Ok(None);
    }
    let file = request
        .file
        .as_ref()
        .and_then(|name| manifest.files.remove(name));
    Ok(Some(Available {
        version: latest.to_string(),
        notes_url: manifest.notes_url,
        notes: manifest.notes,
        file,
    }))
}

/// Try URLs in order. Local I/O errors are fatal, otherwise report the last failure.
fn first_success<T>(
    urls: &[impl AsRef<str>],
    empty: &str,
    mut attempt: impl FnMut(&str) -> Result<T>,
) -> Result<T> {
    let mut last = None;
    for url in urls {
        match attempt(url.as_ref()) {
            Err(error) if !matches!(error, UpdateError::Io(_)) => last = Some(error),
            result => return result,
        }
    }
    Err(last.unwrap_or_else(|| UpdateError::Network(empty.into())))
}

fn fetch_one(fetch: &dyn Fetch, source: &str, keys: &[PublicKey]) -> Result<Manifest> {
    let body = read_limited(fetch, source)?;
    let signatures = read_limited(fetch, &format!("{source}.sig"))?;
    verify(keys, &body, &signatures)?;
    serde_json::from_slice(&body).map_err(|e| UpdateError::Parse(e.to_string()))
}

fn read_limited(fetch: &dyn Fetch, url: &str) -> Result<Vec<u8>> {
    let reader = fetch.get(url).map_err(UpdateError::Network)?;
    let mut body = Vec::new();
    reader
        .take(MANIFEST_LIMIT + 1)
        .read_to_end(&mut body)
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    if body.len() as u64 > MANIFEST_LIMIT {
        return Err(UpdateError::Parse(format!("{url} is too large")));
    }
    Ok(body)
}

/// Each algorithm among `keys` needs a valid signature from one of its keys, so a manifest stays
/// safe while any one algorithm holds. Lines in an unknown algorithm are skipped.
pub fn verify(keys: &[PublicKey], message: &[u8], signatures: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(signatures).map_err(|_| UpdateError::BadSignature)?;
    let lines = text.lines().filter_map(|line| line.trim().split_once(' '));
    let required: BTreeSet<Algorithm> = keys.iter().map(|key| key.algorithm).collect();
    if required.is_empty() {
        return Err(UpdateError::NotConfigured);
    }
    for algorithm in required {
        let signed = lines
            .clone()
            .filter(|(name, _)| *name == algorithm.name())
            .filter_map(|(_, hex)| from_hex(hex.trim()))
            .any(|signature| {
                keys.iter()
                    .filter(|key| key.algorithm == algorithm)
                    .any(|key| algorithm.verify(&key.bytes, message, &signature))
            });
        if !signed {
            return Err(UpdateError::BadSignature);
        }
    }
    Ok(())
}

/// Downloads the file from its first working URL; blocks, emitting progress.
pub fn download(
    request: &DownloadRequest,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<()> {
    download_with(&client()?, request, progress)
}

pub fn download_with(
    fetch: &dyn Fetch,
    request: &DownloadRequest,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<()> {
    let file = &request.file;
    if request.dest.is_file() && matches(&request.dest, file)? {
        progress(DownloadProgress {
            downloaded: file.size,
            total: file.size,
        });
        return Ok(());
    }
    if let Some(parent) = request.dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let part = part_path(&request.dest);
    first_success(&file.urls, "the update has no download URL", |url| {
        receive(fetch, url, file, &part, progress).inspect_err(|_| {
            let _ = fs::remove_file(&part);
        })
    })?;
    fs::rename(part, &request.dest)?;
    Ok(())
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

fn receive(
    fetch: &dyn Fetch,
    url: &str,
    file: &UpdateFile,
    part: &Path,
    progress: &mut dyn FnMut(DownloadProgress),
) -> Result<()> {
    let mut reader = fetch.get(url).map_err(UpdateError::Network)?;
    let mut out = File::create(part)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BUFFER];
    let mut done = 0u64;
    loop {
        progress(DownloadProgress {
            downloaded: done,
            total: file.size,
        });
        let n = reader
            .read(&mut buffer)
            .map_err(|e| UpdateError::Network(e.to_string()))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > file.size {
            return Err(UpdateError::Mismatch(format!(
                "{url} is longer than expected"
            )));
        }
        out.write_all(&buffer[..n])?;
        hasher.update(&buffer[..n]);
    }
    if done != file.size {
        return Err(UpdateError::Network(format!("{url} ended early")));
    }
    if !crate::auth::to_hex(hasher.finalize()).eq_ignore_ascii_case(&file.sha256) {
        return Err(UpdateError::Mismatch(format!(
            "{url} has a different SHA-256"
        )));
    }
    out.sync_all()?;
    Ok(())
}

fn matches(path: &Path, file: &UpdateFile) -> Result<bool> {
    if fs::metadata(path)?.len() != file.size {
        return Ok(false);
    }
    let mut hasher = Sha256::new();
    let mut reader = File::open(path)?;
    let mut buffer = vec![0u8; BUFFER];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(crate::auth::to_hex(hasher.finalize()).eq_ignore_ascii_case(&file.sha256))
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Serves fixed bodies; a missing URL is a network error. Records what was asked for.
    #[derive(Default)]
    struct Fake {
        bodies: HashMap<String, Vec<u8>>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
            self.bodies.insert(url.to_owned(), body.into());
            self
        }
    }

    impl Fetch for Fake {
        fn get(&self, url: &str) -> std::result::Result<Box<dyn Read + '_>, String> {
            self.asked.borrow_mut().push(url.to_owned());
            let body = self.bodies.get(url).ok_or_else(|| format!("404 {url}"))?;
            Ok(Box::new(io::Cursor::new(body.clone())))
        }
    }

    fn keypair() -> Ed25519KeyPair {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
    }

    fn manifest(version: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "version": version,
            "notes_url": format!("https://example.com/v{version}"),
            "notes": { "zh-TW": ["新功能"] },
            "files": { "macos": { "urls": ["https://example.com/a.zip"], "size": 3, "sha256": "00" } },
        }))
        .unwrap()
    }

    /// A source serving `body`, signed by `key`.
    fn signed(fake: Fake, url: &str, body: &[u8], key: &Ed25519KeyPair) -> Fake {
        fake.with(url, body)
            .with(&format!("{url}.sig"), signature_line(key, body).as_bytes())
    }

    fn signature_line(key: &Ed25519KeyPair, body: &[u8]) -> String {
        format!("ed25519 {}\n", crate::auth::to_hex(key.sign(body)))
    }

    fn trusted(key: &Ed25519KeyPair) -> Vec<PublicKey> {
        vec![PublicKey {
            algorithm: Algorithm::Ed25519,
            bytes: key.public_key().as_ref().to_vec(),
        }]
    }

    /// Signed by .github/scripts/sign-update.sh with OpenSSL, as a release is.
    const OPENSSL_KEYS: &str = include_str!("../testdata/keys.txt");
    const OPENSSL_MANIFEST: &[u8] = include_bytes!("../testdata/update.json");
    const OPENSSL_SIGNATURES: &str = include_str!("../testdata/update.json.sig");

    fn without(algorithm: &str) -> String {
        OPENSSL_SIGNATURES
            .lines()
            .filter(|line| !line.starts_with(&format!("{algorithm} ")))
            .map(|line| format!("{line}\n"))
            .collect()
    }

    #[test]
    fn a_release_signed_by_openssl_verifies() {
        let keys = parse_keys(OPENSSL_KEYS).unwrap();
        assert_eq!(keys.len(), 2);
        assert!(verify(&keys, OPENSSL_MANIFEST, OPENSSL_SIGNATURES.as_bytes()).is_ok());
        let manifest: Manifest = serde_json::from_slice(OPENSSL_MANIFEST).unwrap();
        assert_eq!(manifest.version, "0.3.0");
    }

    #[test]
    fn every_trusted_algorithm_must_sign() {
        let keys = parse_keys(OPENSSL_KEYS).unwrap();
        for algorithm in ["ed25519", "slh-dsa-sha2-128s"] {
            let partial = without(algorithm);
            assert!(
                matches!(
                    verify(&keys, OPENSSL_MANIFEST, partial.as_bytes()),
                    Err(UpdateError::BadSignature)
                ),
                "{algorithm} left out"
            );
        }
        // A build that trusts only Ed25519 still accepts the release.
        let ed25519: Vec<PublicKey> = keys
            .iter()
            .filter(|key| key.algorithm == Algorithm::Ed25519)
            .cloned()
            .collect();
        let only_ed25519 = without("slh-dsa-sha2-128s");
        assert!(verify(&ed25519, OPENSSL_MANIFEST, only_ed25519.as_bytes()).is_ok());
    }

    #[test]
    fn a_changed_manifest_fails_both_algorithms() {
        let keys = parse_keys(OPENSSL_KEYS).unwrap();
        let mut changed = OPENSSL_MANIFEST.to_vec();
        changed[2] ^= 1;
        for key in &keys {
            let one = std::slice::from_ref(key);
            assert!(verify(one, OPENSSL_MANIFEST, OPENSSL_SIGNATURES.as_bytes()).is_ok());
            assert!(verify(one, &changed, OPENSSL_SIGNATURES.as_bytes()).is_err());
        }
    }

    #[test]
    fn any_listed_key_of_an_algorithm_is_accepted() {
        let (old, new) = (keypair(), keypair());
        let body = manifest("0.3.0");
        let keys = [trusted(&old), trusted(&new)].concat();
        for key in [&old, &new] {
            assert!(verify(&keys, &body, signature_line(key, &body).as_bytes()).is_ok());
        }
        let stranger = signature_line(&keypair(), &body);
        assert!(verify(&keys, &body, stranger.as_bytes()).is_err());
    }

    #[test]
    fn unknown_or_broken_signature_lines_are_skipped() {
        let key = keypair();
        let body = manifest("0.3.0");
        let text = format!(
            "ml-dsa-65 00ff\ned25519 zz\n\ngarbage\n{}",
            signature_line(&key, &body)
        );
        assert!(verify(&trusted(&key), &body, text.as_bytes()).is_ok());
        assert!(verify(&trusted(&key), &body, b"\xff\xfe").is_err());
        assert!(matches!(
            verify(&[], &body, signature_line(&key, &body).as_bytes()),
            Err(UpdateError::NotConfigured)
        ));
    }

    #[test]
    fn the_key_list_parses_whole_or_not_at_all() {
        let ed = "ed25519:".to_owned() + &"ab".repeat(32);
        let slh = "slh-dsa-sha2-128s:".to_owned() + &"cd".repeat(32);
        let keys = parse_keys(&format!("{ed},{slh}\n  {ed}\r\n")).unwrap();
        let algorithms: Vec<Algorithm> = keys.iter().map(|key| key.algorithm).collect();
        assert_eq!(
            algorithms,
            [
                Algorithm::Ed25519,
                Algorithm::SlhDsaSha2_128s,
                Algorithm::Ed25519
            ]
        );
        for broken in [
            String::new(),
            " \n ,".to_owned(),
            format!("{ed} ed25519:abcd"),
            format!("{ed} rsa:{}", "ab".repeat(32)),
            format!("{ed} {}", "ab".repeat(32)),
            format!("{slh}zz"),
        ] {
            assert!(
                matches!(parse_keys(&broken), Err(UpdateError::NotConfigured)),
                "{broken:?}"
            );
        }
    }

    fn request(current: &str) -> CheckRequest {
        CheckRequest {
            current: current.into(),
            file: Some("macos".into()),
        }
    }

    #[test]
    fn offers_a_newer_release_with_its_build() {
        let key = keypair();
        let fake = signed(
            Fake::default(),
            "https://a/update.json",
            &manifest("0.3.0"),
            &key,
        );
        let found = check_with(
            &fake,
            &["https://a/update.json"],
            &trusted(&key),
            &request("0.2.0"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(found.version, "0.3.0");
        assert_eq!(found.notes["zh-TW"], vec!["新功能"]);
        assert_eq!(found.file.unwrap().urls, vec!["https://example.com/a.zip"]);
    }

    #[test]
    fn stays_quiet_on_the_same_or_an_older_release() {
        let key = keypair();
        for current in ["0.3.0", "0.3.1", "1.0.0"] {
            let fake = signed(Fake::default(), "https://a/u", &manifest("0.3.0"), &key);
            let found = check_with(&fake, &["https://a/u"], &trusted(&key), &request(current));
            assert_eq!(found.unwrap(), None, "current {current}");
        }
    }

    #[test]
    fn a_missing_build_still_reports_the_release() {
        let key = keypair();
        let fake = signed(Fake::default(), "https://a/u", &manifest("0.3.0"), &key);
        let req = CheckRequest {
            current: "0.2.0".into(),
            file: Some("windows-x64".into()),
        };
        let found = check_with(&fake, &["https://a/u"], &trusted(&key), &req).unwrap();
        assert_eq!(found.unwrap().file, None);
    }

    #[test]
    fn an_unsigned_or_foreign_manifest_is_refused() {
        let (key, other) = (keypair(), keypair());
        let body = manifest("9.9.9");
        let foreign = signed(Fake::default(), "https://a/u", &body, &other);
        let unsigned = Fake::default().with("https://a/u", body.clone());
        // Without a .sig file the fetch itself fails, before any signature is read.
        for (fake, kind) in [(foreign, "signature"), (unsigned, "network")] {
            let found = check_with(&fake, &["https://a/u"], &trusted(&key), &request("0.2.0"));
            assert_eq!(found.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn falls_back_to_the_next_source_when_one_fails() {
        let key = keypair();
        let sources = ["https://site/u", "https://github/u"];
        let failures: Vec<Fake> = vec![
            // Down: nothing served.
            Fake::default(),
            // Signed by someone else.
            signed(Fake::default(), sources[0], &manifest("9.0.0"), &keypair()),
            // Signed, but not a manifest.
            signed(Fake::default(), sources[0], b"<html>", &key),
        ];
        for fake in failures {
            let fake = signed(fake, sources[1], &manifest("0.3.0"), &key);
            let found = check_with(&fake, &sources, &trusted(&key), &request("0.2.0"));
            assert_eq!(found.unwrap().unwrap().version, "0.3.0");
        }
    }

    #[test]
    fn a_working_first_source_is_the_only_one_asked() {
        let key = keypair();
        let fake = signed(Fake::default(), "https://site/u", &manifest("0.3.0"), &key);
        check_with(
            &fake,
            &["https://site/u", "https://github/u"],
            &trusted(&key),
            &request("0.2.0"),
        )
        .unwrap();
        assert!(
            fake.asked
                .borrow()
                .iter()
                .all(|url| url.starts_with("https://site/"))
        );
    }

    #[test]
    fn every_source_failing_is_an_error() {
        let key = keypair();
        let found = check_with(
            &Fake::default(),
            &["https://a/u", "https://b/u"],
            &trusted(&key),
            &request("0.2.0"),
        );
        assert!(matches!(found, Err(UpdateError::Network(_))));
        assert_eq!(found.unwrap_err().kind(), "network");
    }

    #[test]
    fn the_built_in_keys_parse_or_are_absent() {
        assert!(PUBLIC_KEYS.is_empty() || parse_keys(PUBLIC_KEYS).is_ok());
    }

    fn file_for(body: &[u8], urls: &[&str]) -> UpdateFile {
        UpdateFile {
            urls: urls.iter().map(|u| u.to_string()).collect(),
            size: body.len() as u64,
            sha256: crate::auth::to_hex(Sha256::digest(body)),
        }
    }

    #[test]
    fn downloads_and_verifies_from_the_first_good_url() {
        let dir = tempfile::tempdir().unwrap();
        let body = b"installer bytes".to_vec();
        let mut corrupt = body.clone();
        corrupt[0] ^= 1;
        let fake = Fake::default()
            .with("https://site/f", corrupt)
            .with("https://github/f", body.clone());
        let request = DownloadRequest {
            file: file_for(
                &body,
                &["https://down/f", "https://site/f", "https://github/f"],
            ),
            dest: dir.path().join("setup.exe"),
        };
        let size = body.len() as u64;
        let mut progress = Vec::new();
        download_with(&fake, &request, &mut |p| {
            assert_eq!(p.total, size);
            progress.push(p.downloaded);
        })
        .unwrap();
        assert_eq!(fs::read(&request.dest).unwrap(), body);
        assert_eq!(progress, [0, size, 0, size]);
        assert!(!part_path(&request.dest).exists());
    }

    #[test]
    fn a_file_that_never_matches_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let body = b"installer bytes".to_vec();
        let fake = Fake::default()
            .with("https://a/f", b"installer bytez".to_vec())
            .with("https://b/f", b"installer bytes and more".to_vec());
        let request = DownloadRequest {
            file: file_for(&body, &["https://a/f", "https://b/f"]),
            dest: dir.path().join("setup.exe"),
        };
        assert!(matches!(
            download_with(&fake, &request, &mut |_| {}),
            Err(UpdateError::Mismatch(_))
        ));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_already_downloaded_file_is_not_fetched_again() {
        let dir = tempfile::tempdir().unwrap();
        let body = b"installer bytes".to_vec();
        let request = DownloadRequest {
            file: file_for(&body, &["https://a/f"]),
            dest: dir.path().join("setup.exe"),
        };
        fs::write(&request.dest, &body).unwrap();
        let fake = Fake::default();
        download_with(&fake, &request, &mut |_| {}).unwrap();
        assert!(fake.asked.borrow().is_empty());
    }

    #[test]
    fn a_valid_signature_does_not_excuse_invalid_utf8_later() {
        let keys = parse_keys(OPENSSL_KEYS).unwrap();
        let mut signatures = OPENSSL_SIGNATURES.as_bytes().to_vec();
        signatures.extend_from_slice(b"\n\xff");
        assert!(matches!(
            verify(&keys, OPENSSL_MANIFEST, &signatures),
            Err(UpdateError::BadSignature)
        ));
    }

    #[test]
    fn a_local_write_failure_stops_before_the_next_mirror() {
        let dir = tempfile::tempdir().unwrap();
        let request = DownloadRequest {
            file: file_for(b"new", &["a", "b"]),
            dest: dir.path().join("setup"),
        };
        fs::create_dir(part_path(&request.dest)).unwrap();
        let fake = Fake::default().with("a", b"new");
        let error = download_with(&fake, &request, &mut |_| {}).unwrap_err();
        assert_eq!(error.kind(), "io");
        assert_eq!(*fake.asked.borrow(), ["a"]);
        assert!(!request.dest.exists());
    }

    #[test]
    fn mirrors_stop_at_first_match_or_report_last_error() {
        let cases: &[(&[&str], Option<&str>)] = &[
            (&[], Some("network")),
            (&["down", "short", "long"], Some("mismatch")),
            (&["bad", "down"], Some("network")),
            (&["long", "short"], Some("network")),
            (&["short", "bad"], Some("mismatch")),
            (&["long", "short", "bad", "good", "down"], None),
        ];
        for &(urls, failure) in cases {
            let dir = tempfile::tempdir().unwrap();
            let request = DownloadRequest {
                file: file_for(b"new", urls),
                dest: dir.path().join("setup"),
            };
            fs::write(&request.dest, b"old").unwrap();
            let fake = Fake::default()
                .with("short", b"ne")
                .with("long", b"new!")
                .with("bad", b"bad")
                .with("good", b"new");
            let result = download_with(&fake, &request, &mut |_| {});
            let tried = urls
                .iter()
                .position(|url| *url == "good")
                .map_or(urls.len(), |i| i + 1);
            assert_eq!(&fake.asked.borrow()[..], &urls[..tried]);
            assert!(!part_path(&request.dest).exists());
            if let Some(kind) = failure {
                assert_eq!(result.unwrap_err().kind(), kind);
                assert_eq!(fs::read(&request.dest).unwrap(), b"old");
            } else {
                result.unwrap();
                assert_eq!(fs::read(&request.dest).unwrap(), b"new");
            }
        }
    }

    fn version() -> impl Strategy<Value = Version> {
        let id = prop_oneof!["[0-9]|[1-9][0-9]{0,3}", "[a-z][a-z0-9-]{0,5}"];
        (
            0u64..20,
            0u64..20,
            0u64..20,
            prop::collection::vec(id, 0..3),
        )
            .prop_map(|(major, minor, patch, pre)| Version {
                major,
                minor,
                patch,
                pre,
            })
    }

    proptest! {
        #[test]
        fn versions_round_trip_through_text(v in version()) {
            prop_assert_eq!(Version::parse(&v.to_string()), Some(v.clone()));
            prop_assert_eq!(Version::parse(&format!("v{v}")), Some(v));
        }

        #[test]
        fn a_prerelease_sorts_before_its_release(v in version(), tag in "[a-z][a-z0-9]{0,4}") {
            let release = Version { pre: Vec::new(), ..v.clone() };
            let pre = Version { pre: vec![tag], ..release.clone() };
            prop_assert!(pre < release);
        }

        #[test]
        fn ordering_is_consistent(a in version(), b in version(), c in version()) {
            prop_assert_eq!(a.cmp(&b), b.cmp(&a).reverse());
            prop_assert_eq!(a == b, a.cmp(&b) == Ordering::Equal);
            if a <= b && b <= c {
                prop_assert!(a <= c);
            }
            if a.pre.is_empty() && b.pre.is_empty() {
                prop_assert_eq!(a.cmp(&b), (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch)));
            }
        }

        #[test]
        fn any_changed_byte_breaks_the_signature(index in any::<prop::sample::Index>(), flip in 1u8..=255) {
            let key = keypair();
            let body = manifest("0.3.0");
            let signature = signature_line(&key, &body);
            let mut changed = body.clone();
            changed[index.index(body.len())] ^= flip;
            prop_assert!(verify(&trusted(&key), &body, signature.as_bytes()).is_ok());
            prop_assert!(verify(&trusted(&key), &changed, signature.as_bytes()).is_err());
        }

        #[test]
        fn any_changed_slh_dsa_signature_byte_fails(index in any::<prop::sample::Index>(), flip in 1u8..=255) {
            let keys: Vec<PublicKey> = parse_keys(OPENSSL_KEYS)
                .unwrap()
                .into_iter()
                .filter(|key| key.algorithm == Algorithm::SlhDsaSha2_128s)
                .collect();
            let line = OPENSSL_SIGNATURES.lines().find(|l| l.starts_with("slh-dsa-sha2-128s ")).unwrap();
            let mut signature = from_hex(line.split_once(' ').unwrap().1).unwrap();
            let at = index.index(signature.len());
            signature[at] ^= flip;
            let text = format!("slh-dsa-sha2-128s {}\n", crate::auth::to_hex(&signature));
            prop_assert!(verify(&keys, OPENSSL_MANIFEST, text.as_bytes()).is_err());
        }
    }
}
