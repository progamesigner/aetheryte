//! ZiPatch: Square Enix's patch format. Applying a file twice gives the same result as once,
//! because every operation fully determines the bytes it touches; resuming relies on that.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use flate2::bufread::DeflateDecoder;
use thiserror::Error;

const MAGIC: [u8; 12] = *b"\x91ZIPATCH\r\n\x1a\n";
const UNCOMPRESSED: u32 = 32_000;
static ZEROES: [u8; 64 * 1024] = [0; 64 * 1024];
/// RemoveAll keeps these; they are not part of the patched data.
const KEPT_SUFFIXES: [&str; 5] = [".var", "00000.bk2", "00001.bk2", "00002.bk2", "00003.bk2"];

#[derive(Debug, Error)]
pub enum ZiPatchError {
    #[error("not a ZiPatch file")]
    Magic,
    #[error("ZiPatch chunk at byte {offset}: {reason}")]
    Chunk { offset: u64, reason: String },
    #[error("ZiPatch file ends without an EOF_ chunk")]
    Truncated,
    #[error("ZiPatch writes outside the game folder: {0}")]
    UnsafePath(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

type Result<T> = std::result::Result<T, ZiPatchError>;

fn bad(reason: impl Into<String>) -> ZiPatchError {
    ZiPatchError::Chunk {
        offset: 0,
        reason: reason.into(),
    }
}

/// Checks every chunk's CRC, parses every operation, inflates every block and vets every path,
/// without writing anything. Run it before [`apply`] so a broken patch never half-applies.
pub fn validate(path: &Path, root: &Path) -> Result<()> {
    let mut guard = PathGuard::new(root);
    walk(path, |op| {
        match op {
            Op::Nothing => {}
            Op::RemoveAll(expansion) => {
                for folder in removable_folders(expansion) {
                    guard.check(&folder)?;
                }
            }
            Op::AddFile { file, blocks, .. } => {
                guard.check(&file)?;
                for block in blocks {
                    block.inflate(&mut io::sink())?;
                }
            }
            Op::Write { file, .. }
            | Op::EmptyBlocks { file, .. }
            | Op::DeleteFile(file)
            | Op::MakeDir(file)
            | Op::RemoveDir(file) => {
                guard.check(&file)?;
            }
        }
        Ok(true)
    })
}

/// Applies a patch into `root` (the `game` folder). Call [`validate`] first.
pub fn apply(path: &Path, root: &Path) -> Result<()> {
    apply_limited(path, root, usize::MAX)
}

/// Applies at most `limit` operations; lets tests interrupt a patch at any point.
fn apply_limited(path: &Path, root: &Path, limit: usize) -> Result<()> {
    let mut writer = Writer {
        guard: PathGuard::new(root),
        files: HashMap::new(),
    };
    let mut left = limit;
    walk(path, |op| {
        if left == 0 {
            return Ok(false);
        }
        left -= 1;
        writer.run(op)?;
        Ok(true)
    })?;
    for file in writer.files.into_values() {
        file.sync_all()?;
    }
    Ok(())
}

/// Reads chunks in order and hands each operation to `visit` until it returns `false` or EOF_.
fn walk(path: &Path, mut visit: impl FnMut(Op<'_>) -> Result<bool>) -> Result<()> {
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut magic = [0; 12];
    reader
        .read_exact(&mut magic)
        .map_err(|_| ZiPatchError::Magic)?;
    if magic != MAGIC {
        return Err(ZiPatchError::Magic);
    }
    let mut offset = MAGIC.len() as u64;
    let mut buffer = Vec::new();
    let mut platform = Platform::Win32;
    loop {
        let at = |error: ZiPatchError| match error {
            ZiPatchError::Chunk { reason, .. } => ZiPatchError::Chunk { offset, reason },
            other => other,
        };
        let mut head = [0; 8];
        if reader.read_exact(&mut head).is_err() {
            return Err(ZiPatchError::Truncated);
        }
        let size = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let next = offset + 12 + size as u64;
        if next > length {
            return Err(ZiPatchError::Truncated);
        }
        let kind: [u8; 4] = head[4..].try_into().unwrap();
        if size > buffer.len() {
            buffer.resize(size, 0);
        }
        let body = &mut buffer[..size];
        reader.read_exact(body)?;
        let mut crc = [0; 4];
        reader.read_exact(&mut crc)?;
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&kind);
        hasher.update(body);
        if hasher.finalize() != u32::from_be_bytes(crc) {
            return Err(at(bad("CRC32 mismatch")));
        }
        if &kind == b"EOF_" {
            return Ok(());
        }
        let op = parse(kind, body, &mut platform).map_err(at)?;
        if !visit(op).map_err(at)? {
            return Ok(());
        }
        offset = next;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Win32,
    Ps3,
    Ps4,
}

impl Platform {
    fn name(self) -> &'static str {
        match self {
            Self::Win32 => "win32",
            Self::Ps3 => "ps3",
            Self::Ps4 => "ps4",
        }
    }
}

#[derive(Debug)]
enum Op<'a> {
    Nothing,
    Write {
        file: PathBuf,
        offset: u64,
        data: &'a [u8],
        zeroes: u64,
    },
    EmptyBlocks {
        file: PathBuf,
        offset: u64,
        blocks: u32,
    },
    AddFile {
        file: PathBuf,
        offset: u64,
        blocks: Vec<Block<'a>>,
    },
    DeleteFile(PathBuf),
    MakeDir(PathBuf),
    RemoveDir(PathBuf),
    RemoveAll(u8),
}

#[derive(Debug)]
struct Block<'a> {
    data: &'a [u8],
    size: u64,
    compressed: bool,
}

