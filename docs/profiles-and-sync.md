# Profiles and sync

## Profiles

The game keeps its settings in one folder: `FFXIV.cfg`, keybinds, interface layout, the settings
of each character, screenshots and chat logs. A profile (設定檔) is one such folder with a name.
Use profiles when two people share a computer, or when you want one layout for raiding and
another for crafting.

Without a profile the game uses the default settings folder, shown as 預設 (default). You can
move that folder in the settings under 預設設定檔位置; moving the setting does not move the
files.

In the settings under 遊戲, the 設定檔 menu adds, picks, renames and deletes profiles.

- A name uses up to 32 English letters, digits, `-` and `_`. `default` is reserved.
- A deleted profile goes to the Trash or Recycle Bin. If it was the one in use, the launcher
  switches to 預設.
- After a rename, update links and shortcuts that use the old name.

### Starting with a profile

A profile named on the command line or in a link wins over the saved choice for that one run and
leaves the saved choice alone:

```sh
aetheryte --profile main
```

```text
aetheryte://launch?profile=main
```

The link works once the system knows the `aetheryte` scheme: the Windows installers, the macOS
app, the Flatpak and the Linux packages register it. A portable Windows copy and an unpacked
`tar.gz` do not. `--profile default` means 預設.

## Sync

Sync carries character settings between computers. Choose a sync folder (同步資料夾) in the
settings under 遊戲, inside iCloud Drive, Dropbox or any service that keeps a folder the same on
your computers. Choose the same folder on each computer. 停用 turns sync off.

With a sync folder set, each run does this:

1. Before login, the launcher fetches newer settings from the sync folder, if this computer's
   copy has not changed since the last sync.
2. After the game exits, it saves this computer's changes to the sync folder and then closes.

Sync works for the profile in use, and for 預設 when no profile is picked. Each is kept under
its own name in the same sync folder, so a profile called `main` on two computers is the same
profile.

### What is not synced

These stay on each computer:

- `FFXIV.cfg` and `FFXIV_BOOT.cfg`, which hold graphics and other settings that depend on the
  hardware
- the `screenshots` folder
- chat logs

### When both computers changed

If the settings changed on this computer and in the sync folder since the last sync, the
launcher shows each file that differs. For each file, choose which copy to keep by selecting
這台電腦 (this computer) or 同步資料夾 (the sync folder).

If a file was deleted, the launcher tells you where. Choose the side that still has the file
to keep it. Choosing the other side applies the deletion to the synced settings.

Nothing is overwritten before you choose. If either copy changes while you decide, the launcher
asks you to review the current differences again. If the copies now match, there is nothing to
choose.

If two computers save changes before they receive each other's updates, the two choices may
leave out a version of a file. In that case sync stops before changing any files. Keep your
copies and check the conflict on the other computer. If the launcher asks which copies to keep
there, review each choice before applying it. Then retry sync on this computer.

A failure or a conflict after the game exits brings the launcher window back with a notification,
so you do not lose a session's changes without knowing.

### Renaming and deleting with sync on

Renaming or deleting a profile only affects this computer. A renamed profile syncs under its new
name from then on, and the other computers keep the old name. The sync folder keeps what a
deleted profile had saved, so adding a profile with the same name brings its settings back.

### Things to know

- The launcher only adds files to the sync folder. It never rewrites or deletes one, which is
  what lets two computers use it through a service that syncs slowly.
- If you quit the launcher while the game is running, that session's settings are not saved to
  the sync folder. The launcher asks before it quits.
