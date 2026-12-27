//! Pinned Linux runtime installation; umu owns prefix setup and process lifetime.
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use thiserror::Error;

use crate::runtime::{self, Reports, VerifyError};

#[derive(Debug, Clone, Copy)]
pub struct Archive {
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub directory: &'static str,
    pub executable: &'static str,
}

// SHA-256 digests and sizes come from the release assets, never a moving release alias.
pub const PROTON: Archive = Archive {
    url: "https://github.com/GloriousEggroll/proton-ge-custom/releases/download/GE-Proton11-16/GE-Proton11-16-x86_64.tar.gz",
    sha256: "dc417e33fe61216e69bae03bea13cc0dba6296909c4ebfd8b165ce62f01cdf6d",
    size: 598_727_793,
    directory: "GE-Proton11-16-x86_64",
    executable: "proton",
};
pub const UMU: Archive = Archive {
    url: "https://github.com/Open-Wine-Components/umu-launcher/releases/download/1.4.4/umu-launcher-1.4.4-zipapp.tar",
    sha256: "eb590691841f7fad3fc3ad8fd5db4ccb87849fe7948e62b28ece7a4ee48cc851",
    size: 430_080,
    directory: "umu",
    executable: "umu-run",
};

#[derive(Debug, Error)]
pub enum ProtonError {
    #[error("Proton requires an x86_64 Linux host")]
    UnsupportedHost,
    #[error("runtime download failed: {0}")]
    Download(String),
    #[error("runtime archive size mismatch")]
    Size,
    #[error("runtime archive SHA-256 mismatch")]
    Checksum,
    #[error("runtime archive has no usable executable")]
    InvalidArchive,
    #[error("runtime is not installed")]
    NotReady,
    #[error("tar failed: {0}")]
    Extract(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone)]
pub struct ProtonLayout {
    pub root: PathBuf,
    pub proton: PathBuf,
    pub umu: PathBuf,
    pub prefix: PathBuf,
}

impl ProtonLayout {
    pub fn new(data_dir: &Path) -> Self {
        let root = data_dir.join("proton");
        Self {
            proton: root.join(PROTON.sha256).join(PROTON.directory),
            umu: root.join(UMU.sha256).join(UMU.directory),
            prefix: data_dir.join("proton-prefix"),
            root,
        }
    }

    pub fn ready(&self) -> bool {
        ready(&self.proton, &PROTON) && ready(&self.umu, &UMU)
    }

    pub fn command(&self, executable: &Path) -> Result<Command, ProtonError> {
        if !self.ready() {
            return Err(ProtonError::NotReady);
        }
        let mut command = Command::new(self.umu.join(UMU.executable));
        command
            .arg(executable)
            .env("PROTONPATH", &self.proton)
            .env("WINEPREFIX", &self.prefix)
            .env("GAMEID", "0")
            .env("STORE", "none")
            .env("PROTON_VERB", "waitforexitandrun");
        Ok(command)
    }

    /// Spawns `winecfg` inside the Proton prefix without blocking the caller.
    pub fn open_winecfg(&self) -> Result<(), ProtonError> {
        let mut command = self.command(Path::new("winecfg"))?;
        command
            .env("PROTON_VERB", "runinprefix")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        Ok(())
    }

    /// Removes the Proton prefix so umu-launcher builds a fresh one on the next launch.
    pub fn rebuild_prefix(&self) -> Result<(), ProtonError> {
        if !self.ready() {
            return Err(ProtonError::NotReady);
        }
        if self.prefix.exists() {
            fs::remove_dir_all(&self.prefix)?;
        }
        Ok(())
    }
}

fn ready(directory: &Path, archive: &Archive) -> bool {
    directory.join(archive.executable).is_file()
        && fs::read_to_string(directory.join(".aetheryte-sha256"))
            .is_ok_and(|value| value == archive.sha256)
}

