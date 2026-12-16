//! Game version check and patching. Region-specific servers live in their own modules; the
//! download, verification and ZiPatch steps are shared.

pub mod version;
pub mod zipatch;

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    /// fsync is slow on network disks; tmpfs keeps property tests fast where it exists.
    pub(crate) fn scratch() -> PathBuf {
        let shm = Path::new("/dev/shm");
        if shm.is_dir() {
            shm.to_owned()
        } else {
            std::env::temp_dir()
        }
    }
}
