//! Resumable patch downloads. The `.part` file only ever holds whole verified hash blocks plus
//! the block being written, so an interruption costs at most one block.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use sha1::{Digest, Sha1};

use super::{Endpoints, PatchError, PatchFile};

const ATTEMPTS: u32 = 4;
const BUFFER: usize = 256 * 1024;

pub(super) fn client(endpoints: &Endpoints) -> Result<Client, PatchError> {
    let (host, port) = (endpoints.download_host.clone(), endpoints.download_port);
    Client::builder()
        .https_only(endpoints.https)
        .connect_timeout(Duration::from_secs(30))
        // The blocking client applies this to every read, so it only fires on a stalled transfer.
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.host_str() == Some(host.as_str())
                && url.port() == port
            {
                attempt.follow()
            } else {
                attempt.error("patch download redirected off the patch host")
            }
        }))
        .build()
        .map_err(|e| PatchError::Network(e.to_string()))
}

/// Something that streams bytes of a patch from a given offset; HTTP in production.
pub(super) trait Source {
    /// Returns the bytes from `from` to the end, and whether the source honoured `from`.
    fn open(&self, patch: &PatchFile, from: u64) -> Result<(Box<dyn Read + '_>, bool), PatchError>;
}

impl Source for Client {
    fn open(&self, patch: &PatchFile, from: u64) -> Result<(Box<dyn Read + '_>, bool), PatchError> {
        let mut request = self.get(&patch.url);
        if from > 0 {
            request = request.header(RANGE, format!("bytes={from}-"));
        }
        let response = request
            .send()
            .and_then(Response::error_for_status)
            .map_err(|e| PatchError::Network(e.to_string()))?;
        let resumed = response.status() == StatusCode::PARTIAL_CONTENT;
        let start = if resumed { from } else { 0 };
        let range_ok = !resumed
            || header(&response, CONTENT_RANGE.as_str())
                .is_some_and(|v| v.starts_with(&format!("bytes {from}-")));
        let length_ok = header(&response, CONTENT_LENGTH.as_str())
            .and_then(|v| v.parse::<u64>().ok())
            .is_none_or(|n| n == patch.size - start);
        if !range_ok || !length_ok {
            return Err(PatchError::Network(format!(
                "{} answered with an unexpected length",
                patch.name
            )));
        }
        Ok((Box::new(response), resumed))
    }
}

fn header(response: &Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)?
        .to_str()
        .ok()
        .map(str::to_owned)
}

