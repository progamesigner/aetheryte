# Aetheryte

## Install

Releases are not code-signed yet, so each platform needs one extra step:

- **Windows 10 2004 or later (x64)**: pick one of three files.
  - `aetheryte-<version>-windows-x64-setup.exe` installs for the current user without
    administrator rights and carries everything it needs.
  - `aetheryte-<version>-windows-x64-setup-slim.exe` is smaller but needs the
    [Windows App Runtime](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads);
    the launcher says so and links to it when it is missing.
  - `aetheryte-<version>-windows-x64-portable.zip` needs no install: unzip it anywhere and run
    `Aetheryte.exe`. Its `data` folder marks it portable and holds its settings; without that
    folder it uses the same places as an installed copy. The `-portable-slim.zip`
    is the same but, like the slim installer, uses the installed Windows App Runtime.

  SmartScreen may ask once (More info, then Run anyway). Remove an earlier 0.1.0 MSIX from
  Settings first.
- **macOS 15 or later (Apple silicon)**: open the DMG and drag Aetheryte to Applications, or unzip
  the ZIP. Then run `xattr -dr com.apple.quarantine /Applications/Aetheryte.app` so Gatekeeper
  lets it open.
- **Linux (x86_64)**: `flatpak install --user aetheryte-<version>-linux-x86_64.flatpak`; Flatpak
  fetches the GNOME 49 runtime from Flathub. The `.deb`, `.rpm`, the `aetheryte-bin` AUR package
  and the `tar.gz` instead need GTK 4, libadwaita 1.8 and WebKitGTK 6 from your distribution.

## Updates

The launcher checks for a newer release at start and every six hours. When it finds one, a pill
appears in the title bar. On macOS and with the Windows installers, you can download the update
in the background and restart, or keep playing: a downloaded update installs when you quit. A
restart waits until patching, login, sync or the game has finished. Portable Windows copies and
every Linux install only tell you about the release and how to get it.

Each release carries `update.json` and `update.json.sig`, which holds one signature per line:
Ed25519 and SLH-DSA-SHA2-128s (FIPS 205, hash-based). The launcher reads them from
`releases/latest/download/` on GitHub. It accepts a manifest only when every algorithm it holds a
key for has a valid signature from one of that algorithm's keys, so an update stays safe while
either algorithm holds. Set `AETHERYTE_UPDATE_URL` to read the manifest from another URL instead.

The trusted keys come from `AUTO_UPDATE_SIGNING_PUBLIC_KEYS` when the launcher is built: one
`<algorithm>:<hex>` entry per line or comma. A build without it never offers updates, and a build
with a malformed entry rejects every manifest. To set up signing once, with OpenSSL 3.5 or later
(on macOS, Homebrew's `openssl@3`, not the system LibreSSL):

```sh
openssl genpkey -algorithm ed25519 -out ed25519.pem
openssl genpkey -algorithm SLH-DSA-SHA2-128s -out slh-dsa.pem
cat ed25519.pem slh-dsa.pem | gh secret set AUTO_UPDATE_SIGNING_SECRET_KEY
hex() { openssl pkey -in "$1" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n'; }
printf 'ed25519:%s\nslh-dsa-sha2-128s:%s\n' "$(hex ed25519.pem)" "$(hex slh-dsa.pem)" \
  | gh variable set AUTO_UPDATE_SIGNING_PUBLIC_KEYS
```

Keep both `.pem` files somewhere safe outside the repository. The release workflow signs with
`.github/scripts/sign-update.sh`. It refuses to release when a secret key is missing from the
public list, or when an algorithm in the list has no secret key. To replace a key, add the new
public key to the list and release once with the old key, then switch the secret. Losing every key
of one algorithm means each installed copy has to be updated by hand once.

The popover lists highlights from `release-notes/<version>/<lang>.md`, for example
`release-notes/0.3.0/zh-TW.md`. Only lines that start with `- ` are used. The notes link points
to the GitHub release page, where the release workflow puts all of `en.md` except its title. A tag
without an `en.md` is not released.

## Build

A `v*` tag must exactly match the Cargo workspace version and the macOS bundle version.
Release packaging starts only after the same commit has successful `main` push checks.
The release workflow keeps the platform artifacts and signed update manifest together in a draft
until all files are uploaded; prerelease tags create GitHub prereleases.

Every platform builds through `cargo xtask`:

| Command | Output |
|---|---|
| `cargo xtask web` | `web/dist`, the login page (needs [Bun](https://bun.sh)) |
| `cargo xtask macos` | `macos/dist/Aetheryte.app`; add `--debug` for a debug Swift build |
| `cargo xtask windows` | `windows/dist/aetheryte-<version>-windows-x64-setup.exe` (needs [Inno Setup 6](https://jrsoftware.org/isinfo.php), else only `windows/dist/app`) |
| `cargo xtask linux` | `linux/dist/aetheryte` with the login page (needs GTK4, libadwaita and WebKitGTK 6 development packages) |
| `cargo xtask dist <platform>` | every release file for `macos`, `windows` or `linux` in `dist/`, as the release workflow builds them |

`dist macos` needs [dmgbuild](https://dmgbuild.readthedocs.io) for the DMG; its background is
`macos/dmg/background.svg`, rendered to PNG with `swift macos/dmg/render.swift` on a Mac.
`dist linux` needs [nfpm](https://nfpm.goreleaser.com) for the `.deb` and `.rpm`, and fills in
the AUR `PKGBUILD` and `.SRCINFO` in `linux/dist-aur`. The Flatpak is built separately, below.

The macOS and Windows tasks also build the Rust FFI library and the login page. Without Bun they
reuse an existing `web/dist`, so you can build it on another machine and copy it over.

- macOS signs ad hoc unless `CODESIGN_IDENTITY` names a signing identity.
- Windows runs `dotnet` from `PATH` or `DOTNET`, and Inno Setup from its install folder or `ISCC`.
- `swift test` in `macos/` needs the static library that `cargo xtask macos` stages.

On x86_64 Linux, the launcher downloads GE-Proton11-16 and umu-launcher 1.4.4 on first
run and checks their pinned SHA-256 digests before extracting them. Python 3 and tar
must be on `PATH`; umu provisions its Steam Linux Runtime on first launch. Run
`linux/dist/aetheryte --profile main` or open `aetheryte://launch?profile=main` after
installing the desktop entry. Only a named profile with a sync folder pulls before
login and pushes after the game exits; conflicts require a choice for each file.
The window hides while the game runs and closes after a successful sync. Failures
and conflicts bring it back with a desktop notification.

The Flatpak manifest is `linux/com.progamesigner.Aetheryte.yml` (GNOME 49, x86_64).
Build from the repository root after installing the GNOME 49 SDK/runtime and
`org.freedesktop.Sdk.Extension.rust-stable//25.08`:

```sh
cargo xtask web
cargo vendor --locked linux/vendor > linux/cargo-vendor.toml
flatpak-builder --user --install --arch=x86_64 --force-clean \
  linux/build linux/com.progamesigner.Aetheryte.yml
```

The manifest grants home-folder access for
the game and sync store, GPU/audio/network access, and nested sandbox support for
umu. Settings and pinned downloads live under `$XDG_DATA_HOME/aetheryte`; profile
settings use `~/.aetheryte/profiles/<profile>/ffxivConfig`. Do not run two sessions
against the same prefix at once. The Flatpak build consumes the prebuilt login
page and vendored crates without network access.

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
