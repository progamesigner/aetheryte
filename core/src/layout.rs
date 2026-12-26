//! Per-region folders for profiles, the default game settings and sync records.
//!
//! Before 0.4.0 Taiwan kept them at the top (`<home>/profiles`, `<data>/ffxivConfig`,
//! `<data>/sync`); each region now has its own folder (`<home>/tw/profiles`, ...). The first run
//! moves Taiwan's old folders by renaming them, and keeps using an old one it could not move.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::region::Region;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionLayout {
    /// Holds one folder per profile, each with its own `ffxivConfig`.
    pub profiles: PathBuf,
    /// The game's UserPath when no profile is selected.
    pub default_user_dir: PathBuf,
    /// Local sync records, one file per profile.
    pub sync_state: PathBuf,
}

/// The region's folders under `home` (profiles) and `data` (the rest), moving Taiwan's
/// pre-0.4.0 folders there first. A move never overwrites: when the new folder already exists
/// it wins, and when renaming fails the old folder stays in use.
pub fn region_layout(region: Region, home: &Path, data: &Path) -> RegionLayout {
    let code = region.code();
    let place = |root: &Path, name: &str| {
        let mut new = PathBuf::with_capacity(root.as_os_str().len() + code.len() + name.len() + 2);
        new.push(root);
        new.push(code);
        new.push(name);
        if region != Region::Taiwan || new.exists() {
            return new;
        }
        let old = root.join(name);
        if !old.is_dir() {
            return new;
        }
        let moved = new
            .parent()
            .is_some_and(|parent| fs::create_dir_all(parent).is_ok())
            && fs::rename(&old, &new).is_ok();
        if moved { new } else { old }
    };
    RegionLayout {
        profiles: place(home, "profiles"),
        default_user_dir: place(data, "ffxivConfig"),
        sync_state: place(data, "sync"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn partial_migration_handles_each_folder_independently() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(&root.join("profiles"), "file");
        write(&root.join("sync/record"), "old");
        write(&root.join("tw/sync"), "occupied");
        write(&root.join("ffxivConfig/settings"), "move");
        let layout = region_layout(Region::Taiwan, root, root);
        assert_eq!(layout.profiles, root.join("tw/profiles"));
        assert_eq!(layout.sync_state, root.join("tw/sync"));
        assert!(root.join("profiles").is_file());
        assert!(root.join("sync/record").is_file());
        assert!(layout.sync_state.is_file());
        assert!(layout.default_user_dir.join("settings").is_file());
        assert!(!root.join("ffxivConfig").exists());
        assert_eq!(region_layout(Region::Taiwan, root, root), layout);
    }

    #[test]
    fn a_fresh_install_uses_the_region_folders_without_creating_them() {
        let dir = tempfile::tempdir().unwrap();
        let (home, data) = (dir.path().join("home"), dir.path().join("data"));
        let layout = region_layout(Region::Taiwan, &home, &data);
        assert_eq!(
            layout,
            RegionLayout {
                profiles: home.join("tw/profiles"),
                default_user_dir: data.join("tw/ffxivConfig"),
                sync_state: data.join("tw/sync"),
            }
        );
        assert!(!home.exists() && !data.exists());
    }

    #[test]
    fn moves_taiwan_folders_once_and_keeps_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let (home, data) = (dir.path().join("home"), dir.path().join("data"));
        write(&home.join("profiles/main/ffxivConfig/FFXIV.cfg"), "main");
        write(&data.join("ffxivConfig/FFXIV.cfg"), "default");
        write(&data.join("sync/default.json"), "{}");

        let layout = region_layout(Region::Taiwan, &home, &data);
        let read = |p: PathBuf| fs::read_to_string(p).unwrap();
        assert_eq!(
            read(layout.profiles.join("main/ffxivConfig/FFXIV.cfg")),
            "main"
        );
        assert_eq!(read(layout.default_user_dir.join("FFXIV.cfg")), "default");
        assert_eq!(read(layout.sync_state.join("default.json")), "{}");
        assert!(!home.join("profiles").exists());
        assert!(!data.join("ffxivConfig").exists() && !data.join("sync").exists());
        assert_eq!(region_layout(Region::Taiwan, &home, &data), layout);
    }

    #[test]
    fn an_existing_region_folder_wins_and_the_old_one_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (home, data) = (dir.path().join("home"), dir.path().join("data"));
        write(&data.join("ffxivConfig/FFXIV.cfg"), "old");
        write(&data.join("tw/ffxivConfig/FFXIV.cfg"), "new");
        let layout = region_layout(Region::Taiwan, &home, &data);
        assert_eq!(
            fs::read_to_string(layout.default_user_dir.join("FFXIV.cfg")).unwrap(),
            "new"
        );
        assert_eq!(
            fs::read_to_string(data.join("ffxivConfig/FFXIV.cfg")).unwrap(),
            "old"
        );
    }

    #[test]
    fn keeps_using_an_old_folder_it_cannot_move() {
        let dir = tempfile::tempdir().unwrap();
        let (home, data) = (dir.path().join("home"), dir.path().join("data"));
        write(&data.join("sync/default.json"), "{}");
        // A file where the region folder should be makes creating it fail.
        write(&data.join("tw"), "");
        let layout = region_layout(Region::Taiwan, &home, &data);
        assert_eq!(layout.sync_state, data.join("sync"));
        assert!(data.join("sync/default.json").exists());
    }

    #[test]
    fn other_regions_never_take_the_top_folders() {
        let dir = tempfile::tempdir().unwrap();
        let (home, data) = (dir.path().join("home"), dir.path().join("data"));
        write(&home.join("profiles/main/ffxivConfig/FFXIV.cfg"), "tw");
        let layout = region_layout(Region::Global, &home, &data);
        assert_eq!(layout.profiles, home.join("global/profiles"));
        assert!(home.join("profiles/main").exists());
    }
}