impl Block<'_> {
    fn inflate(&self, out: &mut impl Write) -> Result<()> {
        if !self.compressed {
            out.write_all(self.data)?;
            return Ok(());
        }
        let mut decoder = DeflateDecoder::new(self.data).take(self.size + 1);
        let written = io::copy(&mut decoder, out).map_err(|e| bad(format!("deflate: {e}")))?;
        if written != self.size {
            return Err(bad("inflated block has the wrong size"));
        }
        Ok(())
    }
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| bad("field runs past the chunk"))?;
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn u32_le(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// Offsets and lengths inside .dat files count 128-byte blocks.
    fn blocks(&mut self) -> Result<u64> {
        Ok(u64::from(self.u32()?) << 7)
    }

    /// A sqpack file named by (main id, sub id, file id): `sqpack/<ffxiv|exN>/<main><sub>.<platform>.<kind>`.
    fn sqpack(&mut self, platform: Platform, index: bool) -> Result<PathBuf> {
        let main = self.u16()?;
        let sub = self.u16()?;
        let id = self.u32()?;
        let kind = match (index, id) {
            (true, 0) => "index".to_owned(),
            (true, n) => format!("index{n}"),
            (false, n) => format!("dat{n}"),
        };
        Ok(Path::new("sqpack")
            .join(expansion_folder((sub >> 8) as u8))
            .join(format!("{main:02x}{sub:04x}.{}.{kind}", platform.name())))
    }
}

fn expansion_folder(id: u8) -> String {
    if id == 0 {
        "ffxiv".into()
    } else {
        format!("ex{id}")
    }
}

fn removable_folders(expansion: u8) -> [PathBuf; 2] {
    let folder = expansion_folder(expansion);
    [
        Path::new("sqpack").join(&folder),
        Path::new("movie").join(&folder),
    ]
}

