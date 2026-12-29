use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gdk, gio, glib};

use crate::words::{live, t, tf};

type Document = (String, String, String, String, u64);
type Cache = Rc<RefCell<HashMap<String, Result<String, ()>>>>;

fn word(value: &str) -> String {
    match value {
        "licenses.rust" => t("licenses.rust").into(),
        "licenses.notices" => t("licenses.notices").into(),
        _ => value.into(),
    }
}

fn root() -> PathBuf {
    let binary = std::env::current_exe().unwrap_or_default();
    let beside = binary.parent().unwrap_or(Path::new(".")).join("licenses");
    [
        beside.clone(),
        PathBuf::from("/app/share/licenses/com.progamesigner.Aetheryte"),
        PathBuf::from("/usr/share/licenses/aetheryte"),
        PathBuf::from("/usr/share/licenses/aetheryte-bin"),
    ]
    .into_iter()
    .find(|path| path.join("list.json").is_file())
    .unwrap_or(beside)
}

pub fn view() -> gtk::Box {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::new(None);
    title.add_css_class("heading");
    live(&title, |label| label.set_label(t("licenses.title")));
    let count = gtk::Label::new(None);
    count.add_css_class("dim-label");
    heading.append(&title);
    heading.append(&count);
    let search = gtk::Entry::new();
    search.set_width_chars(27);
    search.set_hexpand(true);
    search.set_icon_from_icon_name(
        gtk::EntryIconPosition::Primary,
        Some("system-search-symbolic"),
    );
    search.set_icon_from_icon_name(
        gtk::EntryIconPosition::Secondary,
        Some("edit-clear-symbolic"),
    );
    live(&search, |entry| {
        entry.set_placeholder_text(Some(t("licenses.search")));
        entry.set_icon_tooltip_text(gtk::EntryIconPosition::Secondary, Some(t("licenses.clear")));
    });
    search.connect_icon_press(|entry, position| {
        if position == gtk::EntryIconPosition::Secondary {
            entry.set_text("");
        }
    });
    let toolbar = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(2)
        .min_children_per_line(1)
        .column_spacing(12)
        .row_spacing(8)
        .build();
    toolbar.insert(&heading, -1);
    toolbar.insert(&search, -1);
    body.append(&toolbar);
    let status = gtk::Label::builder().wrap(true).build();
    body.append(&status);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(200)
        .vexpand(true)
        .child(&list)
        .build();
    body.append(&scroll);
    let folder = root();
    let files: Rc<RefCell<Option<Vec<Document>>>> = Rc::new(RefCell::new(None));
    let failed = Rc::new(Cell::new(false));
    let cache: Cache = Rc::new(RefCell::new(HashMap::new()));
    let redraw = Rc::new({
        let search = search.downgrade();
        let files = files.clone();
        let folder = folder.clone();
        let status = status.clone();
        let failed = failed.clone();
        move || {
            let Some(search) = search.upgrade() else {
                return;
            };
            let query = search.text().trim().to_lowercase();
            search.set_icon_from_icon_name(
                gtk::EntryIconPosition::Secondary,
                if query.is_empty() {
                    None
                } else {
                    Some("edit-clear-symbolic")
                },
            );
            while let Some(row) = list.first_child() {
                list.remove(&row);
            }
            let files = files.borrow();
            let mut shown = 0;
            if let Some(files) = files.as_ref() {
                for file in files {
                    if query.is_empty()
                        || [word(&file.0), file.1.clone(), word(&file.2), file.3.clone()]
                            .iter()
                            .any(|value| value.to_lowercase().contains(&query))
                    {
                        list.append(&row(file, &folder, &cache));
                        shown += 1;
                    }
                }
            }
            count.set_label(&tf("licenses.count", &[("n", &shown.to_string())]));
            status.set_visible(files.is_none() || shown == 0);
            status.set_label(t(if failed.get() {
                "licenses.failed"
            } else if files.is_none() {
                "licenses.loading"
            } else {
                "licenses.empty"
            }));
            scroll.vadjustment().set_value(0.0);
        }
    });
    search.connect_changed({
        let redraw = redraw.clone();
        move |_| redraw()
    });
    let language_redraw = Rc::downgrade(&redraw);
    live(&search, move |_| {
        if let Some(redraw) = language_redraw.upgrade() {
            redraw();
        }
    });
    glib::spawn_future_local(async move {
        let result = gio::File::for_path(folder.join("list.json"))
            .load_contents_future()
            .await;
        let parsed = result
            .ok()
            .and_then(|(contents, _)| serde_json::from_slice(&contents).ok());
        if let Some(parsed) = parsed {
            *files.borrow_mut() = Some(parsed);
            redraw();
        } else {
            failed.set(true);
            redraw();
        }
    });
    body
}

