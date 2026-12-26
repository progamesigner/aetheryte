# 0.6.1

- macOS 版と Linux 版でゲームモードを既定で有効にしました。設定の「グラフィック」から切り替えられます。
- macOS 版では Wine を軽量なゲームアプリ（`FINAL FANTASY XIV.app`）経由で起動し、フルスクリーン時に macOS のゲームモードを有効にできるようにしました。
- Linux 版ではゲームの起動中にデスクトップの GameMode ポータル（`org.freedesktop.portal.GameMode`、利用できない場合は `com.feralinteractive.GameMode`）へプロセスを登録し、終了時に解除します。