fn parse<'a>(kind: [u8; 4], body: &'a [u8], platform: &mut Platform) -> Result<Op<'a>> {
    let mut f = Fields(body);
    match &kind {
        b"FHDR" | b"APLY" | b"APFS" | b"XXXX" => Ok(Op::Nothing),
        b"ADIR" | b"DELD" => {
            let length = f.u32()? as usize;
            let path = relative_path(f.take(length)?)?;
            Ok(if &kind == b"ADIR" {
                Op::MakeDir(path)
            } else {
                Op::RemoveDir(path)
            })
        }
        b"SQPK" => {
            if f.u32()? as usize != body.len() {
                return Err(bad("SQPK length does not match its chunk"));
            }
            match f.u8()? {
                b'T' => {
                    f.take(3)?;
                    *platform = match f.u16()? {
                        0 => Platform::Win32,
                        1 => Platform::Ps3,
                        2 => Platform::Ps4,
                        other => return Err(bad(format!("unknown platform {other}"))),
                    };
                    Ok(Op::Nothing)
                }
                // Patch info and index bookkeeping change no files.
                b'X' | b'I' => Ok(Op::Nothing),
                b'A' => {
                    f.take(3)?;
                    let file = f.sqpack(*platform, false)?;
                    let offset = f.blocks()?;
                    let length = f.blocks()?;
                    let zeroes = f.blocks()?;
                    let data = f.take(usize::try_from(length).map_err(|_| bad("too large"))?)?;
                    Ok(Op::Write {
                        file,
                        offset,
                        data,
                        zeroes,
                    })
                }
                b'D' | b'E' => {
                    f.take(3)?;
                    let file = f.sqpack(*platform, false)?;
                    let offset = f.blocks()?;
                    let blocks = f.u32()?;
                    Ok(Op::EmptyBlocks {
                        file,
                        offset,
                        blocks,
                    })
                }
                b'H' => {
                    let index = match f.u8()? {
                        b'D' => false,
                        b'I' => true,
                        other => return Err(bad(format!("unknown header file {other}"))),
                    };
                    let offset = match f.u8()? {
                        b'V' => 0,
                        b'I' | b'D' => 1024,
                        other => return Err(bad(format!("unknown header kind {other}"))),
                    };
                    f.take(1)?;
                    let file = f.sqpack(*platform, index)?;
                    let data = f.take(1024)?;
                    Ok(Op::Write {
                        file,
                        offset,
                        data,
                        zeroes: 0,
                    })
                }
                b'F' => parse_file(f),
                other => Err(bad(format!("unknown SQPK command {:?}", other as char))),
            }
        }
        other => Err(bad(format!(
            "unknown chunk {:?}",
            String::from_utf8_lossy(other)
        ))),
    }
}

fn parse_file(mut f: Fields<'_>) -> Result<Op<'_>> {
    let operation = f.u8()?;
    f.take(2)?;
    let offset = f.u64()?;
    let _size = f.u64()?;
    let path_length = f.u32()? as usize;
    let expansion = f.u16()?;
    f.take(2)?;
    let raw = f.take(path_length)?;
    match operation {
        b'R' => Ok(Op::RemoveAll(
            u8::try_from(expansion).map_err(|_| bad("expansion id out of range"))?,
        )),
        b'A' => {
            let file = relative_path(raw)?;
            let mut blocks = Vec::new();
            while !f.0.is_empty() {
                let header = f.u32_le()? as usize;
                if header != 16 {
                    return Err(bad("file block header is not 16 bytes"));
                }
                f.take(4)?;
                let stored = f.u32_le()?;
                let size = f.u32_le()?;
                let compressed = stored != UNCOMPRESSED;
                let length = if compressed { stored } else { size } as usize;
                let data = f.take(length)?;
                // Blocks are padded to 128 bytes including their header.
                f.take(((length + header + 127) & !127) - header - length)?;
                blocks.push(Block {
                    data,
                    size: u64::from(size),
                    compressed,
                });
            }
            Ok(Op::AddFile {
                file,
                offset,
                blocks,
            })
        }
        b'D' => Ok(Op::DeleteFile(relative_path(raw)?)),
        b'M' => Ok(Op::MakeDir(relative_path(raw)?)),
        other => Err(bad(format!("unknown file operation {:?}", other as char))),
    }
}

/// Turns a patch path such as `/sqpack/ex1/x.dat` into a plain relative path, refusing anything
/// that could leave the folder or that Windows would treat specially.
fn relative_path(raw: &[u8]) -> Result<PathBuf> {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let text = std::str::from_utf8(&raw[..end]).map_err(|_| bad("path is not UTF-8"))?;
    let unsafe_path = || ZiPatchError::UnsafePath(text.to_owned());
    let mut path = PathBuf::new();
    for part in text.trim_start_matches(['/', '\\']).split(['/', '\\']) {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit());
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || reserved
            || part
                .chars()
                .any(|c| c.is_control() || matches!(c, ':' | '"' | '<' | '>' | '|' | '?' | '*'))
        {
            return Err(unsafe_path());
        }
        path.push(part);
    }
    if path.as_os_str().is_empty() {
        return Err(unsafe_path());
    }
    Ok(path)
}

