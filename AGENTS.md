# Working on Aetheryte

Aetheryte is a FINAL FANTASY XIV launcher: a native app on Windows, macOS and Linux over one shared Rust core. Players trust it with their login. Read README.md for what it promises; its documentation table lists the page for each task.

## What good work looks like here

- A player's password and one-time password key live only in the system keychain and go only to the game's login server. When you touch that path, follow each secret everywhere it could end up: settings files, logs, error text and messages to the login page. Check late answers too: a password read that finished after the player turned on unlocking once filled a form that should have stayed locked.
- The three apps offer the same features in the same words, unless a platform makes one impossible, as Linux has no Touch ID or Windows Hello. Put behavior in the core, where one implementation serves all three. A change to one app is half done until the others have it, or the documentation says why they cannot.
- The launcher runs what it downloads: its own updates, Wine, Proton and game patches. Each is checked first, against a signed manifest or a hash pinned in the source. Give a new download the same check, and let a failed check stop the work.
- Patching and sync can be stopped at any point and run again safely, because players quit in the middle of a download. Keep that true.
- Interface text lives in `core/src/text/`, and the login page's in
  `web/src/strings.ts`, with the same keys in every language. Chinese is
  written as in Taiwan. The apps name keys and hold no words of their own, and an error reaches them
  as a key, so what is on screen follows a change of language. Text tells the player what to do next.

## How to know a change is right

- "Development" in README.md has the checks that run on any system, and docs/development.md has those that need each platform. For a bug, first write a test that fails because of it.
- Decisions live outside the toolkit code so they can be tested without a window, as in `linux/src/logic.rs` and the launch controllers on macOS and Windows. Put new decisions there.
- Tests do not show how a window looks. An update popover whose buttons scrolled out of view passed every test. Look at a visible change on the real platform, or say which platforms nobody has looked at.
- No test needs a real account or game. The stand-in patch server in docs/development.md shows patching and installing.
- A change in `ffi/` also changes the C header and the Swift and C# callers, by hand.

## Writing the documentation

- When a player would see a difference, update the page in docs/ in the same change.
- A change to README.md is made in every README translation too. Translations use the language codes of the release notes, as in README.zh-TW.md.
- Check a sentence against the code before you keep it, and say plainly what differs per platform.
- Name a control by its Chinese label and add the English meaning.
