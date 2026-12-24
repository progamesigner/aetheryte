# Development

## How the parts fit

| Folder | What it is |
|---|---|
| `core/` | The Rust library every app shares: login, patching, launching, sync, secrets, updates, feeds |
| `ffi/` | The C interface to the core for the macOS and Windows apps. `ffi/include/aetheryte.h` is written by hand |
| `web/` | The login form, a Svelte page that every app embeds and talks to through messages |
| `macos/` | The SwiftUI app |
| `windows/` | The WinUI 3 app, with its tests in `windows/Tests` |
| `linux/` | The GTK 4 and libadwaita app, which links the core directly |
| `xtask/` | The build tool behind `cargo xtask` |

The Linux app is not a default member of the Cargo workspace, because it only builds where the
GTK development packages are installed. Name it with `--package aetheryte-linux`, or use
`--workspace`.

## Checks

These run on any system with Rust and [Bun](https://bun.sh):

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cd web
bun install --frozen-lockfile
bun x biome ci .
bun run test
bun run build
```

The rest needs the platform. CI runs each group on that system:

| System | Needs | Commands |
|---|---|---|
| Linux | `libgtk-4-dev`, `libadwaita-1-dev` and `libwebkitgtk-6.0-dev` on Ubuntu, or your distribution's packages | `cargo clippy --package aetheryte-linux --all-targets -- -D warnings`, `cargo test --package aetheryte-linux`, `cargo xtask linux` |
| macOS | Xcode's Swift | `cargo test --workspace`, `cargo xtask macos`, `swift test --package-path macos` |
| Windows | .NET 10 SDK | `cargo test --workspace`, `dotnet test windows/Tests`, `cargo xtask windows` |

On macOS, run `cargo xtask macos` before `swift test`: the Swift package links the static
library that the task stages.

## Building an app

Every platform builds through `cargo xtask`:

| Command | Output |
|---|---|
| `cargo xtask web` | `web/dist`, the login page |
| `cargo xtask macos` | `macos/dist/Aetheryte.app`; add `--debug` for a debug Swift build |
| `cargo xtask windows` | `windows/dist/aetheryte-<version>-windows-x64-setup.exe` with [Inno Setup 6](https://jrsoftware.org/isinfo.php), else only the app in `windows/dist/app` |
| `cargo xtask linux` | `linux/dist/aetheryte` with the login page beside it |
| `cargo xtask dist <platform>` | Every release file for `macos`, `windows` or `linux` in `dist/` |

The macOS and Windows tasks also build the Rust FFI library and the login page. Without Bun they
reuse an existing `web/dist`, so you can build the page on another machine and copy it over.

- macOS signs ad hoc unless `CODESIGN_IDENTITY` names a signing identity.
- Windows runs `dotnet` from `PATH` or from `DOTNET`, and Inno Setup from its install folder or
  from `ISCC`.
- `dist macos` needs [dmgbuild](https://dmgbuild.readthedocs.io) for the DMG. Its background is
  `macos/dmg/background.svg`, rendered to PNG with `swift macos/dmg/render.swift` on a Mac.
- `dist linux` needs [nfpm](https://nfpm.goreleaser.com) for the `.deb` and `.rpm`. It also
  fills in the `PKGBUILD` and `.SRCINFO` templates from `linux/aur` and writes them to
  `linux/dist-aur`, for an `aetheryte-bin` package that repackages the `tar.gz`.

A build offers launcher updates only when `AUTO_UPDATE_SIGNING_PUBLIC_KEYS` was set while it was
compiled. See [Releasing](releasing.md).

### Running the Linux build

```sh
linux/dist/aetheryte --profile main
```

The binary looks for the login page in `web` beside itself. Set `AETHERYTE_WEB_DIR` to use
another folder.

### The Flatpak

The manifest is `linux/com.progamesigner.Aetheryte.yml` (GNOME 49, x86_64). Install the GNOME 49
SDK and runtime and `org.freedesktop.Sdk.Extension.rust-stable//25.08`, then build from the
repository root:

```sh
cargo xtask web
cargo vendor --locked linux/vendor > linux/cargo-vendor.toml
flatpak-builder --user --install --arch=x86_64 --force-clean \
  linux/build linux/com.progamesigner.Aetheryte.yml
```

The Flatpak build has no network access. It uses the login page and the vendored crates that the
first two commands prepare.

## Changing or adding interface text

The words of all three apps are in `core/src/text/`, one JSON file per language with the same keys.
A key that ends in `.mac`, `.win` or `.linux` is only for that app. `{name}` marks a value, and
every language needs the same ones. The login page keeps its few words in `web/src/strings.ts`.

Tests in `core/` and `xtask/` fail when a language lacks a key or a value, when an app names a key
that does not exist or has Chinese of its own, and when nothing uses a text.

To add a language, add its file and its entry in `core/src/text.rs`, and its words in
`web/src/strings.ts`. The apps list the languages the core knows. Also add it to
`CFBundleLocalizations` in `macos/Info.plist`, to `[Languages]` in
`windows/installer/Aetheryte.iss`, and to the resource folders that `xtask` keeps.

## Working on the login page

`bun run dev` in `web/` serves the page in a browser. Outside an app it has no host to talk to,
so use it for layout and use the tests for behavior. `web/test` plays the host's side of the
messages; `web/src/bridge.ts` lists every message in both directions.

## Trying game patching without the real game

A stand-in for the game's patch server lets you watch an update or a full install with small
generated patches:

```sh
cargo run -p aetheryte-core --example fake_patch_server -- /path/to/an/empty/folder
```

It turns the folder into a fake installation that is a few patches behind, and writes a file
into it that sends Aetheryte to the local server. Choose that folder as the game folder in the
launcher. Add `--fresh` to leave the folder empty, so the launcher offers to install the game.
`--port` and `--rate` (MiB per second) change where and how fast it serves. It refuses a folder
that holds a real installation or anything else of yours.

`--self-test` runs the check, the install and a second check through the core, without an app,
and exits.

The file that redirects patching is the only switch, and it accepts nothing but
`http://127.0.0.1:<port>`. A launch link or a web page cannot set it.

Two tests are skipped unless you ask for them by name. One applies real patch files, which
cannot be shared:

```sh
AETHERYTE_PATCH_DIR=/path/to/patches \
  cargo test -p aetheryte-core validates_and_applies_real_patches -- --ignored
```

The other, `live_server_lists_patches_for_an_old_install`, asks the game's real patch server
for its list.
