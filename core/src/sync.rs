//! Character-settings sync through a user-chosen folder of content-addressed snapshots.
//!
//! Store layout: flat files in the sync folder, `<profile>.object.<sha256>` for file contents
//! and `<profile>.snapshot.<id>.json` for snapshots, where `id` is the SHA-256 of the snapshot
//! JSON. Nothing is rewritten in place and no folder is ever created, because sync services
//! rename a folder that two machines create before seeing each other's (iCloud: `objects(1)`).
//! The remote head is every snapshot that no other snapshot names as a parent.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::text::Message;

/// Relative path (`/`-separated) to SHA-256 hex.
pub type Tree = BTreeMap<String, String>;

/// Machine-specific or bulky entries that stay local; matched case-insensitively.
const EXCLUDED_FILES: [&str; 2] = ["ffxiv.cfg", "ffxiv_boot.cfg"];
const EXCLUDED_TOP_DIRS: [&str; 1] = ["screenshots"];
/// Chat logs live in `log/` at the top and inside every character folder, and change every session.
const EXCLUDED_ANY_DIRS: [&str; 1] = ["log"];
const TEMP_SUFFIX: &str = ".aetheryte-tmp";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSpec {
    /// The profile's FFXIV `UserPath`.
    pub user_path: PathBuf,
    /// The sync folder; profiles share it and are told apart by file name prefix.
    pub store: PathBuf,
    pub profile: String,
    /// Local record of the snapshot `user_path` last matched.
    pub state_file: PathBuf,
    pub machine: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub parents: Vec<String>,
    pub machine: String,
    pub created_at: u64,
    pub files: Tree,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictFile {
    pub path: String,
    pub base: Option<String>,
    pub local: Option<String>,
    pub remote: Option<String>,
    pub change: Message,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SyncOutcome {
    UpToDate,
    /// Local changes wait for the next push.
    LocalAhead,
    Pulled {
        snapshot: String,
    },
    Pushed {
        snapshot: String,
    },
    Conflict {
        revision: String,
        files: Vec<ConflictFile>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Local,
    Remote,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("{action} {path}: {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    #[error("sync folder is incomplete or damaged: {0}")]
    Corrupt(String),
    #[error("unsafe path in snapshot: {0}")]
    UnsafePath(String),
    #[error("profile names may only use letters, digits, '-' and '_': {0}")]
    InvalidProfile(String),
    #[error("no choice for conflicting file {0}")]
    MissingChoice(String),
    #[error("the available choices omit a version of {0}")]
    HiddenVersion(String),
}

pub type Result<T> = std::result::Result<T, SyncError>;

#[derive(Debug, Default, Serialize, Deserialize)]
struct LocalState {
    base: Option<String>,
}

/// Before the game starts: bring remote changes into `user_path` when local is untouched.
pub fn pull(spec: &SyncSpec) -> Result<SyncOutcome> {
    sync(spec, Direction::Pull)
}

/// After the game exits: record local changes as a new snapshot on top of the remote head.
pub fn push(spec: &SyncSpec) -> Result<SyncOutcome> {
    sync(spec, Direction::Push)
}

enum Direction {
    Pull,
    Push,
}

fn sync(spec: &SyncSpec, direction: Direction) -> Result<SyncOutcome> {
    let ctx = Context::load(spec)?;
    if let Some((head, remote)) = &ctx.remote
        && (ctx.diverged || ctx.base_id.is_none() || *remote != ctx.base)
    {
        if ctx.local == *remote {
            save_state(spec, head)?;
            return Ok(SyncOutcome::UpToDate);
        }
        if matches!(direction, Direction::Pull) && !ctx.diverged && ctx.local == ctx.base {
            apply(spec, &ctx.store, &ctx.local, remote)?;
            save_state(spec, head)?;
            return Ok(SyncOutcome::Pulled {
                snapshot: head.clone(),
            });
        }
        return Ok(ctx.conflict(ctx.revision(spec)));
    }
    if ctx.local == ctx.base {
        return Ok(SyncOutcome::UpToDate);
    }
    match direction {
        Direction::Pull => Ok(SyncOutcome::LocalAhead),
        Direction::Push => ctx.store.commit(spec, ctx.heads, ctx.local),
    }
}

/// Apply choices only to the versions the player reviewed. A changed conflict needs a new choice.
pub fn resolve(
    spec: &SyncSpec,
    revision: &str,
    choices: &BTreeMap<String, Side>,
) -> Result<SyncOutcome> {
    let ctx = Context::load(spec)?;
    // A missing head cannot authorize deletions, but an empty snapshot can.
    let Some((head, remote)) = &ctx.remote else {
        return Err(SyncError::Corrupt(format!(
            "{}*.json",
            ctx.store.snapshot_prefix
        )));
    };
    if ctx.local == *remote {
        save_state(spec, head)?;
        return Ok(SyncOutcome::UpToDate);
    }
    let current = ctx.revision(spec);
    if current != revision {
        return Ok(ctx.conflict(current));
    }
    let mut merged = remote.clone();
    for path in differing(&ctx.local, remote) {
        match choices.get(path) {
            Some(Side::Remote) => {}
            Some(Side::Local) => match ctx.local.get(path) {
                Some(hash) => {
                    merged.insert(path.clone(), hash.clone());
                }
                None => {
                    merged.remove(path);
                }
            },
            None => return Err(SyncError::MissingChoice(path.clone())),
        }
    }
    apply(spec, &ctx.store, &ctx.local, &merged)?;
    ctx.store.commit(spec, ctx.heads, merged)
}

struct Context {
    store: Store,
    local: Tree,
    base_id: Option<String>,
    base: Tree,
    heads: Vec<String>,
    /// Heads hold different files, so only the user can merge them.
    diverged: bool,
    /// The newest head and its files.
    remote: Option<(String, Tree)>,
}

impl Context {
    fn load(spec: &SyncSpec) -> Result<Self> {
        allow_cloud_downloads();
        let store = Store::new(spec)?;
        // Read the base early, but report store and scan errors before state errors as before.
        let state = load_state(spec);
        let base_id = state.as_ref().ok().and_then(|s| s.base.as_deref());
        let (base, heads) = store.snapshots(base_id)?;
        let local = scan(&spec.user_path)?;
        let base_id = state?.base.filter(|_| base.is_some());
        let remote = heads.iter().max_by_key(|(id, s)| (s.created_at, *id));
        let mut diverged = false;
        if let Some((_, newest)) = remote {
            for head in heads.values().filter(|s| s.files != newest.files) {
                diverged = true;
                // Resolve records every head as a parent, so both choices must cover every version.
                for path in differing(&head.files, &newest.files) {
                    if head.files.get(path) != local.get(path) {
                        return Err(SyncError::HiddenVersion(path.clone()));
                    }
                }
            }
        }
        Ok(Self {
            store,
            local,
            base_id,
            base: base.unwrap_or_default(),
            remote: remote.map(|(id, s)| (id.clone(), s.files.clone())),
            heads: heads.into_keys().collect(),
            diverged,
        })
    }

    // Head IDs cover the immutable snapshots, including every parent a merge would consume.
    fn revision(&self, spec: &SyncSpec) -> String {
        let inputs = (&spec.profile, &self.base_id, &self.heads, &self.local);
        sha256_hex(&serde_json::to_vec(&inputs).expect("sync revision serializes"))
    }

    fn conflict(&self, revision: String) -> SyncOutcome {
        let empty = Tree::new();
        let remote = self.remote.as_ref().map_or(&empty, |(_, files)| files);
        let files = differing(&self.local, remote)
            .map(|path| {
                let base = self.base.get(path);
                let local = self.local.get(path);
                let remote = remote.get(path);
                let key = match (base, local, remote) {
                    (Some(_), None, _) => "sync.here_deleted",
                    (Some(_), _, None) => "sync.there_deleted",
                    _ if remote == base => "sync.here_changed",
                    _ if local == base => "sync.there_changed",
                    _ => "sync.both_changed",
                };
                ConflictFile {
                    path: path.clone(),
                    base: base.cloned(),
                    local: local.cloned(),
                    remote: remote.cloned(),
                    change: Message::key(key),
                }
            })
            .collect();
        SyncOutcome::Conflict { revision, files }
    }
}

/// iCloud leaves files it has not fetched as dataless; reading one fails with EDEADLK unless allowed.
#[cfg(target_os = "macos")]
fn allow_cloud_downloads() {
    const IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES: i32 = 3;
    const IOPOL_SCOPE_PROCESS: i32 = 0;
    const IOPOL_MATERIALIZE_DATALESS_FILES_ON: i32 = 2;
    unsafe extern "C" {
        fn setiopolicy_np(iotype: i32, scope: i32, policy: i32) -> i32;
    }
    // SAFETY: plain syscall wrapper that only changes this process's I/O policy.
    unsafe {
        setiopolicy_np(
            IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
            IOPOL_SCOPE_PROCESS,
            IOPOL_MATERIALIZE_DATALESS_FILES_ON,
        );
    }
}

#[cfg(not(target_os = "macos"))]
fn allow_cloud_downloads() {}

/// Walk the two sorted trees once, skipping equal entries.
fn differing<'a>(a: &'a Tree, b: &'a Tree) -> impl Iterator<Item = &'a String> {
    let mut a = a.iter().peekable();
    let mut b = b.iter().peekable();
    std::iter::from_fn(move || {
        loop {
            match (a.peek(), b.peek()) {
                (Some(&(left, x)), Some(&(right, y))) if left == right => {
                    a.next();
                    b.next();
                    if x != y {
                        return Some(left);
                    }
                }
                (Some((left, _)), Some((right, _))) if left > right => return Some(b.next()?.0),
                (Some(_), _) => return Some(a.next()?.0),
                (None, _) => return Some(b.next()?.0),
            }
        }
    })
}

/// Makes `user_path` match `target`; every needed object is verified before the first write.
fn apply(spec: &SyncSpec, store: &Store, local: &Tree, target: &Tree) -> Result<()> {
    let mut writes = Vec::new();
    for (path, hash) in target {
        check_path(path)?;
        if local.get(path) != Some(hash) {
            writes.push((path, store.get_object(hash)?));
        }
    }
    for (path, data) in writes {
        let file = spec.user_path.join(path);
        allow_writes_in_parent(&file)?;
        write_atomic(&file, &data)?;
    }
    for path in local.keys().filter(|p| !target.contains_key(*p)) {
        let file = spec.user_path.join(path);
        allow_writes_in_parent(&file)?;
        fs::remove_file(&file).map_err(io_err("remove", &file))?;
    }
    Ok(())
}

/// FFXIV marks character folders read-only, which Windows ignores but Wine maps to `r-x`.
#[cfg(unix)]
fn allow_writes_in_parent(file: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = file.parent().expect("file has a parent");
    let Ok(meta) = fs::metadata(dir) else {
        return Ok(());
    };
    let mut perms = meta.permissions();
    if perms.mode() & 0o200 == 0 {
        perms.set_mode(perms.mode() | 0o200);
        fs::set_permissions(dir, perms).map_err(io_err("unlock", dir))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn allow_writes_in_parent(_file: &Path) -> Result<()> {
    Ok(())
}

/// Hashes every synced file under `root`; a missing root is an empty tree.
pub fn scan(root: &Path) -> Result<Tree> {
    let mut tree = Tree::new();
    if root.exists() {
        scan_dir(root, "", &mut tree)?;
    }
    Ok(tree)
}

fn scan_dir(dir: &Path, prefix: &str, tree: &mut Tree) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(io_err("read", dir))? {
        let entry = entry.map_err(io_err("read", dir))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let kind = entry.file_type().map_err(io_err("read", &entry.path()))?;
        let lower = name.to_ascii_lowercase();
        if kind.is_dir() {
            let excluded = EXCLUDED_ANY_DIRS.contains(&lower.as_str())
                || (prefix.is_empty() && EXCLUDED_TOP_DIRS.contains(&lower.as_str()));
            if !excluded {
                scan_dir(&entry.path(), &format!("{prefix}{name}/"), tree)?;
            }
        } else if kind.is_file()
            && !lower.ends_with(TEMP_SUFFIX)
            && !(prefix.is_empty() && EXCLUDED_FILES.contains(&lower.as_str()))
        {
            tree.insert(format!("{prefix}{name}"), sha256_hex(&read(&entry.path())?));
        }
    }
    Ok(())
}

fn check_path(path: &str) -> Result<()> {
    let ok = !path.is_empty()
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..");
    if ok {
        Ok(())
    } else {
        Err(SyncError::UnsafePath(path.to_owned()))
    }
}

struct Store {
    root: PathBuf,
    snapshot_prefix: String,
    object_prefix: String,
}

impl Store {
    /// Names are `<profile>.<kind>.<hash>`; profiles cannot contain `.`, so prefixes never overlap.
    fn new(spec: &SyncSpec) -> Result<Self> {
        let p = &spec.profile;
        if p.is_empty()
            || !p
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        {
            return Err(SyncError::InvalidProfile(p.clone()));
        }
        Ok(Self {
            root: spec.store.clone(),
            snapshot_prefix: format!("{p}.snapshot."),
            object_prefix: format!("{p}.object."),
        })
    }

    /// Uploads local-only objects, then the snapshot, so a snapshot never precedes its data.
    fn commit(&self, spec: &SyncSpec, parents: Vec<String>, files: Tree) -> Result<SyncOutcome> {
        for (path, hash) in &files {
            let object = self.object_path(hash);
            if !object.is_file() {
                let data = read(&spec.user_path.join(path))?;
                if sha256_hex(&data) != *hash {
                    return Err(SyncError::Corrupt(format!("{path} changed while syncing")));
                }
                write_atomic(&object, &data)?;
            }
        }
        let snapshot = Snapshot {
            parents,
            machine: spec.machine.clone(),
            created_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            files,
        };
        let id = self.put_snapshot(&snapshot)?;
        save_state(spec, &id)?;
        Ok(SyncOutcome::Pushed { snapshot: id })
    }

    fn object_path(&self, hash: &str) -> PathBuf {
        self.root.join(format!("{}{hash}", self.object_prefix))
    }

    fn get_object(&self, hash: &str) -> Result<Vec<u8>> {
        if !is_hex64(hash) {
            return Err(SyncError::Corrupt(format!("bad object name {hash}")));
        }
        let path = self.object_path(hash);
        let data =
            fs::read(&path).map_err(|_| SyncError::Corrupt(format!("object {hash} is missing")))?;
        if sha256_hex(&data) != hash {
            return Err(SyncError::Corrupt(format!(
                "object {hash} does not match its hash"
            )));
        }
        Ok(data)
    }

    fn put_snapshot(&self, snapshot: &Snapshot) -> Result<String> {
        let json = serde_json::to_vec(snapshot).expect("snapshot serializes");
        let id = sha256_hex(&json);
        let name = format!("{}{id}.json", self.snapshot_prefix);
        write_atomic(&self.root.join(name), &json)?;
        Ok(id)
    }

    /// Ignores names a sync service invents (such as conflicted copies); rejects damaged ones.
    fn snapshots(
        &self,
        base_id: Option<&str>,
    ) -> Result<(Option<Tree>, BTreeMap<String, Snapshot>)> {
        let dir = &self.root;
        let mut heads = BTreeMap::new();
        let mut base = None;
        let mut referenced = BTreeSet::new();
        if !dir.exists() {
            return Ok((base, heads));
        }
        for entry in fs::read_dir(dir).map_err(io_err("read", dir))? {
            let entry = entry.map_err(io_err("read", dir))?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let id = name
                .strip_prefix(self.snapshot_prefix.as_str())
                .and_then(|rest| rest.strip_suffix(".json"))
                .filter(|id| is_hex64(id));
            let Some(id) = id else { continue };
            let json = read(&entry.path())?;
            if sha256_hex(&json) != id {
                return Err(SyncError::Corrupt(format!(
                    "snapshot {id} does not match its hash"
                )));
            }
            let mut snapshot: Snapshot = serde_json::from_slice(&json)
                .map_err(|e| SyncError::Corrupt(format!("snapshot {id}: {e}")))?;
            for path in snapshot.files.keys() {
                check_path(path)?;
            }
            if Some(id) == base_id {
                base = Some(snapshot.files.clone());
            }
            // A parent may appear before or after its child in read_dir.
            for parent in snapshot.parents.drain(..) {
                heads.remove(&parent);
                referenced.insert(parent);
            }
            if !referenced.contains(id) {
                heads.insert(id.to_owned(), snapshot);
            }
        }
        Ok((base, heads))
    }
}

fn load_state(spec: &SyncSpec) -> Result<LocalState> {
    match fs::read(&spec.state_file) {
        Ok(json) => Ok(serde_json::from_slice(&json).unwrap_or_default()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(LocalState::default()),
        Err(e) => Err(io_err("read", &spec.state_file)(e)),
    }
}

fn save_state(spec: &SyncSpec, base: &str) -> Result<()> {
    let state = LocalState {
        base: Some(base.to_owned()),
    };
    write_atomic(
        &spec.state_file,
        &serde_json::to_vec(&state).expect("state serializes"),
    )
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().expect("file has a parent");
    fs::create_dir_all(dir).map_err(io_err("create", dir))?;
    let mut name = path.file_name().expect("file has a name").to_os_string();
    name.push(TEMP_SUFFIX);
    let tmp = dir.join(name);
    let mut file = fs::File::create(&tmp).map_err(io_err("write", &tmp))?;
    file.write_all(data)
        .and_then(|()| file.sync_all())
        .map_err(io_err("write", &tmp))?;
    fs::rename(&tmp, path).map_err(io_err("replace", path))
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(io_err("read", path))
}

fn io_err(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> SyncError + use<> {
    let path = path.to_path_buf();
    move |source| SyncError::Io {
        action,
        path,
        source,
    }
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn sha256_hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(data) {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use tempfile::TempDir;

    /// fsync makes every write slow on network disks; tmpfs keeps the property tests fast.
    fn temp_dir() -> TempDir {
        let shm = Path::new("/dev/shm");
        if shm.is_dir() {
            TempDir::new_in(shm)
        } else {
            TempDir::new()
        }
        .unwrap()
    }

    /// One machine: its own UserPath and state file, sharing `store` with the others.
    struct Machine {
        _dir: TempDir,
        spec: SyncSpec,
    }

    impl Machine {
        fn new(store: &Path, name: &str) -> Self {
            let dir = temp_dir();
            let spec = SyncSpec {
                user_path: dir.path().join("ffxivConfig"),
                store: store.to_path_buf(),
                profile: "main".into(),
                state_file: dir.path().join("sync-state.json"),
                machine: name.into(),
            };
            fs::create_dir_all(&spec.user_path).unwrap();
            Self { _dir: dir, spec }
        }

        fn files(&self) -> BTreeMap<String, Vec<u8>> {
            scan(&self.spec.user_path)
                .unwrap()
                .into_keys()
                .map(|p| {
                    let data = fs::read(self.spec.user_path.join(&p)).unwrap();
                    (p, data)
                })
                .collect()
        }

        fn set(&self, files: &BTreeMap<String, Vec<u8>>) {
            for p in self.files().keys() {
                fs::remove_file(self.spec.user_path.join(p)).unwrap();
            }
            for (p, data) in files {
                let path = self.spec.user_path.join(p);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, data).unwrap();
            }
        }

        fn raw(&self, path: &str) -> Option<Vec<u8>> {
            fs::read(self.spec.user_path.join(path)).ok()
        }
    }

    fn files() -> impl Strategy<Value = BTreeMap<String, Vec<u8>>> {
        let path = prop::sample::select(vec![
            "MACROSYS.DAT",
            "FFXIV_CHR0040000001/HOTBAR.DAT",
            "FFXIV_CHR0040000001/MACRO.DAT",
            "FFXIV_CHR0040000001/KEYBIND.DAT",
            "FFXIV_CHR0040000002/ADDON.DAT",
        ]);
        prop::collection::btree_map(
            path.prop_map(String::from),
            prop::collection::vec(0u8..4, 0..6),
            0..5,
        )
    }

    fn setup() -> (TempDir, Machine, Machine) {
        let store = temp_dir();
        let a = Machine::new(store.path(), "a");
        let b = Machine::new(store.path(), "b");
        (store, a, b)
    }

    fn review(spec: &SyncSpec) -> String {
        let SyncOutcome::Conflict { revision, .. } = pull(spec).unwrap() else {
            panic!("expected a conflict");
        };
        revision
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn differences_are_sorted_unique_and_complete(
            local in prop::collection::btree_map("[a-z]{1,2}", "[0-2]", 0..64),
            remote in prop::collection::btree_map("[a-z]{1,2}", "[0-2]", 0..64),
        ) {
            let mut expected: Vec<_> = local.keys().chain(remote.keys())
                .filter(|path| local.get(*path) != remote.get(*path))
                .cloned().collect();
            expected.sort();
            expected.dedup();
            prop_assert_eq!(differing(&local, &remote).cloned().collect::<Vec<_>>(), expected);
        }

        #[test]
        fn push_then_pull_reproduces_bytes(first in files(), second in files()) {
            let (_store, a, b) = setup();
            fs::write(b.spec.user_path.join("FFXIV.cfg"), b"b's display settings").unwrap();
            a.set(&first);
            push(&a.spec).unwrap();
            pull(&b.spec).unwrap();
            prop_assert_eq!(b.files(), first);

            b.set(&second);
            push(&b.spec).unwrap();
            let settled = !matches!(pull(&a.spec).unwrap(), SyncOutcome::Conflict { .. });
            prop_assert!(settled);
            prop_assert_eq!(a.files(), second);
            prop_assert_eq!(b.raw("FFXIV.cfg").unwrap(), b"b's display settings".to_vec());
        }

        #[test]
        fn edits_on_both_sides_conflict(
            start in files(), mine in files(), theirs in files(),
            take_local in prop::collection::vec(any::<bool>(), 5),
        ) {
            prop_assume!(mine != start && theirs != start);
            let (_store, a, b) = setup();
            a.set(&start);
            push(&a.spec).unwrap();
            pull(&b.spec).unwrap();

            a.set(&theirs);
            push(&a.spec).unwrap();
            b.set(&mine);
            let pulled = pull(&b.spec).unwrap();
            let pushed = push(&b.spec).unwrap();
            prop_assert_eq!(b.files(), mine.clone());
            if mine == theirs {
                prop_assert_eq!(pulled, SyncOutcome::UpToDate);
                return Ok(());
            }
            let SyncOutcome::Conflict { revision, files } = pulled else {
                return Err(TestCaseError::fail("pull did not report a conflict"));
            };
            prop_assert_eq!(pushed, SyncOutcome::Conflict { revision: revision.clone(), files: files.clone() });

            for file in &files {
                let existed = start.contains_key(&file.path);
                let change = serde_json::to_value(file).unwrap();
                prop_assert_eq!(change["change"]["key"] == "sync.here_deleted",
                    existed && !mine.contains_key(&file.path));
                prop_assert_eq!(change["change"]["key"] == "sync.there_deleted",
                    existed && !theirs.contains_key(&file.path));
            }
            let choices: BTreeMap<String, Side> = files
                .iter()
                .zip(take_local.iter().cycle())
                .map(|(f, &l)| (f.path.clone(), if l { Side::Local } else { Side::Remote }))
                .collect();
            let mut expected = theirs.clone();
            for (path, side) in &choices {
                if *side == Side::Local {
                    match mine.get(path) {
                        Some(data) => expected.insert(path.clone(), data.clone()),
                        None => expected.remove(path),
                    };
                }
            }
            resolve(&b.spec, &revision, &choices).unwrap();
            prop_assert_eq!(b.files(), expected.clone());
            let settled = !matches!(pull(&a.spec).unwrap(), SyncOutcome::Conflict { .. });
            prop_assert!(settled);
            prop_assert_eq!(a.files(), expected);
            prop_assert_eq!(push(&a.spec).unwrap(), SyncOutcome::UpToDate);
        }
    }

    #[test]
    fn snapshot_and_object_ids_keep_their_lowercase_sha256_encoding() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_damaged_ancestor_blocks_an_unchanged_pull() {
        let (store, a, _) = setup();
        let file = a.spec.user_path.join("HOTBAR.DAT");
        fs::write(&file, b"original").unwrap();
        let SyncOutcome::Pushed { snapshot } = push(&a.spec).unwrap() else {
            panic!()
        };
        fs::write(&file, b"edited").unwrap();
        push(&a.spec).unwrap();
        let state = fs::read(&a.spec.state_file).unwrap();
        fs::write(
            store.path().join(format!("main.snapshot.{snapshot}.json")),
            b"{}",
        )
        .unwrap();
        assert!(matches!(pull(&a.spec), Err(SyncError::Corrupt(_))));
        assert_eq!(fs::read(file).unwrap(), b"edited");
        assert_eq!(fs::read(&a.spec.state_file).unwrap(), state);
    }

    #[test]
    fn a_diverged_head_blocks_fast_forward_even_when_the_base_is_a_head() {
        let (_store, a, _) = setup();
        fs::write(a.spec.user_path.join("HOTBAR.DAT"), b"base").unwrap();
        let SyncOutcome::Pushed { snapshot } = push(&a.spec).unwrap() else {
            panic!()
        };
        let store = Store::new(&a.spec).unwrap();
        let other = store
            .put_snapshot(&Snapshot {
                parents: vec![],
                machine: "other".into(),
                created_at: u64::MAX,
                files: Tree::new(),
            })
            .unwrap();
        let revision = review(&a.spec);
        assert_eq!(a.raw("HOTBAR.DAT").unwrap(), b"base");
        let choices = BTreeMap::from([("HOTBAR.DAT".into(), Side::Local)]);
        let SyncOutcome::Pushed { snapshot: merged } =
            resolve(&a.spec, &revision, &choices).unwrap()
        else {
            panic!()
        };
        let path = a.spec.store.join(format!("main.snapshot.{merged}.json"));
        let saved: Snapshot = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let mut parents = vec![snapshot, other];
        parents.sort();
        assert_eq!(saved.parents, parents);
        assert_eq!(pull(&a.spec).unwrap(), SyncOutcome::UpToDate);
    }

    #[test]
    fn a_head_with_an_unlisted_file_blocks_sync_before_any_write() {
        let (_store, a, _) = setup();
        let spec = &a.spec;
        let file = spec.user_path.join("MACROSYS.DAT");
        fs::write(&file, b"base").unwrap();
        push(spec).unwrap();
        let state = fs::read(&spec.state_file).unwrap();
        let store = Store::new(spec).unwrap();
        let mut files = scan(&spec.user_path).unwrap();
        files.insert("HOTBAR.DAT".into(), sha256_hex(b"base"));
        store
            .put_snapshot(&Snapshot {
                parents: vec![],
                machine: "other".into(),
                created_at: 0,
                files,
            })
            .unwrap();
        let heads = store.snapshots(None).unwrap().1;
        let blocked = |result| {
            assert!(matches!(result, Err(SyncError::HiddenVersion(path)) if path == "HOTBAR.DAT"));
        };
        blocked(pull(spec));
        fs::write(&file, b"edited").unwrap();
        blocked(push(spec));
        let choices = BTreeMap::from([("MACROSYS.DAT".into(), Side::Remote)]);
        blocked(resolve(spec, "previous", &choices));
        assert_eq!(fs::read(file).unwrap(), b"edited");
        assert_eq!(fs::read(&spec.state_file).unwrap(), state);
        assert_eq!(store.snapshots(None).unwrap().1, heads);
    }

    #[test]
    fn a_deletion_on_another_head_counts_as_a_version_of_a_listed_file() {
        let (_store, a, _) = setup();
        let file = a.spec.user_path.join("HOTBAR.DAT");
        fs::write(&file, b"base").unwrap();
        push(&a.spec).unwrap();
        fs::write(&file, b"edited").unwrap();
        Store::new(&a.spec)
            .unwrap()
            .put_snapshot(&Snapshot {
                parents: vec![],
                machine: "other".into(),
                created_at: 0,
                files: Tree::new(),
            })
            .unwrap();
        let choices = BTreeMap::from([("HOTBAR.DAT".into(), Side::Remote)]);
        assert!(matches!(
            resolve(&a.spec, "previous", &choices),
            Err(SyncError::HiddenVersion(path)) if path == "HOTBAR.DAT"
        ));
        assert_eq!(fs::read(file).unwrap(), b"edited");
    }

    #[test]
    fn damaged_object_leaves_local_files_untouched() {
        let (store, a, b) = setup();
        a.set(&BTreeMap::from([("MACROSYS.DAT".into(), b"new".to_vec())]));
        push(&a.spec).unwrap();
        let hash = sha256_hex(b"new");
        fs::write(store.path().join(format!("main.object.{hash}")), b"evil").unwrap();

        let err = pull(&b.spec).unwrap_err();
        assert!(matches!(err, SyncError::Corrupt(_)), "{err}");
        assert!(b.files().is_empty());
    }

    #[test]
    fn rejects_snapshot_paths_outside_user_path() {
        let (_store, _a, b) = setup();
        let snapshot = Snapshot {
            parents: vec![],
            machine: "evil".into(),
            created_at: 0,
            files: Tree::from([("../escape".into(), sha256_hex(b""))]),
        };
        Store::new(&b.spec)
            .unwrap()
            .put_snapshot(&snapshot)
            .unwrap();
        assert!(matches!(pull(&b.spec), Err(SyncError::UnsafePath(_))));
    }

    #[test]
    fn keeps_machine_files_and_ignores_sync_service_copies() {
        let (store, a, b) = setup();
        a.set(&BTreeMap::from([
            ("FFXIV.cfg".into(), b"a".to_vec()),
            ("screenshots/x.png".into(), b"png".to_vec()),
            ("FFXIV_CHR01/log/00000000.log".into(), b"chat".to_vec()),
            ("MACROSYS.DAT".into(), b"m".to_vec()),
        ]));
        let SyncOutcome::Pushed { snapshot } = push(&a.spec).unwrap() else {
            panic!()
        };
        for copy in [
            "main.snapshot.{id} (conflicted copy).json",
            "main.snapshot.{id} 2.json",
        ] {
            let name = format!("main.snapshot.{snapshot}.json");
            let copy = store.path().join(copy.replace("{id}", &snapshot));
            fs::copy(store.path().join(name), copy).unwrap();
        }

        pull(&b.spec).unwrap();
        assert_eq!(
            b.files(),
            BTreeMap::from([("MACROSYS.DAT".into(), b"m".to_vec())])
        );
        assert_eq!(b.raw("FFXIV.cfg"), None);
    }

    /// Two machines that first sync the same settings at once leave two heads with equal files.
    #[test]
    fn identical_concurrent_pushes_do_not_block_later_syncs() {
        let (store, a, b) = setup();
        let files = BTreeMap::from([("MACROSYS.DAT".into(), b"m".to_vec())]);
        a.set(&files);
        b.set(&files);
        let unseen = temp_dir();
        let mut b_alone = b.spec.clone();
        b_alone.store = unseen.path().to_path_buf();
        assert!(matches!(push(&a.spec).unwrap(), SyncOutcome::Pushed { .. }));
        assert!(matches!(
            push(&b_alone).unwrap(),
            SyncOutcome::Pushed { .. }
        ));
        for entry in fs::read_dir(unseen.path()).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), store.path().join(entry.file_name())).unwrap();
        }
        assert_eq!(pull(&a.spec).unwrap(), SyncOutcome::UpToDate);
        assert_eq!(pull(&b.spec).unwrap(), SyncOutcome::UpToDate);

        b.set(&BTreeMap::from([("MACROSYS.DAT".into(), b"b".to_vec())]));
        assert!(matches!(push(&b.spec).unwrap(), SyncOutcome::Pushed { .. }));
        assert!(matches!(pull(&a.spec).unwrap(), SyncOutcome::Pulled { .. }));
        assert_eq!(a.files(), b.files());

        a.set(&BTreeMap::from([("MACROSYS.DAT".into(), b"a".to_vec())]));
        assert!(matches!(push(&a.spec).unwrap(), SyncOutcome::Pushed { .. }));
        assert!(matches!(pull(&b.spec).unwrap(), SyncOutcome::Pulled { .. }));
        assert_eq!(a.files(), b.files());
    }

    /// FFXIV marks character folders read-only; Windows ignores that, Wine maps it to `r-x`.
    #[cfg(unix)]
    #[test]
    fn writes_into_folders_the_game_marked_read_only() {
        use std::os::unix::fs::PermissionsExt;
        let (_store, a, b) = setup();
        let files = BTreeMap::from([
            ("FFXIV_CHR01/HOTBAR.DAT".into(), b"h1".to_vec()),
            ("FFXIV_CHR01/MACRO.DAT".into(), b"m1".to_vec()),
        ]);
        a.set(&files);
        push(&a.spec).unwrap();
        pull(&b.spec).unwrap();
        let dir = b.spec.user_path.join("FFXIV_CHR01");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();

        a.set(&BTreeMap::from([
            ("FFXIV_CHR01/HOTBAR.DAT".into(), b"h2".to_vec()),
            ("FFXIV_CHR01/GEARSET.DAT".into(), b"g".to_vec()),
        ]));
        push(&a.spec).unwrap();
        let pulled = pull(&b.spec);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(pulled, Ok(SyncOutcome::Pulled { .. })),
            "{pulled:?}"
        );
        assert_eq!(b.files(), a.files());
    }

    /// Sync services rename a folder two machines create before they see each other's.
    #[test]
    fn store_holds_only_files_and_keeps_profiles_apart() {
        let (store, a, b) = setup();
        a.set(&BTreeMap::from([(
            "FFXIV_CHR01/HOTBAR.DAT".into(),
            b"h".to_vec(),
        )]));
        push(&a.spec).unwrap();
        for entry in fs::read_dir(store.path()).unwrap() {
            let entry = entry.unwrap();
            assert!(
                entry.file_type().unwrap().is_file(),
                "{:?}",
                entry.file_name()
            );
        }

        let mut alt = b.spec.clone();
        alt.profile = "alt".into();
        assert_eq!(pull(&alt).unwrap(), SyncOutcome::UpToDate);
        assert!(b.files().is_empty());
    }

    #[test]
    fn first_sync_with_existing_local_settings_asks_the_user() {
        let (_store, a, b) = setup();
        a.set(&BTreeMap::from([("MACROSYS.DAT".into(), b"a".to_vec())]));
        push(&a.spec).unwrap();
        b.set(&BTreeMap::from([("MACROSYS.DAT".into(), b"b".to_vec())]));
        assert!(matches!(
            pull(&b.spec).unwrap(),
            SyncOutcome::Conflict { .. }
        ));
        assert_eq!(b.raw("MACROSYS.DAT").unwrap(), b"b");
    }

    #[test]
    fn a_shared_deletion_becomes_the_base_before_another_computer_restores_the_file() {
        let (_store, a, b) = setup();
        let file = "HOTBAR.DAT";
        let remote = a.spec.user_path.join(file);
        fs::write(&remote, b"original").unwrap();
        push(&a.spec).unwrap();
        pull(&b.spec).unwrap();
        fs::remove_file(b.spec.user_path.join(file)).unwrap();
        fs::write(&remote, b"offered").unwrap();
        push(&a.spec).unwrap();
        let revision = review(&b.spec);
        fs::remove_file(&remote).unwrap();
        push(&a.spec).unwrap();
        let choices = BTreeMap::from([(file.into(), Side::Remote)]);
        let tmp = b
            .spec
            .state_file
            .with_file_name(format!("sync-state.json{TEMP_SUFFIX}"));
        fs::create_dir(&tmp).unwrap();
        assert!(matches!(
            resolve(&b.spec, &revision, &choices),
            Err(SyncError::Io { .. })
        ));
        fs::remove_dir(tmp).unwrap();
        assert_eq!(
            resolve(&b.spec, &revision, &choices).unwrap(),
            SyncOutcome::UpToDate
        );
        assert_eq!(
            load_state(&a.spec).unwrap().base,
            load_state(&b.spec).unwrap().base
        );
        fs::write(&remote, b"original").unwrap();
        push(&a.spec).unwrap();
        assert!(matches!(
            push(&b.spec).unwrap(),
            SyncOutcome::Conflict { .. }
        ));
        pull(&a.spec).unwrap();
        assert_eq!(a.raw(file).unwrap(), b"original");
    }

    #[test]
    fn a_new_parent_and_a_later_local_edit_each_require_another_review() {
        let (_store, a, b) = setup();
        let file = "HOTBAR.DAT";
        fs::write(a.spec.user_path.join(file), b"remote").unwrap();
        push(&a.spec).unwrap();
        fs::write(b.spec.user_path.join(file), b"local").unwrap();
        let first = review(&b.spec);
        let store = Store::new(&a.spec).unwrap();
        store
            .put_snapshot(&Snapshot {
                parents: vec![],
                machine: "another".into(),
                created_at: 0,
                files: scan(&a.spec.user_path).unwrap(),
            })
            .unwrap();
        let heads = store.snapshots(None).unwrap().1;
        let choices = BTreeMap::from([(file.into(), Side::Remote)]);
        let resolve_again = |revision: &str| {
            let result = resolve(&b.spec, revision, &choices).unwrap();
            assert_eq!(result, pull(&b.spec).unwrap());
            assert!(!b.spec.state_file.exists());
            assert_eq!(store.snapshots(None).unwrap().1, heads);
            let SyncOutcome::Conflict { revision, .. } = result else {
                panic!()
            };
            revision
        };
        let second = resolve_again(&first);
        assert_ne!(first, second);
        fs::write(b.spec.user_path.join(file), b"later").unwrap();
        let third = resolve_again(&second);
        assert_ne!(second, third);
        assert_eq!(resolve_again(&first), third);
        assert_eq!(b.raw(file).unwrap(), b"later");
        resolve(&b.spec, &third, &choices).unwrap();
        assert_eq!(b.raw(file).unwrap(), b"remote");
    }

    #[test]
    fn losing_the_store_during_a_conflict_preserves_local_files_and_state() {
        let root = temp_dir();
        let live = root.path().join("live");
        let offline = root.path().join("offline");
        let a = Machine::new(&live, "a");
        let b = Machine::new(&live, "b");
        let writer = &a.spec;
        let reader = &b.spec;
        let file = "HOTBAR.DAT";
        fs::write(writer.user_path.join(file), b"base").unwrap();
        push(writer).unwrap();
        pull(reader).unwrap();
        let state = fs::read(&reader.state_file).unwrap();
        fs::write(writer.user_path.join(file), b"remote").unwrap();
        push(writer).unwrap();
        fs::write(reader.user_path.join(file), b"local").unwrap();
        let revision = review(reader);

        let choices = BTreeMap::from([(file.into(), Side::Remote)]);
        fs::rename(&live, &offline).unwrap();
        let result = resolve(reader, &revision, &choices);
        assert_eq!(b.raw(file), Some(b"local".to_vec()));
        assert!(matches!(result, Err(SyncError::Corrupt(_))));
        assert_eq!(fs::read(&reader.state_file).unwrap(), state);
        assert!(!live.exists());

        fs::rename(offline, live).unwrap();
        resolve(reader, &revision, &choices).unwrap();
        assert_eq!(b.raw(file).unwrap(), b"remote");
    }

    #[test]
    fn choosing_an_empty_remote_snapshot_still_deletes_the_local_file() {
        let (_store, a, b) = setup();
        let file = "HOTBAR.DAT";
        fs::write(a.spec.user_path.join(file), b"base").unwrap();
        push(&a.spec).unwrap();
        pull(&b.spec).unwrap();
        fs::remove_file(a.spec.user_path.join(file)).unwrap();
        push(&a.spec).unwrap();
        fs::write(b.spec.user_path.join(file), b"edited").unwrap();
        let revision = review(&b.spec);
        resolve(
            &b.spec,
            &revision,
            &BTreeMap::from([(file.into(), Side::Remote)]),
        )
        .unwrap();
        assert_eq!(b.raw(file), None);
        assert_eq!(pull(&b.spec).unwrap(), SyncOutcome::UpToDate);
    }

    #[test]
    fn resolve_requires_every_conflicting_file() {
        let (_store, a, b) = setup();
        a.set(&BTreeMap::from([("MACROSYS.DAT".into(), b"a".to_vec())]));
        push(&a.spec).unwrap();
        b.set(&BTreeMap::from([("MACROSYS.DAT".into(), b"b".to_vec())]));
        assert!(matches!(
            resolve(&b.spec, &review(&b.spec), &BTreeMap::new()),
            Err(SyncError::MissingChoice(_))
        ));
    }
}