/// Reports bytes for each archive; call off the UI thread.
pub fn install(data_dir: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<(), ProtonError> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err(ProtonError::UnsupportedHost);
    }
    let layout = ProtonLayout::new(data_dir);
    fs::create_dir_all(&layout.root)?;
    for (archive, installed) in [(&PROTON, &layout.proton), (&UMU, &layout.umu)] {
        if ready(installed, archive) {
            continue;
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let staging = layout.root.join(format!(
            "{}.{}.{nonce}.staging",
            archive.sha256,
            std::process::id()
        ));
        // Each installer owns its staging directory; published versions are immutable.
        fs::create_dir(&staging)?;
        let result = (|| {
            let response = runtime::download(archive.url, true)
                .map_err(|e| ProtonError::Download(e.to_string()))?;
            let path = staging.join("archive");
            write_verified(archive, response, &path, progress)?;
            let unpack = staging.join("unpack");
            fs::create_dir(&unpack)?;
            let output = Command::new("tar")
                .arg("-xf")
                .arg(&path)
                .arg("-C")
                .arg(&unpack)
                .output()?;
            if !output.status.success() {
                return Err(ProtonError::Extract(output.status.to_string()));
            }
            let directory = unpack.join(archive.directory);
            if !directory.join(archive.executable).is_file() {
                return Err(ProtonError::InvalidArchive);
            }
            fs::write(directory.join(".aetheryte-sha256"), archive.sha256)?;
            if let Err(error) = fs::rename(&unpack, layout.root.join(archive.sha256))
                && !ready(installed, archive)
            {
                return Err(error.into());
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(staging);
        result?;
    }
    Ok(())
}

fn write_verified(
    archive: &Archive,
    source: impl Read,
    destination: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ProtonError> {
    runtime::write_verified(
        source,
        destination,
        archive.size,
        archive.sha256,
        Reports::EveryRead,
        progress,
    )
    .map_err(|error| match error {
        VerifyError::Io(e) => ProtonError::Io(e),
        VerifyError::Size(_) => ProtonError::Size,
        VerifyError::Checksum(_) => ProtonError::Checksum,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const ABC: Archive = Archive {
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        size: 3,
        ..UMU
    };

    #[test]
    fn download_requires_exact_size_and_digest() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("archive");
        write_verified(&ABC, &b"abc"[..], &destination, &mut |_, _| {}).unwrap();
        for bytes in [b"ab".as_slice(), b"abcd".as_slice()] {
            assert!(matches!(
                write_verified(&ABC, bytes, &destination, &mut |_, _| {}),
                Err(ProtonError::Size)
            ));
        }
        assert!(matches!(
            write_verified(&ABC, &b"abd"[..], &destination, &mut |_, _| {}),
            Err(ProtonError::Checksum)
        ));
    }

    pub(crate) fn installed(data_dir: &Path) -> ProtonLayout {
        let layout = ProtonLayout::new(data_dir);
        for (directory, archive) in [(&layout.proton, PROTON), (&layout.umu, UMU)] {
            fs::create_dir_all(directory).unwrap();
            fs::write(directory.join(archive.executable), "").unwrap();
            fs::write(directory.join(".aetheryte-sha256"), archive.sha256).unwrap();
        }
        layout
    }

    #[test]
    fn resolves_only_the_pinned_runtimes() {
        let directory = tempfile::tempdir().unwrap();
        let layout = ProtonLayout::new(directory.path());
        assert!(!layout.ready());
        assert!(matches!(
            layout.command(Path::new("game.exe")),
            Err(ProtonError::NotReady)
        ));
        let layout = installed(directory.path());
        assert!(layout.ready());
        fs::write(layout.umu.join(".aetheryte-sha256"), "other version").unwrap();
        assert!(!layout.ready());
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(32))]
        #[test]
        fn rejects_any_single_byte_change_across_split_reads(
            index in 0usize..3, mask in 1u8..=255, split in 0usize..=3,
        ) {
            let dir = tempfile::tempdir().unwrap();
            let mut bytes = *b"abc";
            bytes[index] ^= mask;
            let (first, rest) = bytes.split_at(split);
            let dest = dir.path().join("archive");
            let result = write_verified(&ABC, first.chain(rest), &dest, &mut |_, _| {});
            proptest::prop_assert!(matches!(result, Err(ProtonError::Checksum)));
        }
    }

    #[test]
    fn checks_one_extra_byte_and_reports_each_short_read() {
        let dir = tempfile::tempdir().unwrap();
        let input = &b"ab"[..];
        let mut rest = &b"cdefgh"[..];
        let mut events = Vec::new();
        let result = write_verified(
            &ABC,
            input.chain(&mut rest),
            &dir.path().join("archive"),
            &mut |done, total| events.push((done, total)),
        );
        assert!(matches!(result, Err(ProtonError::Size)));
        assert_eq!(rest, b"efgh");
        assert_eq!(events, [(0, 3), (2, 3), (4, 3)]);
    }

    #[test]
    fn read_error_after_exact_size_is_not_eof() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::ConnectionReset.into())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let result = write_verified(
            &ABC,
            b"abc".as_slice().chain(Broken),
            &dir.path().join("archive"),
            &mut |_, _| {},
        );
        assert!(
            matches!(result, Err(ProtonError::Io(e)) if e.kind() == io::ErrorKind::ConnectionReset)
        );
    }

    #[test]
    fn rebuild_prefix_removes_existing_prefix_when_installed() {
        let dir = tempfile::tempdir().unwrap();
        let empty = ProtonLayout::new(dir.path());
        assert!(matches!(empty.rebuild_prefix(), Err(ProtonError::NotReady)));

        let layout = installed(dir.path());
        fs::create_dir_all(layout.prefix.join("drive_c")).unwrap();
        assert!(layout.prefix.exists());
        layout.rebuild_prefix().unwrap();
        assert!(!layout.prefix.exists());
    }
}
