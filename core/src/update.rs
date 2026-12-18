//! Launcher self-update. Each release publishes `update.json`, which names the newest version
//! and its files with their SHA-256, and `update.json.sig`, its raw Ed25519 signature. A source
//! that fails in any way (network, signature, format) passes the check on to the next one.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// The Ed25519 public key, hex. Empty until the release signing key exists: every check then
/// fails with `NotConfigured` and the launcher shows nothing.
pub const PUBLIC_KEY: &str = "";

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
    let key = from_hex(PUBLIC_KEY).ok_or(UpdateError::NotConfigured)?;
    let override_url = std::env::var(SOURCE_ENV).ok().filter(|url| !url.is_empty());
    let sources: Vec<&str> = match &override_url {
        Some(url) => vec![url.as_str()],
        None => SOURCES.to_vec(),
    };
    check_with(&client()?, &sources, &key, request)
}

pub fn check_with(
    fetch: &dyn Fetch,
    sources: &[&str],
    key: &[u8],
    request: &CheckRequest,
) -> Result<Option<Available>> {
    let current = Version::parse(&request.current)
        .ok_or_else(|| UpdateError::Parse(format!("current version {}", request.current)))?;
    let manifest = fetch_manifest(fetch, sources, key)?;
    let latest = Version::parse(&manifest.version)
        .ok_or_else(|| UpdateError::Parse(format!("version {}", manifest.version)))?;
    if latest <= current {
        return Ok(None);
    }
    let file = request
        .file
        .as_ref()
        .and_then(|name| manifest.files.get(name).cloned());
    Ok(Some(Available {
        version: latest.to_string(),
        notes_url: manifest.notes_url,
        notes: manifest.notes,
        file,
    }))
}

/// The first source whose manifest verifies and parses; otherwise the last source's error.
fn fetch_manifest(fetch: &dyn Fetch, sources: &[&str], key: &[u8]) -> Result<Manifest> {
    let mut last = UpdateError::Network("no update source".into());
    for source in sources {
        match fetch_one(fetch, source, key) {
            Ok(manifest) => return Ok(manifest),
            Err(error) => last = error,
        }
    }
    Err(last)
}

fn fetch_one(fetch: &dyn Fetch, source: &str, key: &[u8]) -> Result<Manifest> {
    let body = read_limited(fetch, source)?;
    let signature = read_limited(fetch, &format!("{source}.sig"))?;
    verify(key, &body, &signature)?;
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

pub fn verify(key: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message, signature)
        .map_err(|_| UpdateError::BadSignature)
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
    let mut last = UpdateError::Network("the update has no download URL".into());
    for url in &file.urls {
        match receive(fetch, url, file, &part, progress) {
            Ok(()) => {
                fs::rename(&part, &request.dest)?;
                return Ok(());
            }
            Err(error) => {
                let _ = fs::remove_file(&part);
                if let UpdateError::Io(_) = error {
                    return Err(error);
                }
                last = error;
            }
        }
    }
    Err(last)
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
    progress(DownloadProgress {
        downloaded: 0,
        total: file.size,
    });
    loop {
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
        progress(DownloadProgress {
            downloaded: done,
            total: file.size,
        });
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
            .with(&format!("{url}.sig"), key.sign(body).as_ref())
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
            key.public_key().as_ref(),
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
            let found = check_with(
                &fake,
                &["https://a/u"],
                key.public_key().as_ref(),
                &request(current),
            );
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
        let found = check_with(&fake, &["https://a/u"], key.public_key().as_ref(), &req).unwrap();
        assert_eq!(found.unwrap().file, None);
    }

    #[test]
    fn an_unsigned_or_foreign_manifest_is_refused() {
        let (key, other) = (keypair(), keypair());
        let body = manifest("9.9.9");
        let foreign = signed(Fake::default(), "https://a/u", &body, &other);
        let unsigned = Fake::default().with("https://a/u", body.clone());
        for fake in [foreign, unsigned] {
            let found = check_with(
                &fake,
                &["https://a/u"],
                key.public_key().as_ref(),
                &request("0.2.0"),
            );
            assert!(found.is_err());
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
            let found = check_with(
                &fake,
                &sources,
                key.public_key().as_ref(),
                &request("0.2.0"),
            );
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
            key.public_key().as_ref(),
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
            key.public_key().as_ref(),
            &request("0.2.0"),
        );
        assert!(matches!(found, Err(UpdateError::Network(_))));
    }

    #[test]
    fn the_shipped_key_is_hex_or_empty() {
        assert!(PUBLIC_KEY.is_empty() || from_hex(PUBLIC_KEY).is_some_and(|k| k.len() == 32));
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
        let mut last = None;
        download_with(&fake, &request, &mut |p| last = Some(p)).unwrap();
        assert_eq!(fs::read(&request.dest).unwrap(), body);
        assert_eq!(last.unwrap().downloaded, body.len() as u64);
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
            let signature = key.sign(&body);
            let mut changed = body.clone();
            changed[index.index(body.len())] ^= flip;
            prop_assert!(verify(key.public_key().as_ref(), &body, signature.as_ref()).is_ok());
            prop_assert!(verify(key.public_key().as_ref(), &changed, signature.as_ref()).is_err());
        }
    }
}