/// Rejects symlinks (and Windows reparse points) on the way to every target.
struct PathGuard {
    root: PathBuf,
    checked: HashSet<PathBuf>,
}

impl PathGuard {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            checked: HashSet::new(),
        }
    }

    fn check(&mut self, relative: &Path) -> Result<PathBuf> {
        let mut path = self.root.clone();
        checked_directory(&path)?;
        for component in relative.components() {
            if !matches!(component, Component::Normal(_)) {
                return Err(ZiPatchError::UnsafePath(relative.display().to_string()));
            }
            path.push(component);
            // Folders are cached once seen; the last component may change during the patch.
            if !self.checked.contains(&path) && checked_directory(&path)? {
                self.checked.insert(path.clone());
            }
        }
        Ok(path)
    }
}

/// Reject links and report whether this component is an existing directory.
fn checked_directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(ZiPatchError::UnsafePath(path.display().to_string()));
                }
            }
            if meta.file_type().is_symlink() {
                return Err(ZiPatchError::UnsafePath(path.display().to_string()));
            }
            Ok(meta.is_dir())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

struct Writer {
    guard: PathGuard,
    files: HashMap<PathBuf, File>,
}

impl Writer {
    fn run(&mut self, op: Op<'_>) -> Result<()> {
        match op {
            Op::Nothing => {}
            Op::Write {
                file,
                offset,
                data,
                zeroes,
            } => {
                let out = self.open(&file, offset, false)?;
                out.write_all(data)?;
                write_zeroes(out, zeroes)?;
            }
            Op::EmptyBlocks {
                file,
                offset,
                blocks,
            } => {
                let out = self.open(&file, offset, false)?;
                write_zeroes(out, u64::from(blocks) << 7)?;
                out.seek(SeekFrom::Start(offset))?;
                // An empty-block header: header size 128, then the block count minus one at 12.
                let mut header = [0u8; 24];
                header[..4].copy_from_slice(&128u32.to_le_bytes());
                header[12..16].copy_from_slice(&blocks.wrapping_sub(1).to_le_bytes());
                out.write_all(&header)?;
            }
            Op::AddFile {
                file,
                offset,
                blocks,
            } => {
                let out = self.open(&file, offset, true)?;
                for block in &blocks {
                    block.inflate(out)?;
                }
            }
            Op::DeleteFile(file) => {
                let path = self.guard.check(&file)?;
                self.remove(&path)?;
            }
            Op::MakeDir(dir) => fs::create_dir_all(self.guard.check(&dir)?)?,
            Op::RemoveDir(dir) => {
                let path = self.guard.check(&dir)?;
                self.guard.checked.remove(&path);
                ignore_missing(fs::remove_dir(path))?;
            }
            Op::RemoveAll(expansion) => {
                for folder in removable_folders(expansion) {
                    let dir = self.guard.check(&folder)?;
                    let entries = match fs::read_dir(&dir) {
                        Ok(entries) => entries,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(error.into()),
                    };
                    for entry in entries {
                        let entry = entry?;
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if entry.file_type()?.is_file()
                            && !KEPT_SUFFIXES.iter().any(|s| name.ends_with(s))
                        {
                            self.remove(&entry.path())?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn open(&mut self, relative: &Path, offset: u64, add: bool) -> Result<&mut File> {
        let path = self.guard.check(relative)?;
        let file = match self.files.entry(path) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                if let Some(parent) = entry.key().parent() {
                    fs::create_dir_all(parent)?;
                }
                let file = OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(entry.key())?;
                entry.insert(file)
            }
        };
        // A file added from offset 0 replaces the old one entirely.
        if add && offset == 0 {
            file.set_len(0)?;
        }
        file.seek(SeekFrom::Start(offset))?;
        Ok(file)
    }

    fn remove(&mut self, path: &Path) -> Result<()> {
        self.files.remove(path);
        ignore_missing(fs::remove_file(path))
    }
}

fn ignore_missing(result: io::Result<()>) -> Result<()> {
    match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn write_zeroes(out: &mut File, mut length: u64) -> io::Result<()> {
    while length > 0 {
        let n = length.min(ZEROES.len() as u64) as usize;
        out.write_all(&ZEROES[..n])?;
        length -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    /// Builds ZiPatch files for tests; mirrors the layout `parse` reads.
    #[derive(Default)]
    pub(crate) struct Builder(Vec<u8>);

    impl Builder {
        pub(crate) fn new() -> Self {
            let mut builder = Self(MAGIC.to_vec());
            builder.chunk(b"FHDR", &[0; 8]);
            builder.sqpk(b'T', &[0, 0, 0, 0, 0]);
            builder
        }

        pub(crate) fn chunk(&mut self, kind: &[u8; 4], body: &[u8]) -> &mut Self {
            self.0.extend_from_slice(&(body.len() as u32).to_be_bytes());
            self.0.extend_from_slice(kind);
            self.0.extend_from_slice(body);
            let mut crc = crc32fast::Hasher::new();
            crc.update(kind);
            crc.update(body);
            self.0.extend_from_slice(&crc.finalize().to_be_bytes());
            self
        }

        fn sqpk(&mut self, command: u8, rest: &[u8]) -> &mut Self {
            let mut body = ((rest.len() + 5) as u32).to_be_bytes().to_vec();
            body.push(command);
            body.extend_from_slice(rest);
            self.chunk(b"SQPK", &body)
        }

        fn file_id(main: u16, sub: u16, id: u32) -> Vec<u8> {
            [
                &main.to_be_bytes()[..],
                &sub.to_be_bytes(),
                &id.to_be_bytes(),
            ]
            .concat()
        }

        /// SQPK A: `data` padded to 128 bytes at block `offset`, then `zeroes` empty blocks.
        pub(crate) fn add_data(
            &mut self,
            sub: u16,
            offset: u32,
            data: &[u8],
            zeroes: u32,
        ) -> &mut Self {
            let mut padded = data.to_vec();
            padded.resize(data.len().div_ceil(128) * 128, 0);
            let mut rest = vec![0; 3];
            rest.extend(Self::file_id(0x0a, sub, 0));
            rest.extend(offset.to_be_bytes());
            rest.extend(((padded.len() / 128) as u32).to_be_bytes());
            rest.extend(zeroes.to_be_bytes());
            rest.extend(padded);
            self.sqpk(b'A', &rest)
        }

        fn empty_blocks(&mut self, sub: u16, offset: u32, blocks: u32) -> &mut Self {
            let mut rest = vec![0; 3];
            rest.extend(Self::file_id(0x0a, sub, 0));
            rest.extend(offset.to_be_bytes());
            rest.extend(blocks.to_be_bytes());
            rest.extend([0; 4]);
            self.sqpk(b'D', &rest)
        }

        fn header(&mut self, index: bool, kind: u8, sub: u16, fill: u8) -> &mut Self {
            let mut rest = vec![if index { b'I' } else { b'D' }, kind, 0];
            rest.extend(Self::file_id(0x0a, sub, 0));
            rest.extend([fill; 1024]);
            self.sqpk(b'H', &rest)
        }

        fn file_op(
            &mut self,
            op: u8,
            offset: u64,
            path: &str,
            expansion: u16,
            blocks: &[u8],
        ) -> &mut Self {
            let mut rest = vec![op, 0, 0];
            rest.extend(offset.to_be_bytes());
            rest.extend(0u64.to_be_bytes());
            rest.extend(((path.len() + 1) as u32).to_be_bytes());
            rest.extend(expansion.to_be_bytes());
            rest.extend([0, 0]);
            rest.extend(path.as_bytes());
            rest.push(0);
            rest.extend(blocks);
            self.sqpk(b'F', &rest)
        }

        pub(crate) fn add_file(
            &mut self,
            path: &str,
            offset: u64,
            content: &[u8],
            compress: bool,
        ) -> &mut Self {
            let mut blocks = Vec::new();
            for piece in content.chunks(1000) {
                let (stored, data) = if compress {
                    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
                    encoder.write_all(piece).unwrap();
                    let data = encoder.finish().unwrap();
                    (data.len() as u32, data)
                } else {
                    (UNCOMPRESSED, piece.to_vec())
                };
                let start = blocks.len();
                blocks.extend(16u32.to_le_bytes());
                blocks.extend([0; 4]);
                blocks.extend(stored.to_le_bytes());
                blocks.extend((piece.len() as u32).to_le_bytes());
                blocks.extend(&data);
                blocks.resize(start + ((data.len() + 16 + 127) & !127), 0);
            }
            self.file_op(b'A', offset, path, 0, &blocks)
        }

        pub(crate) fn finish(&mut self) -> Vec<u8> {
            self.chunk(b"EOF_", &[]);
            std::mem::take(&mut self.0)
        }
    }

    pub(crate) fn snapshot(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let key = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if path.is_dir() {
                    out.insert(key, None);
                    stack.push(path);
                } else {
                    out.insert(key, Some(fs::read(&path).unwrap()));
                }
            }
        }
        out
    }

    fn write_patch(dir: &Path, bytes: &[u8]) -> PathBuf {
        let path = dir.join("test.patch");
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn applies_sqpack_writes_headers_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        let patch = Builder::new()
            .add_data(0x0100, 2, b"hello", 1)
            .header(true, b'V', 0x0100, 7)
            .header(false, b'D', 0x0000, 9)
            .empty_blocks(0x0100, 10, 2)
            .add_file("/movie/ex1/a.bk2", 0, &[5u8; 2500], true)
            .add_file("/boot.cfg", 0, b"plain", false)
            .finish();
        let file = write_patch(dir.path(), &patch);
        validate(&file, &root).unwrap();
        apply(&file, &root).unwrap();

        let dat = fs::read(root.join("sqpack/ex1/0a0100.win32.dat0")).unwrap();
        assert_eq!(&dat[256..261], b"hello");
        assert!(dat[261..512].iter().all(|&b| b == 0));
        assert_eq!(dat.len(), 10 * 128 + 2 * 128);
        assert_eq!(&dat[1280..1284], &128u32.to_le_bytes());
        assert_eq!(&dat[1292..1296], &1u32.to_le_bytes());
        let index = fs::read(root.join("sqpack/ex1/0a0100.win32.index")).unwrap();
        assert_eq!(index, vec![7; 1024]);
        let ffxiv = fs::read(root.join("sqpack/ffxiv/0a0000.win32.dat0")).unwrap();
        assert_eq!(ffxiv.len(), 2048);
        assert!(ffxiv[1024..].iter().all(|&b| b == 9));
        assert_eq!(
            fs::read(root.join("movie/ex1/a.bk2")).unwrap(),
            vec![5u8; 2500]
        );
        assert_eq!(fs::read(root.join("boot.cfg")).unwrap(), b"plain");
    }

    #[test]
    fn remove_all_keeps_var_and_intro_movies() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        for (path, keep) in [
            ("sqpack/ex1/0a0100.win32.dat0", false),
            ("sqpack/ex1/ex1.ver", false),
            ("sqpack/ex1/keep.var", true),
            ("movie/ex1/00001.bk2", true),
            ("movie/ex1/other.bk2", false),
            ("sqpack/ex2/untouched.dat0", true),
        ] {
            let full = root.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(&full, path).unwrap();
            let _ = keep;
        }
        let patch = Builder::new().file_op(b'R', 0, "", 1, &[]).finish();
        let file = write_patch(dir.path(), &patch);
        apply(&file, &root).unwrap();
        let left: Vec<_> = snapshot(&root)
            .into_iter()
            .filter(|(_, v)| v.is_some())
            .map(|(k, _)| k)
            .collect();
        assert_eq!(
            left,
            [
                "movie/ex1/00001.bk2",
                "sqpack/ex1/keep.var",
                "sqpack/ex2/untouched.dat0"
            ]
        );
    }

    #[test]
    fn compressed_blocks_must_inflate_to_exactly_the_declared_size() {
        let content = vec![7; 65_537];
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::none());
        encoder.write_all(&content).unwrap();
        let data = encoder.finish().unwrap();
        for size in [65_536, 65_537, 65_538] {
            let block = Block {
                data: &data,
                size,
                compressed: true,
            };
            let mut out = Vec::new();
            let result = block.inflate(&mut out);
            if size == content.len() as u64 {
                result.unwrap();
                assert_eq!(out, content);
            } else {
                assert!(matches!(result, Err(ZiPatchError::Chunk { .. })));
            }
        }
    }

    #[test]
    fn rejects_bad_crc_truncation_and_unsafe_paths_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        let good = Builder::new().add_data(0, 0, b"x", 0).finish();

        let mut flipped = good.clone();
        let at = flipped.len() - 20;
        flipped[at] ^= 1;
        let file = write_patch(dir.path(), &flipped);
        assert!(matches!(
            validate(&file, &root),
            Err(ZiPatchError::Chunk { .. })
        ));

        let file = write_patch(dir.path(), &good[..good.len() - 12]);
        assert!(matches!(
            validate(&file, &root),
            Err(ZiPatchError::Truncated)
        ));

        let file = write_patch(dir.path(), b"PK\x03\x04 not a patch");
        assert!(matches!(validate(&file, &root), Err(ZiPatchError::Magic)));

        for path in [
            "/../escape",
            "a/../../b",
            "C:/x",
            "/sqpack/CON",
            "a\\..\\b",
            "dir/nul.txt",
            "x/y.",
        ] {
            let patch = Builder::new()
                .add_file("/fine.txt", 0, b"ok", false)
                .file_op(b'D', 0, path, 0, &[])
                .finish();
            let file = write_patch(dir.path(), &patch);
            assert!(
                matches!(
                    validate(&file, &root),
                    Err(ZiPatchError::Chunk { .. } | ZiPatchError::UnsafePath(_))
                ),
                "{path}"
            );
        }
        assert!(!root.exists());
    }

    #[cfg(unix)]
    #[test]
    fn repeated_writes_recheck_the_open_file_for_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let relative = Path::new("data/file");
        let mut writer = Writer {
            guard: PathGuard::new(root),
            files: HashMap::new(),
        };
        writer.open(relative, 0, false).unwrap();
        fs::remove_file(root.join(relative)).unwrap();
        std::os::unix::fs::symlink(root.join("outside"), root.join(relative)).unwrap();
        assert!(matches!(
            writer.open(relative, 128, false),
            Err(ZiPatchError::UnsafePath(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_follow_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("sqpack")).unwrap();
        let patch = Builder::new().add_data(0, 0, b"x", 0).finish();
        let file = write_patch(dir.path(), &patch);
        assert!(matches!(
            validate(&file, &root),
            Err(ZiPatchError::UnsafePath(_))
        ));
        assert!(matches!(
            apply(&file, &root),
            Err(ZiPatchError::UnsafePath(_))
        ));
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }

    /// Real patches are not redistributable; point AETHERYTE_PATCH_DIR at downloaded ones.
    #[test]
    #[ignore = "needs AETHERYTE_PATCH_DIR with real .patch files"]
    fn validates_and_applies_real_patches() {
        let source = PathBuf::from(std::env::var_os("AETHERYTE_PATCH_DIR").unwrap());
        let mut names: Vec<_> = fs::read_dir(&source)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        for patch in names
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "patch"))
        {
            let root = tempfile::tempdir_in(crate::patch::tests::scratch()).unwrap();
            validate(patch, root.path()).unwrap();
            apply(patch, root.path()).unwrap();
            let exe = root.path().join("ffxiv_dx11.exe");
            if exe.exists() {
                // Inflated through SQPK F blocks: a valid PE image starts with MZ and has a PE header.
                let bytes = fs::read(&exe).unwrap();
                let pe = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
                assert!(bytes.starts_with(b"MZ") && &bytes[pe..pe + 4] == b"PE\0\0");
            }
            let files: Vec<_> = snapshot(root.path()).into_keys().collect();
            println!("{}: {}", patch.display(), files.join(" "));
        }
    }

    #[derive(Debug, Clone)]
    enum TestOp {
        Data(u16, u32, Vec<u8>, u32),
        Empty(u16, u32, u32),
        Header(bool, u16, u8),
        File(u8, u64, Vec<u8>, bool),
        Delete(u8),
        RemoveAll(u8),
        MakeDir(u8),
        RemoveDir(u8),
    }

    fn test_op() -> impl Strategy<Value = TestOp> {
        let sub = prop_oneof![Just(0u16), Just(0x0100), Just(0x0101)];
        prop_oneof![
            (
                sub.clone(),
                0u32..20,
                prop::collection::vec(any::<u8>(), 1..300),
                0u32..3
            )
                .prop_map(|(s, o, d, z)| TestOp::Data(s, o, d, z)),
            (sub.clone(), 0u32..20, 1u32..4).prop_map(|(s, o, b)| TestOp::Empty(s, o, b)),
            (any::<bool>(), sub, any::<u8>()).prop_map(|(i, s, f)| TestOp::Header(i, s, f)),
            (
                0u8..3,
                prop_oneof![Just(0u64), 0u64..3000],
                prop::collection::vec(any::<u8>(), 0..2500),
                any::<bool>()
            )
                .prop_map(|(n, o, d, c)| TestOp::File(n, o, d, c)),
            (0u8..3).prop_map(TestOp::Delete),
            (0u8..2).prop_map(TestOp::RemoveAll),
            (0u8..2).prop_map(TestOp::MakeDir),
            (0u8..2).prop_map(TestOp::RemoveDir),
        ]
    }

    fn build(ops: &[TestOp]) -> Vec<u8> {
        let mut builder = Builder::new();
        for op in ops {
            match op {
                TestOp::Data(s, o, d, z) => builder.add_data(*s, *o, d, *z),
                TestOp::Empty(s, o, b) => builder.empty_blocks(*s, *o, *b),
                TestOp::Header(i, s, f) => builder.header(*i, b'V', *s, *f),
                TestOp::File(n, o, d, c) => {
                    builder.add_file(&format!("/movie/ex1/f{n}.bk2"), *o, d, *c)
                }
                TestOp::Delete(n) => {
                    builder.file_op(b'D', 0, &format!("/movie/ex1/f{n}.bk2"), 0, &[])
                }
                TestOp::RemoveAll(e) => builder.file_op(b'R', 0, "", u16::from(*e), &[]),
                TestOp::MakeDir(n) => builder.chunk(b"ADIR", &dir_body(*n)),
                TestOp::RemoveDir(n) => builder.chunk(b"DELD", &dir_body(*n)),
            };
        }
        builder.finish()
    }

    fn dir_body(n: u8) -> Vec<u8> {
        let path = format!("extra/d{n}");
        [&(path.len() as u32).to_be_bytes()[..], path.as_bytes()].concat()
    }

    fn seed(root: &Path) {
        for (path, content) in [
            ("sqpack/ex1/0a0100.win32.dat0", vec![1u8; 4000]),
            ("sqpack/ffxiv/0a0000.win32.index", vec![2u8; 3000]),
            ("movie/ex1/f1.bk2", vec![3u8; 700]),
            ("movie/ex1/00000.bk2", vec![4u8; 10]),
        ] {
            let full = root.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, content).unwrap();
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn varying_chunk_sizes_write_exactly_the_declared_bytes(
            sizes in prop::collection::vec(1usize..64, 2..16),
        ) {
            let dir = tempfile::tempdir_in(crate::patch::tests::scratch()).unwrap();
            let mut patch = Builder::new();
            let mut expected = Vec::new();
            for (i, size) in sizes.into_iter().enumerate() {
                let data = vec![i as u8 + 1; size * 128];
                patch.add_data(0, (expected.len() / 128) as u32, &data, 0);
                expected.extend(data);
            }
            let file = write_patch(dir.path(), &patch.finish());
            validate(&file, dir.path()).unwrap();
            apply(&file, dir.path()).unwrap();
            prop_assert_eq!(fs::read(dir.path().join("sqpack/ffxiv/0a0000.win32.dat0")).unwrap(), expected);
        }

        /// The property resuming depends on: stopping after any operation and then applying the
        /// whole file again leaves exactly what one uninterrupted apply leaves.
        #[test]
        fn interrupted_then_reapplied_equals_clean_apply(
            ops in prop::collection::vec(test_op(), 1..25),
            cut in any::<prop::sample::Index>(),
        ) {
            let dir = tempfile::tempdir_in(crate::patch::tests::scratch()).unwrap();
            let patch = write_patch(dir.path(), &build(&ops));
            let clean = dir.path().join("clean");
            let resumed = dir.path().join("resumed");
            seed(&clean);
            seed(&resumed);
            validate(&patch, &clean).unwrap();
            apply(&patch, &clean).unwrap();
            apply_limited(&patch, &resumed, cut.index(ops.len() + 2)).unwrap();
            apply(&patch, &resumed).unwrap();
            prop_assert_eq!(snapshot(&clean), snapshot(&resumed));
        }
    }
}
