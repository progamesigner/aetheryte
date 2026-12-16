use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Every repository starts here; a missing version file means this version.
pub const BASE_VERSION: GameVersion = GameVersion([2012, 1, 1, 0, 0]);
const WIDTHS: [usize; 5] = [4, 2, 2, 4, 4];
/// Highest expansion folder looked at on disk; TC ships ex1..ex5 as of 2026-12.
const MAX_EXPANSION: u8 = 9;

/// A version such as `2026.11.05.0000.0000`: date, then build and revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GameVersion([u32; 5]);

#[derive(Debug, Error, PartialEq, Eq)]
#[error("invalid game version: {0:?}")]
pub struct InvalidVersion(pub String);

impl FromStr for GameVersion {
    type Err = InvalidVersion;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidVersion(text.to_owned());
        let mut parts = [0u32; 5];
        let mut fields = text.split('.');
        for (part, width) in parts.iter_mut().zip(WIDTHS) {
            let field = fields.next().ok_or_else(invalid)?;
            if field.len() != width || !field.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            *part = field.parse().map_err(|_| invalid())?;
        }
        if fields.next().is_some() {
            return Err(invalid());
        }
        Ok(Self(parts))
    }
}

impl fmt::Display for GameVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [y, m, d, b, r] = self.0;
        write!(f, "{y:04}.{m:02}.{d:02}.{b:04}.{r:04}")
    }
}

impl Serialize for GameVersion {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for GameVersion {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// One patch stream: the base game or an expansion, each with its own version file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Repository {
    Game,
    Expansion(u8),
}

impl Repository {
    /// The version file, relative to the installation folder.
    pub fn version_file(self) -> PathBuf {
        match self {
            Self::Game => PathBuf::from("game/ffxivgame.ver"),
            Self::Expansion(n) => PathBuf::from(format!("game/sqpack/ex{n}/ex{n}.ver")),
        }
    }
}

impl fmt::Display for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Game => f.write_str("game"),
            Self::Expansion(n) => write!(f, "ex{n}"),
        }
    }
}

impl Serialize for Repository {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledVersions {
    /// `None` when the folder has no `game/ffxivgame.ver`, i.e. is not an installation.
    pub game: Option<GameVersion>,
    /// Expansions that have a version file, in order.
    pub expansions: Vec<(u8, GameVersion)>,
    /// Shown only; TC's boot folder belongs to the official launcher's own updater.
    pub boot: Option<GameVersion>,
}

impl InstalledVersions {
    pub fn read(game_dir: &Path) -> io::Result<Self> {
        let mut expansions = Vec::new();
        for n in 1..=MAX_EXPANSION {
            if let Some(version) =
                read_version(&game_dir.join(Repository::Expansion(n).version_file()))?
            {
                expansions.push((n, version));
            }
        }
        Ok(Self {
            game: read_version(&game_dir.join(Repository::Game.version_file()))?,
            expansions,
            boot: read_version(&game_dir.join("boot/ffxivboot.ver")).unwrap_or(None),
        })
    }

    pub fn get(&self, repository: Repository) -> GameVersion {
        match repository {
            Repository::Game => self.game,
            Repository::Expansion(n) => self
                .expansions
                .iter()
                .find(|(id, _)| *id == n)
                .map(|(_, version)| *version),
        }
        .unwrap_or(BASE_VERSION)
    }
}

/// Reads a `.ver` file; a missing file is `None`, unreadable content is an error.
pub fn read_version(path: &Path) -> io::Result<Option<GameVersion>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    text.trim_start_matches('\u{feff}')
        .trim()
        .parse()
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Commits a repository's version: the file is replaced whole and synced, then mirrored to `.bck`.
pub fn write_version(path: &Path, version: GameVersion) -> io::Result<()> {
    let text = version.to_string();
    replace_file(path, text.as_bytes())?;
    // The official launchers keep a `.bck` copy beside each version file.
    replace_file(&path.with_extension("bck"), text.as_bytes())
}

fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let temp = path.with_extension("aetheryte-tmp");
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)?;
    if let Ok(dir) = File::open(parent) {
        // Directory fsync makes the rename durable on Unix; Windows cannot open folders this way.
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_and_orders_versions() {
        let a: GameVersion = "2026.11.05.0000.0000".parse().unwrap();
        let b: GameVersion = "2026.11.05.0000.0001".parse().unwrap();
        let c: GameVersion = "2025.05.29.0032.0000".parse().unwrap();
        assert!(c < a && a < b);
        assert_eq!(a.to_string(), "2026.11.05.0000.0000");
        assert_eq!(BASE_VERSION.to_string(), "2012.01.01.0000.0000");
        for bad in [
            "",
            "2026.11.05.0000",
            "2026.11.05.0000.0000.0",
            "2026.1.05.0000.0000",
            "2026.11.05.0000.000a",
            "+026.11.05.0000.0000",
            "../../etc",
        ] {
            assert!(bad.parse::<GameVersion>().is_err(), "{bad}");
        }
    }

    proptest! {
        #[test]
        fn display_round_trips_and_order_matches_text(
            a in prop::array::uniform5(0u32..10_000), b in prop::array::uniform5(0u32..10_000)
        ) {
            let fit = |v: [u32; 5]| GameVersion([v[0], v[1] % 100, v[2] % 100, v[3], v[4]]);
            let (a, b) = (fit(a), fit(b));
            prop_assert_eq!(a.to_string().parse::<GameVersion>().unwrap(), a);
            prop_assert_eq!(a.cmp(&b), a.to_string().cmp(&b.to_string()));
        }
    }

    #[test]
    fn reads_installed_versions_with_bom_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(InstalledVersions::read(root).unwrap().game, None);
        fs::create_dir_all(root.join("game/sqpack/ex2")).unwrap();
        fs::write(
            root.join("game/ffxivgame.ver"),
            "\u{feff}2026.11.05.0000.0000\r\n",
        )
        .unwrap();
        fs::write(root.join("game/sqpack/ex2/ex2.ver"), "2026.10.26.0000.0000").unwrap();
        let installed = InstalledVersions::read(root).unwrap();
        assert_eq!(
            installed.game,
            Some("2026.11.05.0000.0000".parse().unwrap())
        );
        assert_eq!(installed.get(Repository::Expansion(1)), BASE_VERSION);
        assert_eq!(
            installed.get(Repository::Expansion(2)).to_string(),
            "2026.10.26.0000.0000"
        );

        fs::write(root.join("game/ffxivgame.ver"), "garbage").unwrap();
        assert!(InstalledVersions::read(root).is_err());
    }

    #[test]
    fn writes_version_and_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(Repository::Expansion(3).version_file());
        let version: GameVersion = "2026.11.05.0000.0000".parse().unwrap();
        write_version(&path, version).unwrap();
        assert_eq!(read_version(&path).unwrap(), Some(version));
        assert_eq!(
            fs::read_to_string(path.with_extension("bck")).unwrap(),
            version.to_string()
        );
        assert!(!path.with_extension("aetheryte-tmp").exists());
    }
}
