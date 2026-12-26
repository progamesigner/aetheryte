# Releasing

This page is for someone who publishes builds from their own copy of the repository. The release
workflow in `.github/workflows/release.yaml` builds every file, signs the update manifest and
publishes a GitHub release when a `v*` tag is pushed.

## Set up update signing once

Installed launchers accept an update only when its manifest is signed with keys they were built
to trust (see [Launcher updates](updates.md)). You need one Ed25519 key and one
SLH-DSA-SHA2-128s key. Create them with OpenSSL 3.5 or later; on macOS that is Homebrew's
`openssl@3`, not the system LibreSSL.

```sh
openssl genpkey -algorithm ed25519 -out ed25519.pem
openssl genpkey -algorithm SLH-DSA-SHA2-128s -out slh-dsa.pem
cat ed25519.pem slh-dsa.pem | gh secret set AUTO_UPDATE_SIGNING_SECRET_KEY
hex() { openssl pkey -in "$1" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n'; }
printf 'ed25519:%s\nslh-dsa-sha2-128s:%s\n' "$(hex ed25519.pem)" "$(hex slh-dsa.pem)" \
  | gh variable set AUTO_UPDATE_SIGNING_PUBLIC_KEYS
```

Keep both `.pem` files somewhere safe outside the repository.

`AUTO_UPDATE_SIGNING_PUBLIC_KEYS` is the list of trusted keys: one `<algorithm>:<hex>` entry per
line, or separated by commas. The workflow passes it to every build, where it is compiled into
the launcher.

The workflow signs with `.github/scripts/sign-update.sh`. It refuses to release when a secret key
is missing from the public list, or when an algorithm in the list has no secret key. Either
mistake would publish launchers that reject every later update.

### Replacing a key

Add the new public key to the list and release once with the old secret key. Launchers from that
release trust both keys. Then switch the secret to the new key.

If you lose every key of one algorithm, each installed copy has to be updated by hand once.

## Before you tag

- Use the full version without the leading `v` in `Cargo.toml` (`[workspace.package]`).
  Set `CFBundleShortVersionString` in `macos/Info.plist` to the three numeric components.
  For example, `v0.6.0-beta.1` uses `0.6.0-beta.1` in Cargo and `0.6.0` in the plist.
- `release-notes/<version>/en.md` must exist and have at least one line that starts with `- `.
  Add the same notes in other languages beside it, for example
  `release-notes/0.3.0/zh-TW.md`.
- The checks workflow must have passed for the same commit as a push to `main`. Packaging does
  not start otherwise.

## What the notes become

Lines that start with `- ` in each `release-notes/<version>/<language>.md` go into `update.json`
as the highlights for that language, and the launcher's update popover shows them. Other lines
are not shown there.

The popover's notes link opens the GitHub release page. The workflow puts all of `en.md` except
its title there, above the change list GitHub generates.

## What the workflow publishes

It builds the Windows, macOS and Linux files with `cargo xtask dist <platform>` and the Flatpak
with `flatpak-builder`, writes `update.json` with `cargo xtask update-manifest dist`, signs it,
and uploads everything to a draft release. The draft becomes public only when every file is
uploaded, so launchers never see a release with files missing. A tag with a prerelease part,
such as `v0.3.0-rc.1`, becomes a GitHub prerelease.

For stable releases, the workflow uploads the filled-in `PKGBUILD` and `.SRCINFO` for
`aetheryte-bin` as a workflow artifact. Publishing them to the AUR is a separate manual step.
