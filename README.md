# Aetheryte

## Install

Releases are not code-signed yet, so each platform needs one extra step:

- **Windows 11 (x64)**: install the [Windows App Runtime 2.7](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads),
  then run `Add-AppxPackage -AllowUnsigned Aetheryte-<version>-windows-x64.msix` in an
  administrator PowerShell. Double-clicking the MSIX fails with 0x800B010A because App
  Installer only accepts signed packages.
- **macOS 15 or later (Apple silicon)**: unzip, move `Aetheryte.app` to `/Applications`, then run
  `xattr -dr com.apple.quarantine /Applications/Aetheryte.app` so Gatekeeper lets it open.
- **Linux (x86_64)**: `flatpak install --user Aetheryte-<version>-linux-x86_64.flatpak`; Flatpak
  fetches the GNOME 49 runtime from Flathub.

## Build

Every platform builds through `cargo xtask`:

| Command | Output |
|---|---|
| `cargo xtask web` | `web/dist`, the login page (needs [Bun](https://bun.sh)) |
| `cargo xtask macos` | `macos/dist/Aetheryte.app`; add `--debug` for a debug Swift build |
| `cargo xtask windows` | the NativeAOT MSIX in `windows/AppPackages` |
| `cargo xtask linux` | `linux/dist/aetheryte` with the login page (needs GTK4, libadwaita and WebKitGTK 6 development packages) |

The macOS and Windows tasks also build the Rust FFI library and the login page. Without Bun they
reuse an existing `web/dist`, so you can build it on another machine and copy it over.

- macOS signs ad hoc unless `CODESIGN_IDENTITY` names a signing identity.
- Windows runs `dotnet` from `PATH`, or from `DOTNET` when it is set.
- `swift test` in `macos/` needs the static library that `cargo xtask macos` stages.

On x86_64 Linux, the launcher downloads GE-Proton11-16 and umu-launcher 1.4.4 on first
run and checks their pinned SHA-256 digests before extracting them. Python 3 and tar
must be on `PATH`; umu provisions its Steam Linux Runtime on first launch. Run
`linux/dist/aetheryte --profile main` or open `aetheryte://launch?profile=main` after
installing the desktop entry. Only a named profile with a sync folder pulls before
login and pushes after the game exits; conflicts require a choice for each file.
The window hides while the game runs and closes after a successful sync. Failures
and conflicts bring it back with a desktop notification.

The Flatpak manifest is `linux/tw.com.ffxiv.aetheryte.yml` (GNOME 49, x86_64).
Build from the repository root after installing the GNOME 49 SDK/runtime and
`org.freedesktop.Sdk.Extension.rust-stable//25.08`:

```sh
cargo xtask web
cargo vendor --locked linux/vendor > linux/cargo-vendor.toml
flatpak-builder --user --install --arch=x86_64 --force-clean \
  linux/build linux/tw.com.ffxiv.aetheryte.yml
```

The manifest grants home-folder access for
the game and sync store, GPU/audio/network access, and nested sandbox support for
umu. Settings and pinned downloads live under `$XDG_DATA_HOME/aetheryte`; profile
settings use `~/.aetheryte/profiles/<profile>/ffxivConfig`. Do not run two sessions
against the same prefix at once. The Flatpak build consumes the prebuilt login
page and vendored crates without network access.
