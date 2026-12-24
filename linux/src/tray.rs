//! The StatusNotifierItem that lives as long as the app; its menu comes from logic::tray_menu.
use std::path::{Path, PathBuf};

use ksni::blocking::TrayMethods;
use relm4::gtk::{gdk_pixbuf::Pixbuf, glib};

use crate::app::{APP_ID, Msg};
use crate::logic::{Phase, TrayEntry, tray_menu};
use crate::words::t;

const ICON: &str = "com.progamesigner.Aetheryte-symbolic";
/// Neutral grey for the fallback pixmap, readable on light and dark panels alike.
const FALLBACK_RGB: [u8; 3] = [0xbe, 0xbe, 0xbe];

pub struct Tray {
    input: relm4::Sender<Msg>,
    theme_path: String,
    pixmap: Vec<ksni::Icon>,
    pub phase: Phase,
    pub after_game: bool,
    pub window_visible: bool,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        APP_ID.into()
    }

    fn title(&self) -> String {
        "Aetheryte".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    // Named so the panel recolours the symbolic icon; the pixmap only when no theme has it.
    fn icon_name(&self) -> String {
        ICON.into()
    }

    fn icon_theme_path(&self) -> String {
        self.theme_path.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixmap.clone()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.input.emit(Msg::TrayToggle);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        tray_menu(self.phase, self.after_game, self.window_visible)
            .into_iter()
            .map(|entry| match entry {
                TrayEntry::Status(text) => StandardItem {
                    label: text.into(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                TrayEntry::Toggle { label, .. } => StandardItem {
                    label: label.into(),
                    activate: Box::new(|tray: &mut Self| tray.input.emit(Msg::TrayToggle)),
                    ..Default::default()
                }
                .into(),
                TrayEntry::Separator => ksni::MenuItem::Separator,
                TrayEntry::Quit => StandardItem {
                    label: t("app.quit").into(),
                    activate: Box::new(|tray: &mut Self| tray.input.emit(Msg::Quit)),
                    ..Default::default()
                }
                .into(),
            })
            .collect()
    }

    fn watcher_online(&self) {
        self.input.emit(Msg::TrayAvailable(true));
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.input.emit(Msg::TrayAvailable(false));
        // Keep serving: the panel may come back (a shell restart, an extension turned on again).
        true
    }
}

pub type Handle = ksni::blocking::Handle<Tray>;

/// Registers the icon off the UI thread; reports Tray(Some) or Tray(None) when there is no panel.
pub fn spawn(input: relm4::Sender<Msg>, window_visible: bool) {
    let (theme_path, installed) = icon_theme();
    let tray = Tray {
        input: input.clone(),
        theme_path,
        pixmap: if installed {
            Vec::new()
        } else {
            fallback_pixmap()
        },
        phase: Phase::Idle,
        after_game: false,
        window_visible,
    };
    std::thread::spawn(move || {
        // A Flatpak may not own the StatusNotifierItem-PID-ID name.
        let sandboxed = Path::new("/.flatpak-info").exists();
        let handle = tray.disable_dbus_name(sandboxed).spawn().ok();
        input.emit(Msg::Tray(handle));
    });
}

/// Where the panel finds the named icon: beside the binary (tarball), or an installed theme.
fn icon_theme() -> (String, bool) {
    let file = Path::new("hicolor/symbolic/apps").join(format!("{ICON}.svg"));
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("share/icons")));
    if let Some(icons) = beside.filter(|icons| icons.join(&file).is_file()) {
        return (icons.to_string_lossy().into_owned(), true);
    }
    let installed = std::iter::once(glib::user_data_dir())
        .chain(glib::system_data_dirs())
        .any(|dir: PathBuf| dir.join("icons").join(&file).is_file());
    (String::new(), installed)
}

fn fallback_pixmap() -> Vec<ksni::Icon> {
    [22, 32, 48]
        .into_iter()
        .filter_map(|size| {
            let path = format!("/com/progamesigner/Aetheryte/icons/symbolic/apps/{ICON}.svg");
            let pixbuf = Pixbuf::from_resource_at_scale(&path, size, size, true).ok()?;
            let pixbuf = pixbuf.add_alpha(false, 0, 0, 0).ok()?;
            let bytes = pixbuf.read_pixel_bytes();
            let stride = pixbuf.rowstride() as usize;
            let (width, height) = (pixbuf.width(), pixbuf.height());
            let mut data = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let alpha = bytes[y * stride + x * 4 + 3];
                    // ARGB32 in network byte order; the shape is kept, the colour replaced.
                    data.push(alpha);
                    data.extend_from_slice(&FALLBACK_RGB);
                }
            }
            Some(ksni::Icon {
                width,
                height,
                data,
            })
        })
        .collect()
}
