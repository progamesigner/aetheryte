# 0.6.1

- macOS 和 Linux 版預設啟用遊戲模式，並可在設定的「圖形」區塊中手動開關。
- macOS 版改由輕量遊戲應用程式（`FINAL FANTASY XIV.app`）包裝並啟動 Wine，讓全螢幕遊玩時能自動觸發 macOS 遊戲模式。
- Linux 版於遊戲啟動時透過桌面 GameMode Portal（`org.freedesktop.portal.GameMode`，找不到時退回 `com.feralinteractive.GameMode`）註冊遊戲行程，並在遊戲結束時解除註冊。
