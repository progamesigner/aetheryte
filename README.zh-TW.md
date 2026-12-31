# Aetheryte

[English](README.md) · 繁體中文

Aetheryte 是《FINAL FANTASY XIV》的非官方啟動器，Windows、macOS 和 Linux 都能用。它會安裝和更新遊戲、幫你登入，然後啟動遊戲。在 macOS 和 Linux 上，它也會下載遊戲執行時需要的 Wine 或 Proton。你可以把多個帳號存在系統的鑰匙圈裡，也可以透過自己選的資料夾，在不同電腦之間同步角色設定。

目前只支援台灣版（繁體中文版）。介面有繁體中文、英文和日文，預設跟隨系統，也可以[自己選](docs/languages.md)。

## 安裝

到[最新版本](https://github.com/progamesigner/aetheryte/releases/latest)下載適合你系統的檔案。這些檔案沒有程式碼簽章，所以每個系統都要多做一個步驟。

**Windows 10 版本 2004 以上，x64。** 三種檔案選一種：

- `aetheryte-<version>-windows-x64-setup.exe`：安裝給目前的使用者，不需要系統管理員權限，需要的東西都包在裡面。
- `aetheryte-<version>-windows-x64-setup-slim.exe`：檔案比較小，但電腦要先裝好 [Windows App Runtime](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads)。沒裝的話，啟動器會提醒你，並附上下載連結。
- `aetheryte-<version>-windows-x64-portable.zip`：免安裝，解壓縮到任何地方，執行 `Aetheryte.exe` 就好。裡面的 `data` 資料夾代表這是免安裝版，設定也存在那裡。`-portable-slim.zip` 內容相同，但和精簡版安裝程式一樣，使用電腦上已安裝的 Runtime。

SmartScreen 可能會跳出一次警告，選「其他資訊」，再選「仍要執行」。如果電腦上還有 0.1.0 的 MSIX 版，請先到 Windows 的「設定」移除。

**macOS 15 以上，Apple 晶片。** 打開 DMG，把 Aetheryte 拖進「應用程式」；或是解壓縮 ZIP，再把 app 移過去。接著執行這行指令，Gatekeeper 才會讓它開啟：

```sh
xattr -dr com.apple.quarantine /Applications/Aetheryte.app
```

遊戲預設透過 Rosetta 2 執行，可以在設定裡更改。還沒安裝 Rosetta 的話，請執行 `softwareupdate --install-rosetta`。macOS 27 以上也可以不裝，啟動器第一次執行時會自動改用 ARM64EC（實驗性）。

**Linux，x86_64。** Flatpak 版自帶需要的函式庫，Flatpak 會從 Flathub 下載 GNOME 49 runtime。

```sh
flatpak install --user aetheryte-<version>-linux-x86_64.flatpak
```

`.deb`、`.rpm` 和 `tar.gz` 則使用發行版提供的 GTK 4、libadwaita 1.8 以上和 WebKitGTK 6，另外還需要 Python 3 和 tar。套件用 `sudo apt install ./aetheryte_<version>-1_amd64.deb` 或 `sudo dnf install ./aetheryte-<version>-1.x86_64.rpm` 安裝；`tar.gz` 則解壓縮到一個獨立的資料夾，在裡面執行 `./aetheryte`。

## 啟動遊戲

你需要一個台灣版的遊戲帳號，而且已經設定好一次性密碼。登入時一定要輸入 6 位數的一次性密碼。

1. 打開 Aetheryte。在 macOS 和 Linux 上，第一次啟動會下載遊戲執行時需要的相容層：macOS 約 100 MB，Linux 約 600 MB。每個下載的檔案都要先符合啟動器內建的 SHA-256，啟動器才會解壓縮。
2. 告訴啟動器遊戲在哪裡。啟動器會先建議官方安裝程式使用的位置，也就是使用者應用程式資料夾裡的 `FINAL FANTASY XIV TC`。如果遊戲裝在別的地方，打開「設定」，到「遊戲」的「遊戲資料夾」，選擇包含 `game` 的那個資料夾。
3. 如果那個資料夾是空的，按鈕會顯示「安裝遊戲」，按鈕上方會說明要下載多少、安裝後佔多少空間。按下去就開始安裝。安裝到一半中斷也沒關係，下次會從中斷的地方繼續。
4. 啟動器會確認遊戲版本，有修補檔就先下載並套用。完成後，按鈕會變成「啟動遊戲」。
5. 輸入電子郵件、密碼和一次性密碼，按「啟動遊戲」。和官方啟動器一樣，登入前會先經過 reCAPTCHA 驗證，有時會要你選圖片。

遊戲視窗出現後，啟動器會收到通知區域或選單列。Linux 桌面如果沒有系統匣，啟動器就會留在畫面上。結束遊戲後，啟動器會自己關閉。如果中途出錯，它會回到畫面上告訴你原因。

## 日常使用

- **帳號。** 登入成功後，啟動器會記住電子郵件。在設定的「帳號」裡還可以儲存密碼，也可以開啟「讓 Aetheryte 產生一次性密碼」。兩者都存在系統的鑰匙圈。開啟一次性密碼之前，請先讀 [Accounts](docs/accounts.md)：開啟後，登入需要的兩樣東西都會放在同一台電腦上。
- **設定檔。** 每個設定檔有自己的按鍵、介面與角色設定。可以在設定裡選，也可以在啟動時加上 `--profile main`，或用連結 `aetheryte://launch?profile=main` 指定。
- **同步。** 把「同步資料夾」設在 iCloud Drive、Dropbox 這類會在電腦之間同步的資料夾裡。啟動器會在登入前從那裡取回角色設定，遊戲結束後再存回去。
- **最新消息和伺服器狀態。** 首頁會顯示官方的最新消息和公告，標題列可以看各伺服器的狀態。
- **語言。** 在設定的「一般」可以切換繁體中文、英文和日文，選了就立刻生效。
- **主題。** 在設定的「一般」可以選淺色或深色、遊戲內建的四種介面配色，或九個遊戲節慶。預設會跟隨系統。
- **啟動器更新。** 有新版本時，標題列會出現提示。macOS 版和 Windows 安裝版可以直接下載並安裝更新。

## 文件

下面這些文件目前只有英文。

| 我想要… | 從這裡開始 |
|---|---|
| 儲存密碼或一次性密碼金鑰，並了解有什麼風險 | [Accounts](docs/accounts.md) |
| 把遊戲設定分成幾份，或在兩台電腦上用同一份 | [Profiles and sync](docs/profiles-and-sync.md) |
| 更換啟動器的語言 | [Languages](docs/languages.md) |
| 更換啟動器的配色 | [Themes](docs/themes.md) |
| 限制幀率，或在 Mac 上更換解析度 | [Graphics settings](docs/graphics.md) |
| 找到我的設定、遊戲紀錄檔，或 Wine 和 Proton 的檔案 | [Files and the compatibility layer](docs/files.md) |
| 了解啟動器怎麼驗證更新，或手動更新 | [Launcher updates](docs/updates.md) |
| 建置啟動器、執行檢查，或不用真的遊戲來試更新流程 | [Development](docs/development.md) |
| 發布自己建置的版本，並為更新簽章 | [Releasing](docs/releasing.md) |
| 用 AI 程式助理修改程式碼 | [AGENTS.md](AGENTS.md) |

## 開發

核心是 `core/` 裡的 Rust 函式庫，由三個原生 app 共用：`windows/`（WinUI 3）、`macos/`（SwiftUI）和 `linux/`（GTK 4 與 libadwaita）。登入表單是 `web/` 裡的一個網頁，三個 app 都會嵌入它。取得原始碼後，裝好 Rust 和 [Bun](https://bun.sh)，就能執行這些檢查：

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cd web && bun install --frozen-lockfile && bun x biome ci . && bun run test
```

`cargo xtask macos`、`cargo xtask windows` 和 `cargo xtask linux` 分別在各自的系統上建置 app。[Development](docs/development.md) 列出每個平台需要的工具和要執行的檢查。

## 授權

[MIT License](LICENSE) 只涵蓋 Aetheryte 自己的程式碼。FINAL FANTASY XIV 的素材、修補檔、遊戲資料和商標，屬於 Square Enix 及各自的權利人。遊戲在各地區的使用條款仍然適用。

Aetheryte 會另外下載下列工具。

- macOS：[ffxiv-wine](https://github.com/PlusoneChiang/ffxiv-wine/blob/main/LICENSE) 採用 GPL-3.0。
- Linux：[umu-launcher](https://github.com/Open-Wine-Components/umu-launcher/blob/main/LICENSE) 採用 GPL-3.0。[GE-Proton](https://github.com/GloriousEggroll/proton-ge-custom/blob/GE-Proton11-16/LICENSE) 中 [Proton 最上層的檔案](https://github.com/GloriousEggroll/proton-ge-custom/blob/GE-Proton11-16/LICENSE.proton)採用 BSD-3-Clause。

隨附的元件、相依套件，以及 [Steam Linux Runtime](https://github.com/ValveSoftware/steam-runtime/blob/master/COPYING) 裡的各個套件，各自適用原本的授權。
