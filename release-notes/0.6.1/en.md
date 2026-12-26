# 0.6.1

- Enable Game Mode by default on macOS and Linux, with a switch under Graphics settings to turn it off.
- Launch Wine through a minimal game app bundle on macOS so macOS can activate Game Mode when the game runs full-screen.
- Register the running game with the desktop’s GameMode portal on Linux (`org.freedesktop.portal.GameMode`, falling back to `com.feralinteractive.GameMode`) and unregister it when the game exits.
