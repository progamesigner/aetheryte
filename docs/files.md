# Files and the compatibility layer

## Where Aetheryte keeps its files

Aetheryte uses two folders: a data folder for its own files and a home folder for profiles.

| System | Data folder | Profiles |
|---|---|---|
| Windows, installed | `%LOCALAPPDATA%\Aetheryte` | `%USERPROFILE%\.aetheryte` |
| Windows, portable | `data` beside `Aetheryte.exe` | the same `data` folder |
| macOS | `~/Library/Application Support/Aetheryte` | `~/.aetheryte` |
| Linux | `$XDG_DATA_HOME/aetheryte`, by default `~/.local/share/aetheryte` | `~/.aetheryte` |

A Flatpak sets `XDG_DATA_HOME` to its own folder, so the Flatpak's data folder is
`~/.var/app/com.progamesigner.Aetheryte/data/aetheryte`.

Each region has its own folders inside these. For the Taiwan version, `tw`:

| Path | Holds |
|---|---|
| `<profiles>/tw/profiles/<name>/ffxivConfig` | One profile's game settings |
| `<data>/tw/ffxivConfig` | The default game settings, unless you moved them in the settings |
| `<data>/tw/sync` | What this computer last synced, one file per profile |

A copy updated from before 0.4.0 had these folders one level up, without `tw`. The first start
of a newer version moves them. If a folder cannot be moved, the launcher keeps using it where it
is.

Launcher settings and the account list are in `config.json` in the data folder on Windows and
Linux, and in the app's preferences on macOS. Passwords are never in these files; see
[Accounts](accounts.md).

Open 關於 (About) to search the bundled third-party license files, expand their full text
and copy a document; the original license text stays in its original language.

### The game

The launcher suggests the folder the official Taiwan installer uses: `FINAL FANTASY XIV TC`
under `%LOCALAPPDATA%` on Windows, `~/Library/Application Support` on macOS and
`~/.local/share` (or your own `XDG_DATA_HOME`) on Linux, also from inside the Flatpak. You can
choose any other folder.

The launcher installs the game only into a folder that is empty, holds an unfinished install of
its own, or holds an official launcher that has not downloaded the game yet. It refuses any
other folder, so game files never get mixed into something of yours. Before it downloads, it
checks that the disk has room.

Inside the game folder, `.aetheryte` holds patches that are downloaded but not applied yet. Each
patch is verified against the hashes the patch server lists before it is applied, and a download
that was interrupted continues from the last verified block.

## The compatibility layer on macOS

The game is a Windows program. On macOS, Aetheryte runs it with
[ffxiv-wine](https://github.com/PlusoneChiang/ffxiv-wine), which it downloads on first start into
`wine` in the data folder. The game's Windows environment (the Wine prefix) is `wineprefix`
beside it.

The settings under 相容層 (compatibility layer) offer two builds:

- x86_64 through Rosetta 2, the default. If Rosetta is missing, the launcher tells you to run
  `softwareupdate --install-rosetta`.
- ARM64EC with FEX, marked experimental. It needs macOS 27 or later.

On a Mac with macOS 27 or later and no Rosetta, the launcher picks ARM64EC by itself the first
time. It keeps that choice, or yours, until you change it here.

## The compatibility layer on Linux

On Linux, Aetheryte downloads GE-Proton11-16 and umu-launcher 1.4.4 on first start into `proton`
in the data folder. Python 3 and tar must be on `PATH`. umu sets up its Steam Linux Runtime the
first time the game starts. The Wine prefix is `proton-prefix` in the data
folder, and the settings under 相容層 can open it in the file manager.

Do not run two game sessions against the same prefix at once.

The Flatpak has access to your home folder, for the game and the sync folder, to the GPU, audio
and network, to the Secret Service keyring for saved passwords, and to what umu needs to start
its own container.

## Every download is pinned

Aetheryte does not download "the latest" Wine or Proton. Each version it uses is written into
the launcher together with the size and SHA-256 of its archive. A download that does not match
is thrown away before anything is unpacked. A new Wine or Proton version therefore arrives with
a launcher update.

## The game log

On macOS and Linux each run of the game writes `logs/game.log` in the data folder, with the
command, the environment and Wine's output. The run before it is kept as `game.prev.log`. The
launcher replaces your session id wherever it would appear in the log.

A game that exits within a few seconds counts as a failed start: the launcher stays open and
says so instead of closing.
