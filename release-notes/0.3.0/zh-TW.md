# 0.3.0

- 重新設計 macOS、Windows 與 Linux 的啟動器，Linux 版改用 GTK 4 與 libadwaita
- 首頁會顯示最新消息、活動橫幅與伺服器狀態
- 重新設計登入頁面
- 換上新的 App 圖示
- 遊戲資料夾裡只有官方啟動器、還沒下載遊戲時，也可以直接在那裡安裝遊戲
- 新增自動更新：有新版本時，標題列會出現提示；macOS 與 Windows 安裝版可以在背景下載，重新啟動或結束時自動安裝
- 更新檔同時以 Ed25519 與 SLH-DSA 簽章，兩個都驗證通過才會安裝
- Windows 新增精簡版與免安裝版：精簡版使用系統已安裝的 Windows App Runtime，免安裝版把設定存在程式旁的 data 資料夾
- Linux 新增 deb、rpm 與 AUR 套件，macOS 新增 ZIP 下載
- 關於頁面會顯示完整版本號
