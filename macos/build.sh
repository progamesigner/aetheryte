#!/bin/sh
# Builds dist/Aetheryte.app: Rust static FFI + Svelte login page + SwiftUI shell.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$here")
config=${CONFIGURATION:-release}
app="$here/dist/Aetheryte.app"
# Keep the Rust objects (ring's C code included) on the same floor as Package.swift.
export MACOSX_DEPLOYMENT_TARGET=14.0

cargo build --manifest-path "$repo/Cargo.toml" -p aetheryte-ffi --release
mkdir -p "$here/.ffi/lib"
cp "$repo/target/release/libaetheryte_ffi.a" "$here/.ffi/lib/"

if command -v bun >/dev/null 2>&1; then
  (cd "$repo/web" && bun install --frozen-lockfile && bun run build)
fi
[ -f "$repo/web/dist/index.html" ] || { echo "web/dist missing: build web first" >&2; exit 1; }

swift build --package-path "$here" -c "$config" --product Aetheryte
bin=$(swift build --package-path "$here" -c "$config" --show-bin-path)

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/Aetheryte" "$app/Contents/MacOS/"
cp "$here/Info.plist" "$app/Contents/"
cp -R "$repo/web/dist" "$app/Contents/Resources/web"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app"
echo "$app"
