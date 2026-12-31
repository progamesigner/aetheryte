# Graphics settings

On macOS and Linux the game's picture passes through a compatibility layer, and Aetheryte can
change how that layer draws it. The settings are under 圖形 (graphics): on macOS in the
執行環境 (runtime) tab of the settings, on Linux on the 相容層 (compatibility layer) page.
Windows runs the game directly, so the Windows app has none of them; use the game's own settings
there.

A change takes effect the next time the game starts. The settings belong to this computer: every
region and profile uses them, and they are not synced. Until you change one, the game looks and
runs as it does without them.

| Setting | macOS | Linux |
|---|---|---|
| 幀率上限 (frame rate limit) | Yes | Yes |
| 解析度 (resolution) | Yes | No |
| 顯示效能資訊 (show performance information) | Yes | Yes |
| 遊戲模式 (Game Mode) | Yes | Yes |
| 左側 Command 鍵對應 Ctrl (Left Command acts as Ctrl) | Yes | No |
| 右側 Command 鍵對應 Ctrl (Right Command acts as Ctrl) | Yes | No |
| 左側 Option 鍵對應 Alt (Left Option acts as Alt) | Yes | No |
| 右側 Option 鍵對應 Alt (Right Option acts as Alt) | Yes | No |

## Frame rate limit

A lower limit uses less power and makes less heat. The default is 不限制 (no limit).

macOS shows each frame for a whole number of screen refreshes, so only a rate that divides the
display's refresh rate evenly can be kept. A 60 Hz display that is asked for 40 shows 30. The menu
therefore offers what your displays can keep: 30 and 60 at 60 Hz, or 30, 40, 60 and 120 at
120 Hz. With several displays it lists the rates of all of them.

Linux offers fixed rates from 30 to 240.

## Resolution on macOS

A Retina display has more pixels than the size macOS works in: a 3840×2160 screen that looks
like 1920×1080, for example.

| Choice | How the game draws |
|---|---|
| 沿用 Wine 設定 (use Wine setting), the default | Keeps the current Retina mode in Wine, normally standard on a new installation |
| 標準 (standard) | At 1920×1080 in the example, stretched to the display by macOS |
| MetalFX 升頻 (MetalFX upscaling) | At 1920×1080, scaled up to 3840×2160 by Apple's MetalFX |
| Retina 原生 (native Retina) | At up to 3840×2160, the sharpest and the most demanding |

Changing the frame rate limit or showing performance information leaves the resolution alone.
When you choose Standard or MetalFX, Aetheryte turns off native Retina in the Wine prefix
just before the next game starts. Choosing Native Retina turns it on. Switching back to
沿用 Wine 設定 (use Wine setting) keeps the last mode Wine saved and stops applying MetalFX.

After switching to or from native Retina, you may need to pick the resolution in the game again
because the game sees a different screen size.

## Performance information

On macOS this is Apple's Metal performance overlay. On Linux it is the overlay of DXVK, with the
frame rate and frame times.

## Game Mode

On by default.

On macOS, Aetheryte keeps the Wine process that draws the game inside `FINAL FANTASY XIV.app`
when you use Rosetta. This lets macOS recognise the game. The switch takes effect the next time
you start the game. macOS decides when to turn Game Mode on. To check it, open 遊戲覆疊
(Game Overlay) in the menu bar while playing full-screen, then choose 設定 (Settings) on
macOS 26. On macOS 15, use the 遊戲 (Game) menu.

On Linux, Aetheryte registers the game process with the desktop's GameMode portal
(`org.freedesktop.portal.GameMode`, falling back to `com.feralinteractive.GameMode`) while the
game runs, and unregisters it when the game exits. If GameMode is not installed on the system, the
game still starts normally.

## Command and Option key mapping on macOS

All four settings are on by default, so Command works as Ctrl and Option works as Alt on both sides
of the keyboard. If you changed a graphics setting in an earlier version, your saved choice stays,
even if these were off. Each key can be set on its own, and a change takes effect the next time you
start the game. macOS shortcuts still take priority.

- 左側 Command 鍵對應 Ctrl (Left Command acts as Ctrl) and 右側 Command 鍵對應 Ctrl
  (Right Command acts as Ctrl): turn one off and Wine treats that key as Alt. The Control key
  works either way.
- 左側 Option 鍵對應 Alt (Left Option acts as Alt) and 右側 Option 鍵對應 Alt
  (Right Option acts as Alt): turn one off to type macOS special characters with that key. While
  on, it works for Alt shortcuts, such as Option+P for party chat with the default key bindings.

## Runtime tools

Under 工具 (Tools) on macOS (執行環境 / Runtime) and Linux (相容層 / Compatibility layer):

- 開啟 winecfg (Open winecfg): opens Wine's configuration window for the active prefix.
- 開啟紀錄資料夾 (Open logs folder): opens `<data dir>/logs`, where `game.log` and `game.prev.log` are kept.
- 重建 Wine Prefix (Rebuild Wine prefix): deletes and recreates the Wine/Proton prefix after confirmation. Game files, settings profiles and accounts are untouched.