pub(super) fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// Downloads `patch` to `dest`, resuming a previous `.part`; `dest` exists only once verified.
pub(super) fn fetch(
    source: &dyn Source,
    patch: &PatchFile,
    dest: &Path,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), PatchError> {
    if dest.is_file() {
        if verified_prefix(dest, patch)? == patch.size {
            progress(patch.size);
            return Ok(());
        }
        fs::remove_file(dest)?;
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let part = part_path(dest);
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&part)?;
    let mut done = verified_prefix(&part, patch)?;
    file.set_len(done)?;
    progress(done);

    let mut last_error = None;
    for _ in 0..ATTEMPTS {
        if stop.load(Ordering::Relaxed) {
            return Err(PatchError::Cancelled);
        }
        match receive(source, patch, &mut file, &mut done, stop, progress) {
            Ok(()) => {
                file.sync_all()?;
                drop(file);
                fs::rename(&part, dest)?;
                return Ok(());
            }
            Err(error @ (PatchError::Cancelled | PatchError::Io(_))) => return Err(error),
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    Err(last_error.unwrap_or(PatchError::Cancelled))
}

/// Streams the rest of the file, checking each block as it completes. On any failure `done`
/// and the file fall back to the end of the last verified block.
fn receive(
    source: &dyn Source,
    patch: &PatchFile,
    file: &mut File,
    done: &mut u64,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), PatchError> {
    // A crash can leave every block verified but the .part file still awaiting rename.
    if *done == patch.size && !patch.hashes.is_empty() {
        return Ok(());
    }
    let (mut reader, resumed) = source.open(patch, *done)?;
    if !resumed && *done > 0 {
        // The server ignored the range: start over rather than splice mismatched bytes.
        *done = 0;
        file.set_len(0)?;
    }
    file.seek(SeekFrom::Start(*done))?;
    let block_size = if patch.hashes.is_empty() {
        patch.size.max(1)
    } else {
        patch.block_size
    };
    let mut block_start = *done;
    let mut hasher = Sha1::new();
    let mut position = *done;
    let mut buffer = vec![0u8; BUFFER];
    let mut reported = position;
    let rollback = |file: &mut File, done: &mut u64, to: u64| -> io::Result<()> {
        *done = to;
        file.set_len(to)
    };
    while position < patch.size {
        if stop.load(Ordering::Relaxed) {
            rollback(file, done, block_start)?;
            return Err(PatchError::Cancelled);
        }
        let block_end = (block_start + block_size).min(patch.size);
        let want = ((block_end - position) as usize).min(BUFFER);
        let n = match reader.read(&mut buffer[..want]) {
            Ok(0) => {
                rollback(file, done, block_start)?;
                return Err(PatchError::Network(format!("{} ended early", patch.name)));
            }
            Ok(n) => n,
            Err(error) => {
                rollback(file, done, block_start)?;
                return Err(PatchError::Network(error.to_string()));
            }
        };
        file.write_all(&buffer[..n])?;
        hasher.update(&buffer[..n]);
        position += n as u64;
        if position == block_end {
            let index = (block_start / block_size) as usize;
            let digest = hasher.finalize_reset();
            if let Some(expected) = patch.hashes.get(index)
                && crate::auth::to_hex(digest) != *expected
            {
                rollback(file, done, block_start)?;
                return Err(PatchError::Checksum {
                    file: patch.name.clone(),
                    block: index,
                });
            }
            block_start = block_end;
            *done = block_end;
        }
        if position - reported >= 1 << 20 || position == patch.size {
            reported = position;
            progress(position);
        }
    }
    // A source that keeps sending past the advertised size is not the file we were promised.
    if reader.read(&mut buffer[..1])? != 0 {
        rollback(file, done, 0)?;
        return Err(PatchError::Network(format!(
            "{} is longer than listed",
            patch.name
        )));
    }
    Ok(())
}

/// Length of the leading run of whole blocks that match their hashes. Without hashes the
/// existing bytes are trusted; ZiPatch's own chunk CRCs still catch damage before applying.
pub(super) fn verified_prefix(path: &Path, patch: &PatchFile) -> Result<u64, PatchError> {
    let length = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    if length > patch.size {
        return Ok(0);
    }
    if patch.hashes.is_empty() {
        return Ok(length);
    }
    let mut reader = BufReader::with_capacity(BUFFER, File::open(path)?);
    let mut buffer = vec![0u8; BUFFER];
    let mut verified = 0;
    for expected in &patch.hashes {
        let end = (verified + patch.block_size).min(patch.size);
        if end > length {
            break;
        }
        let mut hasher = Sha1::new();
        let mut left = end - verified;
        while left > 0 {
            let n = (left as usize).min(BUFFER);
            reader.read_exact(&mut buffer[..n])?;
            hasher.update(&buffer[..n]);
            left -= n as u64;
        }
        if crate::auth::to_hex(hasher.finalize()) != *expected {
            break;
        }
        verified = end;
    }
    Ok(verified)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::patch::version::Repository;
    use std::cell::RefCell;

    pub(crate) fn patch_for(content: &[u8], block_size: u64) -> PatchFile {
        PatchFile {
            repository: Repository::Game,
            version: "2026.11.05.0000.0000".parse().unwrap(),
            name: "D2026.11.05.0000.0000.patch".into(),
            url: "https://patch-dl.ffxiv.com.tw/game/x/D2026.11.05.0000.0000.patch".into(),
            size: content.len() as u64,
            installed_size: content.len() as u64,
            block_size,
            hashes: content
                .chunks(block_size as usize)
                .map(|block| crate::auth::to_hex(Sha1::digest(block)))
                .collect(),
        }
    }

    /// One attempt: bytes sent before the connection drops, byte to corrupt, honour the range.
    type Step = (Option<usize>, Option<usize>, bool);

    /// Serves `content`, failing or corrupting according to a script; records each `from`.
    struct Script {
        content: Vec<u8>,
        plan: RefCell<Vec<Step>>,
        requests: RefCell<Vec<u64>>,
    }

    impl Script {
        fn new(content: Vec<u8>, plan: Vec<Step>) -> Self {
            Self {
                content,
                plan: RefCell::new(plan),
                requests: RefCell::new(Vec::new()),
            }
        }
    }

    impl Source for Script {
        fn open(&self, _: &PatchFile, from: u64) -> Result<(Box<dyn Read + '_>, bool), PatchError> {
            self.requests.borrow_mut().push(from);
            let (cut, corrupt, honour) = {
                let mut plan = self.plan.borrow_mut();
                if plan.is_empty() {
                    (None, None, true)
                } else {
                    plan.remove(0)
                }
            };
            let start = if honour { from as usize } else { 0 };
            let mut bytes = self.content[start..].to_vec();
            if let Some(at) = corrupt {
                bytes[at] ^= 0xff;
            }
            if let Some(cut) = cut {
                bytes.truncate(cut);
                return Ok((Box::new(io::Cursor::new(bytes).chain(Failing)), honour));
            }
            Ok((Box::new(io::Cursor::new(bytes)), honour))
        }
    }

    struct Failing;
    impl Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::ConnectionReset, "dropped"))
        }
    }

    fn content(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 % 251) as u8).collect()
    }

    #[test]
    fn resumes_after_a_drop_from_the_last_verified_block() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(10_000);
        let patch = patch_for(&data, 1_000);
        let source = Script::new(data.clone(), vec![(Some(3_500), None, true)]);
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert_eq!(*source.requests.borrow(), [0, 3_000]);
        assert!(!part_path(&dest).exists());
    }

    #[test]
    fn refetches_only_the_corrupt_block() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(10_000);
        let patch = patch_for(&data, 1_000);
        let source = Script::new(data.clone(), vec![(None, Some(4_321), true)]);
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert_eq!(*source.requests.borrow(), [0, 4_000]);
    }

    #[test]
    fn continues_a_part_file_left_by_a_previous_run() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(10_000);
        let patch = patch_for(&data, 1_000);
        // Two good blocks, then half a block of garbage from a crash.
        let mut leftover = data[..2_000].to_vec();
        leftover.extend([0u8; 500]);
        fs::write(part_path(&dest), leftover).unwrap();
        let source = Script::new(data.clone(), vec![]);
        let mut seen = Vec::new();
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |n| {
            seen.push(n)
        })
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert_eq!(*source.requests.borrow(), [2_000]);
        assert_eq!(seen.first(), Some(&2_000));
        assert_eq!(seen.last(), Some(&10_000));
    }

    #[test]
    fn recovers_a_verified_part_after_a_crash_before_rename() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(2_500);
        let patch = patch_for(&data, 1_000);
        fs::write(part_path(&dest), &data).unwrap();
        // The fake server ignores a range starting at EOF and resends the whole file.
        let source = Script::new(data.clone(), vec![(None, None, false)]);
        let mut seen = Vec::new();
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |n| {
            seen.push(n)
        })
        .unwrap();
        assert!(source.requests.borrow().is_empty());
        assert_eq!(seen, [patch.size]);
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert!(!part_path(&dest).exists());
    }

    #[test]
    fn repairs_a_full_length_part_with_a_corrupt_final_block() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(2_500);
        let patch = patch_for(&data, 1_000);
        let mut broken = data.clone();
        broken[2_400] ^= 1;
        fs::write(part_path(&dest), broken).unwrap();
        let source = Script::new(data.clone(), vec![]);
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(*source.requests.borrow(), [2_000]);
        assert_eq!(fs::read(&dest).unwrap(), data);
    }

    #[test]
    fn starts_over_when_the_server_ignores_the_range() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(5_000);
        let patch = patch_for(&data, 1_000);
        fs::write(part_path(&dest), &data[..3_000]).unwrap();
        let source = Script::new(data.clone(), vec![(None, None, false)]);
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), data);
    }

    #[test]
    fn gives_up_after_repeated_corruption_and_keeps_good_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(5_000);
        let patch = patch_for(&data, 1_000);
        let bad = (None, Some(0), true);
        let source = Script::new(data.clone(), vec![(None, Some(2_500), true), bad, bad, bad]);
        let error =
            fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |_| {}).unwrap_err();
        assert!(matches!(error, PatchError::Checksum { block: 2, .. }));
        assert!(!dest.exists());
        assert_eq!(fs::metadata(part_path(&dest)).unwrap().len(), 2_000);
    }

    #[test]
    fn accepts_a_complete_download_and_replaces_a_bad_one() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(2_500);
        let patch = patch_for(&data, 1_000);
        fs::write(&dest, &data).unwrap();
        let source = Script::new(data.clone(), vec![]);
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert!(source.requests.borrow().is_empty());

        let mut broken = data.clone();
        broken[2_400] ^= 1;
        fs::write(&dest, &broken).unwrap();
        fetch(&source, &patch, &dest, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), data);
        assert_eq!(*source.requests.borrow(), [0]);
    }

    #[test]
    fn stops_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("p.patch");
        let data = content(2_000);
        let patch = patch_for(&data, 1_000);
        let source = Script::new(data, vec![]);
        let error = fetch(&source, &patch, &dest, &AtomicBool::new(true), &mut |_| {}).unwrap_err();
        assert!(matches!(error, PatchError::Cancelled));
    }
}
