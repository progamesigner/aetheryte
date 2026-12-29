# Themes

Open the settings and go to 一般 (General) to pick a theme. It applies at once, to the login fields too. A theme changes colours only; every button stays where it was.

## The themes

- **一般主題 (General themes).** 跟隨系統 (Follow system) follows your system's light or dark setting and is the default,
  also after an update from a version without themes. 淺色 (Light) and 深色 (Dark) never change.
- **遊戲主題 (Game themes).** The colours of the game's own four interface themes: 遊戲深色 (Game Dark),
  遊戲亮色 (Game Light), 經典 FF (Classic FF) and 透明藍 (Clear Blue).
- **節慶主題 (Festival themes).** Nine festivals from the game: 降神祭 (Heavensturn),
  戀人節 (Valentione's Day), 女兒節 (Little Ladies' Day), 彩蛋狩獵 (Hatching-tide),
  金碟嘉年華 (Make It Rain), 紅蓮祭 (Moonfire Faire), 新生祭 (The Rising), 守護天節 (All Saints'
  Wake) and 星芒祭 (Starlight Celebration). The background follows your system's light or
  dark setting; buttons and links take the festival's colour.

You choose a festival yourself. The launcher does not switch to one by date, and a festival stays
until you pick another theme.

A festival also adds line drawings: small motifs around the window, a large one on the corner of
the login card, and a scene behind the login fields. The scene shows only while you can log in, not
during a download or while the game runs. The drawings are made for Aetheryte and contain no images
from the game.

## Differences between systems

- On macOS 26 the title bar and the sides of the news banner have no drawings, because the banner
  fills the top of the window.
- On Windows the main text of the dark game themes stays white.
- On Linux, light custom themes use a subtler hover effect on the launch button to keep its
  label readable. Pressing an event row uses the card’s text colour for its category.
- When high contrast is on in Windows or on the Linux desktop, its colours are used instead of the
  theme's.

## How the apps use a theme

The three apps read the same [colour catalogue](../core/src/theme.rs). General themes keep the
system colours, including the accent. Their swatches appear only in the theme list. Game themes
supply all the colours below. Festivals supply the accent, its text colour and the link colour
for each appearance.

| Colour | Where it goes |
| --- | --- |
| `window`, `card`, `field` | The window background, the cards and the login fields |
| `line`, `frame` | Lines around fields and between rows, and the outline of each card. `frame_width` sets its thickness in logical pixels. |
| `text`, `secondary` | Main text and quieter details such as the game version and the reCAPTCHA notice |
| `accent`, `on_accent` | The main button and the text on it |
| `link` | Links and festival drawings |
| `ok` | The green status icon when all worlds are up. Maintenance uses red. |

Each app uses its own controls. Only the three login fields use a [web page](../web/src/app.css).
The app supplies its font, colours and field size. A focused field has a ring on macOS and Linux
and an underline on Windows.

| Control | macOS (SwiftUI) | Windows (WinUI 3) | Linux (GTK and libadwaita) |
| --- | --- | --- | --- |
| Region and world status | Toolbar menu and popover | Title bar menu and flyout | Header bar menu and popover |
| 啟動遊戲 (Start Game) and more options | Prominent button and menu | Two adjoining buttons, the second opening a menu | Split button |
| Settings | Tabs with grouped forms | Navigation view with rows of settings | Preferences dialog |

## Checking a design change

The core tests check contrast against the catalogue colours and sample system backgrounds.
They require at least 4.5:1 for text and 3:1 for the green status icon. Check the actual window
on macOS 15 and 26, Windows and Linux too.

| Try | What to look for |
| --- | --- |
| Open at 1200 × 860, shrink the window and widen it again | The banner stays above the news on the left and the login card on the right. Only whole news rows fit, without scrolling. The last row ends level with the card. |
| Switch the system between light and dark | Follow system and festivals change with it. Light, Dark and the four game themes stay fixed. |
| Open 官方網站 (Official sites) in light and dark mode on macOS | The crystal stays white over the banner on macOS 26. On macOS 15 it is black on a light toolbar and white on a dark one. |
| Download a game patch on macOS | The progress bar stays in place as the speed and time remaining appear or change. |
| Try each game theme, then a festival in both appearances. Close settings. | The fields match the card, focus stays visible, errors stay legible when the fields dim, and the festival drawings reappear in place. |
| Go from login to a download and then to a running game | At login the account menu sits above the fields and the version above the button. Progress is centred. The festival scene disappears when the fields do, but the large corner motif stays. |
| Turn on high contrast on Windows or Linux | System colours take over. Check the fields, links and button labels as well as the rest of the window. |
