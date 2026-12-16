# Aetheryte

## Build

Every platform builds through `cargo xtask`:

| Command | Output |
|---|---|
| `cargo xtask web` | `web/dist`, the login page (needs [Bun](https://bun.sh)) |
| `cargo xtask macos` | `macos/dist/Aetheryte.app`; add `--debug` for a debug Swift build |
| `cargo xtask windows` | the NativeAOT MSIX in `windows/AppPackages` |

The macOS and Windows tasks also build the Rust FFI library and the login page. Without Bun they
reuse an existing `web/dist`, so you can build it on another machine and copy it over.

- macOS signs ad hoc unless `CODESIGN_IDENTITY` names a signing identity.
- Windows runs `dotnet` from `PATH`, or from `DOTNET` when it is set.
- `swift test` in `macos/` needs the static library that `cargo xtask macos` stages.
