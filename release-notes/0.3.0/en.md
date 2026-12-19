# 0.3.0

- Redesigned launchers on macOS, Windows and Linux; the Linux launcher now uses GTK 4 and libadwaita
- The home page shows news, event banners and world status
- A redesigned login page
- A new app icon
- The game installs into a folder that holds only an official launcher that has not downloaded it yet
- Launcher updates: a notice appears in the title bar when a new version is out; on macOS and with the Windows installers, updates download in the background and install on restart or quit
- Update manifests carry Ed25519 and SLH-DSA signatures, and both must verify before anything installs
- Slim and portable Windows builds: the slim build uses the installed Windows App Runtime, and the portable build keeps its settings in a data folder beside the app
- deb, rpm and AUR packages for Linux, and a ZIP download for macOS
- The About page shows the full version