fn row(document: &Document, folder: &Path, cache: &Cache) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .title(format!("{} {}", word(&document.0), document.1))
        .subtitle(&document.3)
        .use_markup(false)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name("text-x-generic-symbolic"));
    let license = gtk::Label::new(Some(&word(&document.2)));
    license.add_css_class("dim-label");
    license.add_css_class("caption");
    license.set_max_width_chars(22);
    license.set_ellipsize(gtk::pango::EllipsizeMode::End);
    license.set_tooltip_text(Some(&word(&document.2)));
    row.add_suffix(&license);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.set_margin_top(12);
    body.set_margin_bottom(12);
    body.set_margin_start(12);
    body.set_margin_end(12);
    row.add_row(&body);
    let loaded = Cell::new(false);
    let cache = cache.clone();
    let document = document.clone();
    let file = folder.join(&document.3);
    row.connect_expanded_notify(move |row| {
        if !row.is_expanded() || loaded.replace(true) {
            return;
        }
        let cache = cache.clone();
        let document = document.clone();
        let file = file.clone();
        let body = body.clone();
        let loading = gtk::Label::new(Some(t("licenses.loading")));
        body.append(&loading);
        glib::spawn_future_local(async move {
            let cached = cache.borrow().get(&document.3).cloned();
            let text = if let Some(cached) = cached {
                cached
            } else {
                gio::File::for_path(file)
                    .load_contents_future()
                    .await
                    .map_err(|_| ())
                    .and_then(|(bytes, _)| String::from_utf8(bytes.to_vec()).map_err(|_| ()))
            };
            cache.borrow_mut().insert(document.3.clone(), text.clone());
            match text {
                Ok(text) => {
                    body.remove(&loading);
                    let view = gtk::TextView::builder()
                        .editable(false)
                        .cursor_visible(true)
                        .monospace(true)
                        .wrap_mode(gtk::WrapMode::WordChar)
                        .top_margin(12)
                        .bottom_margin(12)
                        .left_margin(12)
                        .right_margin(12)
                        .build();
                    view.buffer().set_text(&text);
                    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    let size = gtk::Label::new(Some(&glib::format_size(document.4)));
                    size.add_css_class("dim-label");
                    size.set_hexpand(true);
                    size.set_xalign(0.0);
                    header.append(&size);
                    let copy = gtk::Button::with_label(t("licenses.copy"));
                    copy.add_css_class("flat");
                    copy.connect_clicked({
                        let view = view.clone();
                        move |button| {
                            let provider = gdk::ContentProvider::for_value(&text.to_value());
                            if view.clipboard().set_content(Some(&provider)).is_ok() {
                                button.set_label(t("licenses.copied"));
                                let button = button.downgrade();
                                glib::timeout_add_local_once(
                                    std::time::Duration::from_millis(1500),
                                    move || {
                                        if let Some(button) = button.upgrade() {
                                            button.set_label(t("licenses.copy"));
                                        }
                                    },
                                );
                            } else {
                                let buffer = view.buffer();
                                buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
                                view.grab_focus();
                                button.set_label(t("licenses.selected"));
                            }
                        }
                    });
                    header.append(&copy);
                    body.append(&header);
                    body.append(
                        &gtk::ScrolledWindow::builder()
                            .hscrollbar_policy(gtk::PolicyType::Never)
                            .min_content_height(200)
                            .max_content_height(200)
                            .propagate_natural_height(true)
                            .child(&view)
                            .build(),
                    );
                }
                Err(()) => loading.set_label(t("licenses.failed")),
            }
        });
    });
    row
}
