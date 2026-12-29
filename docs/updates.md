# Launcher updates

This page is about updates of Aetheryte itself. Game patches are a separate step that runs
before every login.

## What you see

The launcher checks for a newer release when it starts and every six hours after that. When it
finds one, a pill appears in the title bar. Its popover lists the highlights and links to the
full notes. 稍後 (later) folds the pill to an icon until the next start.
On macOS the pill keeps the same width throughout the download, even when the percentage
reaches 100%.

The update section in About (in the settings under 遊戲 on Linux) shows when the last check ran and what it
found, and has a button to check again.

## Who installs the update

| Copy | What happens |
|---|---|
| macOS app | Downloads in the background, then installs on restart or when you quit |
| Windows installer, full or slim | The same |
| Windows portable zip | Links to the download. Unzip the new version over the old folder; `data` is kept |
| Linux Flatpak | Opens the software app, which updates it with your other Flatpaks |
| Linux `.deb` or `.rpm` | Links to the notes. Download the new package from the release page and install it as before |
| Linux `tar.gz` | Links to the new archive. Unpack it over the old folder |

You can keep playing while an update downloads. A restart to install waits until patching, login,
sync and the game have finished. An update you did not restart for installs when you quit.

On macOS the app has to be in a folder you can write to. An app opened straight from Downloads or
from the disk image asks you to move it to Applications first.

## How an update is checked

Each release carries two small files. `update.json` names the newest version and, for each kind
of copy, the download with its size and SHA-256. `update.json.sig` holds signatures of that file,
one per line: one made with Ed25519 and one with SLH-DSA-SHA2-128s, a hash-based scheme from
FIPS 205.

The launcher reads both from `releases/latest/download/` on GitHub and goes through these steps.
A failure at any step means no update is offered.

1. The public keys it trusts were built into it. For every algorithm it has a key for, the
   signature file must hold a valid signature from one of that algorithm's keys. An attacker
   would have to break both algorithms, so an update stays safe while either one holds.
2. The version in the manifest must be newer than the running one.
3. The download must have exactly the size and SHA-256 the signed manifest names. A file that
   does not match is deleted.
4. On macOS the unpacked app must be Aetheryte in exactly that version and pass a code signature
   check before it replaces the running app. If the swap fails, the old app is put back.

A build made without the public keys never offers updates. A build with a malformed key list
rejects every manifest.

## Trying a staged release

Set `AETHERYTE_UPDATE_URL` to read the manifest from another URL instead. The signature is read
from the same URL with `.sig` added, and the manifest still has to be signed with keys the
launcher trusts.
