//! Estimates the disk space a batch needs, so a short disk fails before the first download.

use std::fs;
use std::io;
use std::path::Path;

use super::download::part_path;
use super::version::Repository;
use super::{CACHE_DIR, LOOKAHEAD, PatchFile};

/// Room left over for logs, temporary files and estimate error: 1 GiB plus 5%.
fn margin(bytes: u64) -> u64 {
    (1 << 30) + bytes / 20
}

/// Bytes the batch may still add to the volume: the worst `LOOKAHEAD` cached patches at once
/// (each is deleted once applied), plus how much each repository grows, plus a margin.
pub(super) fn needed(game_dir: &Path, patches: &[PatchFile]) -> io::Result<u64> {
    let cache = game_dir.join(CACHE_DIR);
    let remaining: Vec<u64> = patches
        .iter()
        .map(|patch| {
            let dest = cache.join(patch.repository.to_string()).join(&patch.name);
            let have = [dest.clone(), part_path(&dest)]
                .iter()
                .filter_map(|path| fs::metadata(path).ok())
                .map(|meta| meta.len())
                .max()
                .unwrap_or(0);
            patch.size.saturating_sub(have)
        })
        .collect();
    let downloads = remaining
        .windows(LOOKAHEAD.min(remaining.len()).max(1))
        .map(|window| window.iter().sum())
        .max()
        .unwrap_or(0);

    let mut growth = 0;
    for (repository, target) in targets(patches) {
        growth += target.saturating_sub(repository_size(&game_dir.join("game"), repository)?);
    }
    let total = downloads + growth;
    Ok(total + margin(total))
}

/// The size the listed patches give the repositories they touch, all together.
pub(super) fn installed_size(patches: &[PatchFile]) -> u64 {
    targets(patches).into_iter().map(|(_, size)| size).sum()
}

/// Each repository's largest listed size: the list gives its whole size after every patch.
fn targets(patches: &[PatchFile]) -> Vec<(Repository, u64)> {
    let mut targets: Vec<(Repository, u64)> = Vec::new();
    for patch in patches {
        match targets.iter_mut().find(|(r, _)| *r == patch.repository) {
            Some((_, size)) => *size = (*size).max(patch.installed_size),
            None => targets.push((patch.repository, patch.installed_size)),
        }
    }
    targets
}

/// Bytes on disk of a repository: `sqpack/exN` and `movie/exN` for an expansion, the rest of
/// `game/` for the base game.
fn repository_size(root: &Path, repository: Repository) -> io::Result<u64> {
    match repository {
        Repository::Expansion(_) => {
            let name = repository.to_string();
            Ok(tree_size(&root.join("sqpack").join(&name), &|_| false)?
                + tree_size(&root.join("movie").join(&name), &|_| false)?)
        }
        Repository::Game => {
            let expansion = |path: &Path| {
                let parent = path.parent().and_then(Path::file_name);
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                matches!(parent.and_then(|p| p.to_str()), Some("sqpack" | "movie"))
                    && name
                        .strip_prefix("ex")
                        .is_some_and(|n| n.parse::<u8>().is_ok())
            };
            tree_size(root, &expansion)
        }
    }
}

/// Sums file sizes below `dir` without following links; a missing folder counts as empty.
fn tree_size(dir: &Path, skip: &dyn Fn(&Path) -> bool) -> io::Result<u64> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let mut total = 0;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            if !skip(&path) {
                total += tree_size(&path, skip)?;
            }
        } else if meta.is_file() {
            total += meta.len();
        }
    }
    Ok(total)
}

/// Bytes the current user may still write on the volume that holds `path`.
#[cfg(unix)]
pub(super) fn free(path: &Path) -> io::Result<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is NUL-terminated and `stat` is only read after statvfs succeeds.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs returned 0, so it filled `stat`.
    let stat = unsafe { stat.assume_init() };
    #[allow(clippy::unnecessary_cast)] // The field types differ between Unix targets.
    Ok(stat.f_bavail as u64 * stat.f_frsize as u64)
}

/// Bytes the current user may still write on the volume that holds `path`.
#[cfg(windows)]
pub(super) fn free(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated; the null total and free pointers are optional outputs.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(available)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::download::tests::patch_for;

    fn patch(repository: Repository, version: &str, size: u64, installed: u64) -> PatchFile {
        let mut file = patch_for(&[], 1);
        file.repository = repository;
        file.version = version.parse().unwrap();
        file.name = format!("D{version}.patch");
        file.size = size;
        file.installed_size = installed;
        file
    }

    #[test]
    fn counts_two_cached_downloads_and_each_repository_growth() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        for (path, size) in [
            ("ffxivgame.ver", 20),
            ("sqpack/ffxiv/000000.win32.dat0", 980),
            ("sqpack/ex1/020000.win32.dat0", 300),
            ("movie/ex1/00000.bk2", 200),
            ("movie/ffxiv/00000.bk2", 1000),
        ] {
            let path = game.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![0; size]).unwrap();
        }
        let patches = [
            patch(Repository::Game, "2026.02.01.0000.0000", 100, 7000),
            patch(Repository::Game, "2026.03.01.0000.0000", 300, 6000),
            patch(Repository::Expansion(1), "2026.02.01.0000.0000", 50, 400),
            patch(Repository::Expansion(2), "2026.02.01.0000.0000", 70, 900),
        ];
        // 120 verified bytes of the second patch are already on disk.
        let part = part_path(
            &dir.path()
                .join(CACHE_DIR)
                .join("game")
                .join(&patches[1].name),
        );
        fs::create_dir_all(part.parent().unwrap()).unwrap();
        fs::write(&part, vec![0; 120]).unwrap();

        // Downloads still to fetch: 100, 180, 50, 70, so at most 100 + 180 are cached at once.
        // Growth: game 7000 - 2000, ex1 already above 400, ex2 900 - 0.
        let total = 280 + 5000 + 900;
        assert_eq!(needed(dir.path(), &patches).unwrap(), total + margin(total));

        // A finished download in the cache counts as fully fetched.
        fs::write(part.with_extension(""), vec![0; 300]).unwrap();
        fs::remove_file(&part).unwrap();
        // Left to fetch: 100, 0, 50, 70; the worst pair is now the last two.
        let total = 50 + 70 + 5000 + 900;
        assert_eq!(needed(dir.path(), &patches).unwrap(), total + margin(total));
        assert_eq!(needed(dir.path(), &[]).unwrap(), margin(0));
        assert_eq!(installed_size(&patches), 7000 + 400 + 900);
    }

    #[test]
    fn reads_free_space_of_the_game_volume() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free(dir.path()).unwrap() > 0);
        assert!(free(&dir.path().join("missing")).is_err());
    }
}
