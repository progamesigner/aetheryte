# dmgbuild settings for the Aetheryte disk image; `cargo xtask dist macos` passes the -D values.
import os.path

application = defines["app"]  # noqa: F821

format = "UDZO"
files = [application]
symlinks = {"Applications": "/Applications"}
icon = os.path.join(application, "Contents", "Resources", "AppIcon.icns")

# background@2x.png beside it is picked up for Retina displays.
background = defines["background"]  # noqa: F821
window_rect = ((200, 200), (660, 400))
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
default_view = "icon-view"
show_icon_preview = False
icon_size = 128
text_size = 12
label_pos = "bottom"
# Centres must match the arrow and text drawn in background.svg.
icon_locations = {os.path.basename(application): (165, 190), "Applications": (495, 190)}
