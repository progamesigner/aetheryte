# Aetheryte

English · [繁體中文](README.zh-TW.md)

Aetheryte is an unofficial launcher for FINAL FANTASY XIV on Windows, macOS and Linux. It
installs and patches the game, logs you in and starts it. On macOS and Linux it also downloads
the Wine or Proton build the game runs on. It can remember several accounts in the system
keychain and carry your character settings between computers through a folder you choose.

Today it works with the Taiwan (Traditional Chinese) version of the game only. Its interface is in
Traditional Chinese, English or Japanese and follows your system until you
[pick one](docs/languages.md).
This page gives the Chinese label of each button and its meaning.

## Install

Download the file for your system from the
[latest release](https://github.com/progamesigner/aetheryte/releases/latest). The files are not
code-signed, so each system asks for one extra step.

**Windows 10 version 2004 or later, x64.** Pick one file:

- `aetheryte-<version>-windows-x64-setup.exe` installs for the current user without
  administrator rights and carries everything it needs.
- `aetheryte-<version>-windows-x64-setup-slim.exe` is smaller but needs the
  [Windows App Runtime](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads).
  The launcher says so and links to it when the runtime is missing.
- `aetheryte-<version>-windows-x64-portable.zip` needs no install: unzip it anywhere and run
  `Aetheryte.exe`. Its `data` folder marks the copy as portable and holds its settings. The
  `-portable-slim.zip` is the same but, like the slim installer, uses the installed runtime.

SmartScreen may ask once: choose More info, then Run anyway. If you still have the 0.1.0 MSIX
package, remove it in Windows Settings first.

**macOS 15 or later, Apple silicon.** Open the DMG and drag Aetheryte to Applications, or unzip
the ZIP and move the app there. Then let Gatekeeper open it:

```sh
xattr -dr com.apple.quarantine /Applications/Aetheryte.app
```

The game runs through Rosetta 2 unless you change that in the settings. If Rosetta is not
installed yet, run `softwareupdate --install-rosetta`. On macOS 27 or later you can do without
it: the launcher then picks ARM64EC, which is still experimental, the first time it runs.

**Linux, x86_64.** The Flatpak brings its own libraries; Flatpak fetches the GNOME 49 runtime
from Flathub.

```sh
flatpak install --user aetheryte-<version>-linux-x86_64.flatpak
```

The `.deb`, the `.rpm` and the `tar.gz` instead use GTK 4, libadwaita 1.8 or later and
WebKitGTK 6 from your distribution, plus Python 3 and tar. Install the packages with
`sudo apt install ./aetheryte_<version>-1_amd64.deb` or
`sudo dnf install ./aetheryte-<version>-1.x86_64.rpm`, or unpack the `tar.gz` into a folder of
its own and run `./aetheryte` there.

## Start the game

You need a game account for the Taiwan version with a one-time password set up. The login always
asks for the six-digit code.

1. Open Aetheryte. On macOS and Linux the first start downloads the compatibility layer the game
   runs on: about 100 MB on macOS, about 600 MB on Linux. The launcher checks each download
   against a fixed SHA-256 before it unpacks anything.
2. Tell it where the game is. The launcher suggests the folder the official installer uses,
   `FINAL FANTASY XIV TC` in your per-user application data. If the game is somewhere else, open
   the settings, go to 遊戲 (Game) and choose the folder that contains `game`.
3. If that folder is empty, the button reads 安裝遊戲 (install the game) and the line above it
   says how much will be downloaded and how much disk space the game takes. Press it to install.
   An install you interrupt continues where it stopped the next time.
4. The launcher checks the game version and downloads any patches. When it is done the button
   reads 啟動遊戲 (start the game).
5. Enter your email, password and one-time password, then press 啟動遊戲. A reCAPTCHA check
   runs first, as on the official launcher, and may show an image challenge.

The game window opens and the launcher hides in the notification area or menu bar. On a Linux
desktop without a tray it stays open instead. When you quit the game, the launcher closes by
itself. If something fails, it comes back and says why.

## Everyday use

- **Accounts.** After a successful login the launcher remembers the email. In the settings under
  帳號 you can also save the password, and let Aetheryte generate the one-time password. Both
  are kept in the system keychain. Read [Accounts](docs/accounts.md) before you turn on the
  one-time password: it puts both login factors on one computer.
- **Profiles.** A profile (設定檔) is a separate set of game settings: keybinds, interface
  layout and character settings. Pick one in the settings, or start the launcher with
  `--profile main` or the link `aetheryte://launch?profile=main`.
- **Sync.** Choose a sync folder (同步資料夾) inside iCloud Drive, Dropbox or a similar service.
  The launcher fetches your character settings from it before login and saves them back after
  the game exits.
- **News and world status.** The home page shows the official news and banners, and the title
  bar has the status of each world.
- **Languages.** In the settings under 一般 (General) you can switch between Traditional Chinese,
  English and Japanese. It applies at once.
- **Themes.** In the settings under 一般 you can pick a light or dark look, the colours of the
  game's own interface themes, or one of nine in-game festivals. The default follows your system.
- **Launcher updates.** A pill in the title bar tells you about a new release. On macOS and with
  the Windows installers it can download and install the update for you.

## Documentation

| I want to… | Start here |
|---|---|
| Save a password or one-time password key and know what that risks | [Accounts](docs/accounts.md) |
| Keep separate game settings, or use the same ones on two computers | [Profiles and sync](docs/profiles-and-sync.md) |
| Change the launcher's language | [Languages](docs/languages.md) |
| Change the launcher's colours | [Themes](docs/themes.md) |
| Limit the frame rate, or change the resolution on a Mac | [Graphics settings](docs/graphics.md) |
| Find my settings, the game log or the Wine and Proton files | [Files and the compatibility layer](docs/files.md) |
| Know how a launcher update is checked, or update a copy by hand | [Launcher updates](docs/updates.md) |
| Build the launcher, run the checks or try patching without the real game | [Development](docs/development.md) |
| Publish a release of my own build with signed updates | [Releasing](docs/releasing.md) |
| Change the code with a coding agent | [AGENTS.md](AGENTS.md) |

## Development

The core is a Rust library in `core/`, shared by three native apps: `windows/` (WinUI 3),
`macos/` (SwiftUI) and `linux/` (GTK 4 and libadwaita). The login form is one web page in
`web/` that all three embed. From a checkout with Rust and [Bun](https://bun.sh):

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cd web && bun install --frozen-lockfile && bun x biome ci . && bun run test
```

`cargo xtask macos`, `cargo xtask windows` and `cargo xtask linux` build each app on its own
system. [Development](docs/development.md) lists what each one needs and the checks that run
per platform.

## License

The [MIT License](LICENSE) covers only Aetheryte’s original code.
FINAL FANTASY XIV assets, patches, game data and trademarks remain with
Square Enix and their respective owners. The game’s regional terms apply.

Aetheryte downloads the following tools separately.

- On macOS, [ffxiv-wine](https://github.com/PlusoneChiang/ffxiv-wine/blob/main/LICENSE)
  uses GPL-3.0.
- On Linux, [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher/blob/main/LICENSE)
  uses GPL-3.0. [GE-Proton](https://github.com/GloriousEggroll/proton-ge-custom/blob/GE-Proton11-16/LICENSE)
  uses BSD-3-Clause for [Proton’s top-level files](https://github.com/GloriousEggroll/proton-ge-custom/blob/GE-Proton11-16/LICENSE.proton).

Bundled components, dependencies and individual packages in the
[Steam Linux Runtime](https://github.com/ValveSoftware/steam-runtime/blob/master/COPYING)
retain their own licenses.
