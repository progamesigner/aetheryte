//! Builds the main window and the preferences dialog; the flow in `app.rs` fills them in.

use relm4::RelmWidgetExt;
use relm4::adw::{self, prelude::*};
use relm4::gtk::{self, gdk, gio, glib, gsk};

use std::cell::RefCell;
use std::rc::Rc;

use aetheryte_core::feeds::NewsCategory;
use aetheryte_core::graphics::Graphics;
use aetheryte_core::scatter::{self, Layout, Rect, Spot};
use aetheryte_core::secrets::SecretKind;
use aetheryte_core::text::{Language, Message};
use aetheryte_core::theme::{Art, Group, THEMES, Theme};

use crate::app::{AccountForm, AccountPart, Folder, Msg};
use crate::config::Account;
use crate::words::{live, t, tf};

const CSS: &str = "
.hero-frame { border-radius: 12px; }
.hero { background: color-mix(in srgb, var(--window-fg-color) 7%, transparent); }
.banner-slide { padding: 0; border-radius: 0; }
.banner-controls { border-radius: 999px; padding: 2px 4px 2px 10px; background: rgba(0, 0, 0, 0.45); color: white; }
.login-card { padding: 16px; }
.news-row { min-height: 42px; padding: 0 14px; }
.news-tag { font-weight: 700; font-size: 0.87em; }
.news-tag.dim-label { opacity: 1; }
.numeric { font-feature-settings: \"tnum\"; }
.elapsed { font-size: 26px; font-weight: 800; font-feature-settings: \"tnum\"; }
.running-badge { min-width: 56px; min-height: 56px; border-radius: 28px; margin-bottom: 8px;
  color: var(--success-color); background: color-mix(in srgb, var(--success-bg-color) 18%, transparent); }
.world-row { min-height: 36px; }
.site-item { min-height: 32px; padding: 0 12px; font-weight: normal; }
.region-row { min-height: 34px; padding: 0 6px; }
.update-pill { border-radius: 999px; padding: 0 12px 0 10px; color: var(--accent-color);
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent-bg-color) 55%, transparent); }
.update-pill.folded { padding: 0 8px; box-shadow: none; }
.update-dot { min-width: 6px; min-height: 6px; border-radius: 3px; background: var(--accent-bg-color); }
.update-badge { min-width: 40px; min-height: 40px; border-radius: 8px;
  background: var(--accent-bg-color); color: var(--accent-fg-color); }
.theme-art { color: var(--accent-color); }
.theme-card { padding: 8px; }
.theme-card:checked { box-shadow: inset 0 0 0 2px var(--accent-color); }
.theme-swatch { border-radius: 5px; }
.update-notes-fade { min-height: 32px; background: linear-gradient(to bottom, transparent, var(--popover-bg-color)); }
";

pub struct Widgets {
    pub toasts: adw::ToastOverlay,
    pub banner: adw::Banner,
    pub worlds: gtk::MenuButton,
    pub world_list: gtk::Box,
    pub worlds_updated: gtk::Label,
    pub hero: gtk::Overlay,
    pub slides: gtk::Stack,
    pub carousel: adw::Carousel,
    /// Arrows, dots and pause; shown only with more than one banner.
    pub banner_controls: [gtk::Widget; 3],
    pub categories: adw::ToggleGroup,
    pub news_frame: gtk::ScrolledWindow,
    pub news: gtk::ListBox,
    pub avatar: adw::Avatar,
    pub account: gtk::Label,
    /// Opens the account menu: each account, then 新增帳號… and 管理帳號….
    pub account_button: gtk::MenuButton,
    pub stack: gtk::Stack,
    pub web: webkit6::WebView,
    /// Holds the page to its own height; alone, the web view never shrinks again.
    pub web_height: adw::Clamp,
    pub progress_title: gtk::Label,
    pub spinner: adw::Spinner,
    pub bar: gtk::ProgressBar,
    pub progress_left: gtk::Label,
    pub progress_right: gtk::Label,
    pub elapsed: gtk::Label,
    pub pid: gtk::Label,
    pub running_hint: gtk::Label,
    pub conflicts: gtk::Box,
    pub choices: Vec<(String, gtk::CheckButton, gtk::CheckButton)>,
    pub version: gtk::Label,
    /// The festival drawing under the fields, and its small ones beside the window title.
    pub festival: Festival,
    /// The current theme's colours, over the app's own style sheet.
    pub theme_css: gtk::CssProvider,
    pub action: adw::SplitButton,
    pub update: Update,
    pub prefs: Option<Prefs>,
}

impl Widgets {
    /// Rebuilds the account menu; `current` is the picked account's id, empty for none.
    pub fn set_accounts<'a>(&self, accounts: impl Iterator<Item = &'a Account>, current: &str) {
        let menu = gio::Menu::new();
        let choices = gio::Menu::new();
        for account in accounts {
            append_target(&choices, account.label(), "app.account", &account.id);
        }
        menu.append_section(None, &choices);
        menu.append_section(
            None,
            &menu_of(&[
                (t("account.add_more"), "app.new-account"),
                (t("account.manage"), "app.manage-accounts"),
            ]),
        );
        self.account_button.set_menu_model(Some(&menu));
        if let Some(action) = relm4::main_application()
            .lookup_action("account")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_state(&current.to_variant());
        }
    }
}

/// The header bar's update pill and its popover; Linux only points the way, it never installs.
pub struct Update {
    pub pill: gtk::MenuButton,
    pub popover: gtk::Popover,
    pub label: gtk::Label,
    pub dot: gtk::Box,
    pub title: gtk::Label,
    pub subtitle: gtk::Label,
    pub notes: gtk::Box,
    pub notes_scroll: gtk::ScrolledWindow,
    pub note: gtk::Label,
    pub action: gtk::Button,
}

pub struct Prefs {
    pub dialog: adw::PreferencesDialog,
    pub game: adw::ActionRow,
    pub sync: adw::ActionRow,
    /// When a profile syncs; behind an info button rather than inline.
    pub sync_hint: gtk::Label,
    pub buttons: Vec<gtk::Button>,
    pub clear: gtk::Button,
    pub user_dir: adw::ActionRow,
    pub restore_user_dir: gtk::Button,
    pub profile_button: gtk::MenuButton,
    pub profile_info: gtk::Label,
    /// prefs.profile: string state, the current profile ("" is 預設).
    pub profile_action: gio::SimpleAction,
    pub update_row: adw::ActionRow,
    pub update_button: gtk::Button,
    pub update_label: gtk::Label,
    pub update_spinner: adw::Spinner,
    pub accounts_page: adw::PreferencesPage,
    pub accounts_group: adw::PreferencesGroup,
    /// The rows set_accounts added, so the next call can take them out.
    pub account_rows: RefCell<Vec<adw::ActionRow>>,
}

impl Prefs {
    /// One row per account: name, email and whether its password is saved, with its edit menu and remove.
    pub fn set_accounts(&self, input: &relm4::Sender<Msg>, accounts: &[&Account]) {
        for row in self.account_rows.borrow_mut().drain(..) {
            self.accounts_group.remove(&row);
        }
        let mut rows = self.account_rows.borrow_mut();
        if accounts.is_empty() {
            let row = adw::ActionRow::builder()
                .title(t("account.none"))
                .subtitle(t("account.none_about"))
                .build();
            self.accounts_group.add(&row);
            rows.push(row);
        }
        for account in accounts {
            let saved = if account.saved_password {
                t("account.password_saved")
            } else {
                t("account.password_unsaved")
            };
            let otp = if account.saved_totp {
                t("totp.stored_note")
            } else {
                ""
            };
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(account.label()))
                .subtitle(glib::markup_escape_text(&format!(
                    "{} · {saved}{otp}",
                    account.email
                )))
                .build();
            let parts = gio::Menu::new();
            for (label, action) in [
                (t("account.edit"), "prefs.account-name"),
                (
                    if account.saved_password {
                        t("account.password_change")
                    } else {
                        t("account.password_save")
                    },
                    "prefs.account-password",
                ),
                (
                    if account.saved_totp {
                        t("totp.key_update")
                    } else {
                        t("totp.generate")
                    },
                    "prefs.account-totp",
                ),
            ] {
                append_target(&parts, &format!("{label}…"), action, &account.id);
            }
            let edit = gtk::MenuButton::builder()
                .icon_name("document-edit-symbolic")
                .menu_model(&parts)
                .tooltip_text(t("common.edit"))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            edit.update_property(&[gtk::accessible::Property::Label(&tf(
                "common.edit_named",
                &[("name", account.label())],
            ))]);
            let id = account.id.clone();
            let remove = icon_button(input, "user-trash-symbolic", move || {
                Msg::AskRemoveAccount(id.clone())
            });
            remove.set_tooltip_text(Some(t("common.remove")));
            remove.update_property(&[gtk::accessible::Property::Label(&tf(
                "common.remove_named",
                &[("name", account.label())],
            ))]);
            row.add_suffix(&edit);
            row.add_suffix(&remove);
            self.accounts_group.add(&row);
            rows.push(row);
        }
    }

    /// Rebuilds the picker: 預設 and each profile, then adding, renaming and deleting them.
    pub fn set_profiles(&self, names: &[String], current: Option<&str>) {
        let menu = gio::Menu::new();
        let choices = gio::Menu::new();
        for (label, value) in std::iter::once((t("common.default"), ""))
            .chain(names.iter().map(|n| (n.as_str(), n.as_str())))
        {
            append_target(&choices, label, "prefs.profile", value);
        }
        menu.append_section(None, &choices);
        let add = gio::Menu::new();
        add.append(Some(t("profile.new_more")), Some("prefs.new-profile"));
        for (label, action) in [
            (t("common.rename"), "prefs.rename-profile"),
            (t("common.delete"), "prefs.delete-profile"),
        ] {
            if names.is_empty() {
                break;
            }
            let each = gio::Menu::new();
            for name in names {
                append_target(&each, &format!("{name}…"), action, name);
            }
            add.append_submenu(Some(label), &each);
        }
        menu.append_section(None, &add);
        self.profile_button.set_menu_model(Some(&menu));
        self.profile_button
            .set_label(current.unwrap_or(t("common.default")));
        self.profile_action
            .set_state(&current.unwrap_or_default().to_variant());
    }
}

fn update_pill(input: &relm4::Sender<Msg>) -> Update {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.append(&gtk::Image::from_icon_name(
        "software-update-available-symbolic",
    ));
    let pill_label = label("", &["caption-heading"]);
    content.append(&pill_label);
    let dot = gtk::Box::builder()
        .css_classes(["update-dot"])
        .valign(gtk::Align::Start)
        .visible(false)
        .build();
    content.append(&dot);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_size_request(320, -1);
    body.set_margin_all(6);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let badge = gtk::Image::from_icon_name("software-update-available-symbolic");
    badge.add_css_class("update-badge");
    head.append(&badge);
    let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
    titles.set_valign(gtk::Align::Center);
    let title = label("", &["heading"]);
    title.set_xalign(0.0);
    let subtitle = label("", &["dim-label", "caption"]);
    subtitle.set_xalign(0.0);
    titles.append(&title);
    titles.append(&subtitle);
    head.append(&titles);
    body.append(&head);

    let notes_head = words("update.notes", &["dim-label", "caption-heading"]);
    notes_head.set_xalign(0.0);
    body.append(&notes_head);
    let notes = gtk::Box::new(gtk::Orientation::Vertical, 4);
    notes.set_margin_end(12);
    // Past 200 px the notes scroll, so the buttons below always stay in view.
    let notes_scroll = gtk::ScrolledWindow::builder()
        .child(&notes)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(200)
        .propagate_natural_height(true)
        .build();
    named(&notes_scroll, "update.notes");
    let fade = gtk::Box::builder()
        .css_classes(["update-notes-fade"])
        .valign(gtk::Align::End)
        .margin_end(12)
        .can_target(false)
        .visible(false)
        .build();
    let notes_view = gtk::Overlay::builder().child(&notes_scroll).build();
    notes_view.add_overlay(&fade);
    let adjustment = notes_scroll.vadjustment();
    let render_fade = move |a: &gtk::Adjustment| {
        fade.set_visible(a.value() + a.page_size() < a.upper() - 1.0);
    };
    adjustment.connect_changed(render_fade.clone());
    adjustment.connect_value_changed(render_fade);
    body.append(&notes_view);
    let full = link_button(input, "update.notes_full", || Msg::UpdateNotes);
    full.add_css_class("caption");
    full.set_halign(gtk::Align::Start);
    body.append(&full);

    let note = gtk::Label::builder()
        .wrap(true)
        .max_width_chars(40)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    body.append(&note);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    buttons.append(&text_button(input, "common.later", || Msg::UpdateLater));
    let action = action_button(input, || Msg::UpdateAction);
    action.add_css_class("suggested-action");
    buttons.append(&action);
    body.append(&buttons);

    let popover = gtk::Popover::builder().child(&body).build();
    let pill = gtk::MenuButton::builder()
        .child(&content)
        .css_classes(["update-pill"])
        .popover(&popover)
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    Update {
        pill,
        popover,
        label: pill_label,
        dot,
        title,
        subtitle,
        notes,
        notes_scroll,
        note,
        action,
    }
}

fn action_button(input: &relm4::Sender<Msg>, message: impl Fn() -> Msg + 'static) -> gtk::Button {
    let button = gtk::Button::builder().valign(gtk::Align::Center).build();
    let sender = input.clone();
    button.connect_clicked(move |_| sender.emit(message()));
    button
}

fn text_button(input: &relm4::Sender<Msg>, key: &'static str, message: fn() -> Msg) -> gtk::Button {
    let button = action_button(input, message);
    live(&button, move |button| button.set_label(t(key)));
    button
}

fn link_button(input: &relm4::Sender<Msg>, key: &'static str, message: fn() -> Msg) -> gtk::Button {
    let button = action_button(input, message);
    button.set_has_frame(false);
    button.add_css_class("accent");
    live(&button, move |button| {
        button.set_label(t(key));
        let name = tf(
            "common.opens_browser",
            &[("label", t(key).trim_end_matches(" ↗"))],
        );
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
    });
    button
}

fn icon_button(
    input: &relm4::Sender<Msg>,
    icon: &str,
    message: impl Fn() -> Msg + 'static,
) -> gtk::Button {
    let button = action_button(input, message);
    button.set_icon_name(icon);
    button.set_has_frame(false);
    button
}

/// An ⓘ button whose popover explains a row; the label is filled in by the caller.
fn info_button() -> (gtk::MenuButton, gtk::Label) {
    let text = gtk::Label::builder().wrap(true).max_width_chars(36).build();
    text.set_margin_all(6);
    let button = gtk::MenuButton::builder()
        .icon_name("help-about-symbolic")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .popover(&gtk::Popover::builder().child(&text).build())
        .build();
    tip(&button, "common.help");
    (button, text)
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    for class in classes {
        label.add_css_class(class);
    }
    label
}

/// A label that shows a key's text in the language in use.
fn words(key: &'static str, classes: &[&str]) -> gtk::Label {
    let label = label("", classes);
    live(&label, move |label| label.set_label(t(key)));
    label
}

pub fn conflict_change(change: Message) -> gtk::Label {
    let label = gtk::Label::builder().wrap(true).xalign(0.0).build();
    live(&label, move |label| {
        label.set_label(&crate::words::show(&change))
    });
    label
}

fn tip(widget: &impl IsA<gtk::Widget>, key: &'static str) {
    live(widget.upcast_ref::<gtk::Widget>(), move |widget| {
        widget.set_tooltip_text(Some(t(key)))
    });
}

/// The name a screen reader says.
fn named(widget: &impl IsA<gtk::Widget>, key: &'static str) {
    live(widget.upcast_ref::<gtk::Widget>(), move |widget| {
        widget.update_property(&[gtk::accessible::Property::Label(t(key))])
    });
}

fn titled(row: &impl IsA<adw::PreferencesRow>, key: &'static str) {
    live(row.upcast_ref::<adw::PreferencesRow>(), move |row| {
        row.set_title(t(key))
    });
}

fn preferences_page(key: &'static str, icon: &str) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder().icon_name(icon).build();
    live(&page, move |page| page.set_title(t(key)));
    page
}

fn preferences_group(title: &'static str, about: Option<&'static str>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    live(&group, move |group| {
        group.set_title(t(title));
        group.set_description(about.map(t));
    });
    group
}

fn append_target(menu: &gio::Menu, label: &str, action: &str, value: &str) {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(action), Some(&value.to_variant()));
    menu.append_item(&item);
}

fn menu_of(items: &[(&str, &str)]) -> gio::Menu {
    let menu = gio::Menu::new();
    for (title, action) in items {
        menu.append(Some(title), Some(action));
    }
    menu
}

pub fn install_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

pub fn build(
    root: &adw::ApplicationWindow,
    input: &relm4::Sender<Msg>,
    web: webkit6::WebView,
) -> Widgets {
    install_css();
    let theme_css = gtk::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &theme_css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&label("Aetheryte", &["title"])));

    let region = gtk::MenuButton::builder()
        .child(&{
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            content.append(&gtk::Image::from_icon_name(
                "preferences-desktop-locale-symbolic",
            ));
            content.append(&words("region.taiwan", &["heading"]));
            content
        })
        .always_show_arrow(true)
        .build();
    tip(&region, "region.title");
    live(&region, |region| {
        let name = tf("region.current", &[("name", t("region.taiwan"))]);
        region.update_property(&[gtk::accessible::Property::Label(&name)]);
    });
    let regions = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let mut group: Option<gtk::CheckButton> = None;
    for (index, name) in [
        "region.taiwan",
        "region.global",
        "region.korea",
        "region.china",
    ]
    .into_iter()
    .enumerate()
    {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.add_css_class("region-row");
        let radio = gtk::CheckButton::new();
        live(&radio, move |radio| radio.set_label(Some(t(name))));
        radio.set_hexpand(true);
        radio.set_group(group.as_ref());
        radio.set_active(index == 0);
        row.append(&radio);
        if index > 0 {
            radio.set_sensitive(false);
            row.append(&words("region.unsupported", &["dim-label", "caption"]));
        }
        group.get_or_insert(radio);
        regions.append(&row);
    }
    region.set_popover(Some(&gtk::Popover::builder().child(&regions).build()));
    // Only Taiwan is supported, so the region menu stays hidden until another region is.
    region.set_visible(false);
    header.pack_start(&region);

    let main_menu = gtk::MenuButton::builder()
        .icon_name("emblem-system-symbolic")
        .primary(true)
        .build();
    tip(&main_menu, "app.menu");
    live(&main_menu, |button| {
        button.set_menu_model(Some(&menu_of(&[
            (t("app.settings"), "app.preferences"),
            (t("app.shortcuts"), "app.shortcuts"),
            (t("app.about_app"), "app.about"),
        ])))
    });
    header.pack_end(&main_menu);

    // GTK menus draw no per-item icons, so the site menu is a popover of icon rows.
    let site = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let site_popover = gtk::Popover::builder()
        .child(&site)
        .has_arrow(false)
        .build();
    site_popover.add_css_class("menu");
    if let Some(links) = aetheryte_core::feeds::region_links(aetheryte_core::region::Region::Taiwan)
    {
        for (title, icon, url) in [
            ("links.account", "avatar-default-symbolic", links.member),
            ("links.store", "aetheryte-store-symbolic", links.store),
            ("links.buy", "aetheryte-cart-symbolic", links.upgrade),
        ] {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.append(&gtk::Image::from_icon_name(icon));
            row.append(&words(title, &[]));
            let button = gtk::Button::builder()
                .child(&row)
                .css_classes(["flat", "site-item"])
                .build();
            live(&button, move |button| {
                let name = tf("common.opens_browser", &[("label", t(title))]);
                button.update_property(&[gtk::accessible::Property::Label(&name)]);
            });
            let sender = input.clone();
            let popover = site_popover.clone();
            button.connect_clicked(move |_| {
                popover.popdown();
                sender.emit(Msg::OpenUrl(url.to_owned()));
            });
            site.append(&button);
        }
    }
    let web_menu = gtk::MenuButton::builder()
        .icon_name("aetheryte-official-menu-symbolic")
        .always_show_arrow(true)
        .popover(&site_popover)
        .visible(site.first_child().is_some())
        .build();
    tip(&web_menu, "links.label");
    header.pack_end(&web_menu);

    let worlds = gtk::MenuButton::builder()
        .icon_name("aetheryte-world-status-symbolic")
        .visible(false)
        .build();
    let world_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    world_box.set_size_request(300, -1);
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let title = words("worlds.title", &["heading"]);
    title.set_hexpand(true);
    title.set_xalign(0.0);
    title_row.append(&title);
    let worlds_updated = label("", &["dim-label", "caption"]);
    title_row.append(&worlds_updated);
    world_box.append(&title_row);
    let world_list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    world_box.append(&world_list);
    let legend = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    legend.set_halign(gtk::Align::Center);
    legend.add_css_class("caption");
    for can_create in [true, false] {
        let (image, text) = creation_icon(can_create);
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        item.append(&image);
        item.append(&words(text, &["dim-label"]));
        legend.append(&item);
    }
    world_box.append(&legend);
    let world_popover = gtk::Popover::builder().child(&world_box).build();
    let sender = input.clone();
    world_popover.connect_show(move |_| sender.emit(Msg::WorldsOpened));
    worlds.set_popover(Some(&world_popover));
    header.pack_end(&worlds);
    let update = update_pill(input);
    header.pack_end(&update.pill);

    let banner = adw::Banner::new("");
    live(&banner, |banner| {
        banner.set_title(t("login.verify_missing"));
        banner.set_button_label(Some(t("common.reload")));
    });
    let sender = input.clone();
    banner.connect_button_clicked(move |_| sender.emit(Msg::ReloadPage));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);

    // 3:1, the official banners' own ratio, so Cover never crops them. The header bar sits
    // above, so the banner keeps the row's margins and rounded corners instead of bleeding.
    let carousel = adw::Carousel::builder().allow_scroll_wheel(false).build();
    let slides = gtk::Stack::new();
    let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 0);
    placeholder.add_css_class("hero");
    slides.add_named(&placeholder, Some("placeholder"));
    slides.add_named(&carousel, Some("banners"));
    let hero = gtk::Overlay::builder()
        .child(&slides)
        .overflow(gtk::Overflow::Hidden)
        .margin_top(18)
        .margin_start(18)
        .margin_end(18)
        .css_classes(["hero-frame"])
        .build();
    hero.add_tick_callback(|hero, _| {
        let height = hero.width() / 3;
        if hero.width() > 0 && hero.height_request() != height {
            hero.set_height_request(height);
        }
        glib::ControlFlow::Continue
    });
    let arrow = |icon: &str, name: &'static str, align: gtk::Align, step: i32| {
        let button = gtk::Button::builder()
            .icon_name(icon)
            .halign(align)
            .valign(gtk::Align::Center)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["osd", "circular"])
            .visible(false)
            .build();
        tip(&button, name);
        let sender = input.clone();
        button.connect_clicked(move |_| sender.emit(Msg::BannerStep(step)));
        hero.add_overlay(&button);
        button
    };
    let previous = arrow(
        "go-previous-symbolic",
        "banner.previous",
        gtk::Align::Start,
        -1,
    );
    let next = arrow("go-next-symbolic", "banner.next", gtk::Align::End, 1);
    let controls = gtk::Box::builder()
        .spacing(4)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::End)
        .margin_bottom(10)
        .css_classes(["osd", "banner-controls"])
        .visible(false)
        .build();
    let dots = adw::CarouselIndicatorDots::builder()
        .carousel(&carousel)
        .build();
    controls.append(&dots);
    let pause = gtk::ToggleButton::builder()
        .icon_name("media-playback-pause-symbolic")
        .css_classes(["flat", "circular"])
        .build();
    let pause_tip = |button: &gtk::ToggleButton| {
        button.set_tooltip_text(Some(t(if button.is_active() {
            "banner.resume"
        } else {
            "banner.pause"
        })))
    };
    live(&pause, pause_tip);
    let sender = input.clone();
    pause.connect_toggled(move |button| {
        let paused = button.is_active();
        button.set_icon_name(if paused {
            "media-playback-start-symbolic"
        } else {
            "media-playback-pause-symbolic"
        });
        pause_tip(button);
        sender.emit(Msg::BannerPaused(paused));
    });
    controls.append(&pause);
    hero.add_overlay(&controls);
    content.append(&hero);

    let lower = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    lower.set_vexpand(true);
    lower.set_margin_top(16);
    lower.set_margin_bottom(18);
    lower.set_margin_start(18);
    lower.set_margin_end(18);
    let news_side = gtk::Box::new(gtk::Orientation::Vertical, 10);
    news_side.set_hexpand(true);
    let news_head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let categories = adw::ToggleGroup::new();
    for (name, text) in [
        ("all", "news.all"),
        ("event", "news.event"),
        ("update", "news.update"),
        ("maint", "news.maintenance"),
    ] {
        let toggle = adw::Toggle::builder().name(name).build();
        live(&toggle, move |toggle| toggle.set_label(Some(t(text))));
        categories.add(toggle);
    }
    categories.set_active_name(Some("all"));
    categories.set_visible(false);
    named(&categories, "news.categories");
    let sender = input.clone();
    categories.connect_active_name_notify(move |group| {
        sender.emit(Msg::Category(group.active_name().map(Into::into)))
    });
    news_head.append(&categories);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    news_head.append(&spacer);
    news_head.append(&link_button(input, "news.more", || Msg::MoreNews));
    news_side.append(&news_head);
    let news = gtk::ListBox::new();
    news.add_css_class("boxed-list");
    news.set_selection_mode(gtk::SelectionMode::None);
    news.set_valign(gtk::Align::Start);
    named(&news, "news.title");
    let sender = input.clone();
    news.connect_row_activated(move |_, row| sender.emit(Msg::NewsActivated(row.index())));
    // No scrolling: the list shows the whole rows that fit, re-counted as the window resizes.
    let news_frame = gtk::ScrolledWindow::builder()
        .child(&news)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::External)
        .vexpand(true)
        .visible(false)
        .build();
    let sender = input.clone();
    let fitted = std::cell::Cell::new(usize::MAX);
    let natural = std::cell::RefCell::new(Vec::new());
    news_frame.add_tick_callback(move |frame, _| {
        let list = frame
            .child()
            .and_downcast::<gtk::Viewport>()
            .and_then(|viewport| viewport.child())
            .and_downcast::<gtk::ListBox>();
        let Some(list) = list else {
            return glib::ControlFlow::Continue;
        };
        let mut rows = Vec::new();
        while let Some(row) = list.row_at_index(i32::try_from(rows.len()).unwrap_or(i32::MAX)) {
            rows.push(row);
        }
        // Natural height per row, taken once before it is stretched; rows are rebuilt on refill.
        let mut known = natural.borrow_mut();
        known.retain(|(row, _): &(glib::WeakRef<gtk::ListBoxRow>, i32)| row.upgrade().is_some());
        let base: Vec<i32> = rows
            .iter()
            .filter_map(|row| {
                if let Some((_, height)) = known
                    .iter()
                    .find(|(r, _)| r.upgrade().as_ref() == Some(row))
                {
                    return Some(*height);
                }
                // height() leaves out padding and separator; height_request covers them.
                let natural = row.measure(gtk::Orientation::Vertical, -1).1;
                (row.height() > 0 && row.height_request() < 0).then(|| {
                    known.push((row.downgrade(), natural));
                    natural
                })
            })
            .collect();
        drop(known);
        // Wait until every new row is laid out; until then the list's height is stale.
        if base.len() != rows.len() {
            return glib::ControlFlow::Continue;
        }
        let size = |widget: &gtk::Widget| widget.measure(gtk::Orientation::Vertical, -1).1;
        let outside =
            size(list.upcast_ref()) - rows.iter().map(|row| size(row.upcast_ref())).sum::<i32>();
        // A row's pitch includes the separator under it, which the last row does not have.
        let pitch = match base.split_last() {
            Some((last, [])) => last + 1,
            Some((_, above)) => above.iter().copied().max().unwrap_or_default(),
            // About 47 px per row until one is laid out.
            None => 47,
        };
        let fit = crate::logic::rows_that_fit(frame.height() - outside.max(0) + 1, pitch).max(1);
        if fit != fitted.replace(fit) {
            sender.emit(Msg::NewsFit(fit));
        }
        // Stretch the rows so the last one ends exactly on the login card's bottom edge.
        if list.height() > 0 && rows.len() == fit && base.len() == fit {
            let heights = crate::logic::stretch_rows(&base, frame.height() - outside);
            for (row, height) in rows.iter().zip(heights) {
                row.set_height_request(height);
            }
        }
        glib::ControlFlow::Continue
    });
    news_side.append(&news_frame);
    lower.append(&news_side);

    let card = gtk::Box::new(gtk::Orientation::Vertical, 12);
    card.add_css_class("login-card");
    card.set_size_request(360, -1);
    let account_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let avatar = adw::Avatar::new(36, None, true);
    account_row.append(&avatar);
    let account_text = gtk::Box::new(gtk::Orientation::Vertical, 0);
    account_text.set_valign(gtk::Align::Center);
    let account = label("", &["heading"]);
    account.set_xalign(0.0);
    account.set_ellipsize(gtk::pango::EllipsizeMode::End);
    account_text.append(&account);
    let region_label = words("region.taiwan", &["dim-label", "caption"]);
    region_label.set_xalign(0.0);
    account_text.append(&region_label);
    account_row.append(&account_text);
    let account_button = gtk::MenuButton::builder()
        .child(&account_row)
        .has_frame(false)
        .always_show_arrow(true)
        .build();
    tip(&account_button, "account.switch");
    card.append(&account_button);

    let stack = gtk::Stack::builder()
        .vexpand(true)
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    let form = gtk::Box::new(gtk::Orientation::Vertical, 0);
    web.set_vexpand(false);
    let web_height = adw::Clamp::builder()
        .orientation(gtk::Orientation::Vertical)
        .child(&web)
        .build();
    form.append(&web_height);
    stack.add_named(&form, Some("form"));

    let progress = gtk::Box::new(gtk::Orientation::Vertical, 10);
    progress.set_valign(gtk::Align::Center);
    let progress_title = label("", &["heading"]);
    progress_title.set_wrap(true);
    progress_title.set_xalign(0.0);
    progress.append(&progress_title);
    let spinner = adw::Spinner::builder().height_request(32).build();
    progress.append(&spinner);
    let bar = gtk::ProgressBar::new();
    progress.append(&bar);
    let detail = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let progress_left = label("", &["dim-label", "caption", "numeric"]);
    progress_left.set_hexpand(true);
    progress_left.set_xalign(0.0);
    progress_left.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    let progress_right = label("", &["dim-label", "caption", "numeric"]);
    detail.append(&progress_left);
    detail.append(&progress_right);
    progress.append(&detail);
    stack.add_named(&progress, Some("progress"));

    let running = gtk::Box::new(gtk::Orientation::Vertical, 4);
    running.set_valign(gtk::Align::Center);
    let badge = gtk::Image::from_icon_name("media-playback-start-symbolic");
    badge.set_pixel_size(24);
    badge.add_css_class("running-badge");
    badge.set_halign(gtk::Align::Center);
    running.append(&badge);
    running.append(&words("running.title", &["heading"]));
    let elapsed = label("00:00:00", &["elapsed"]);
    named(&elapsed, "running.time");
    running.append(&elapsed);
    let pid = label("", &["dim-label", "caption", "numeric"]);
    running.append(&pid);
    let running_hint = label("", &["dim-label", "caption"]);
    running_hint.set_wrap(true);
    running_hint.set_justify(gtk::Justification::Center);
    running_hint.set_margin_top(6);
    running.append(&running_hint);
    stack.add_named(&running, Some("running"));

    let conflict = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let conflict_title = words("sync.conflict_each", &["heading"]);
    conflict_title.set_wrap(true);
    conflict_title.set_xalign(0.0);
    conflict.append(&conflict_title);
    let conflicts = gtk::Box::new(gtk::Orientation::Vertical, 12);
    conflict.append(
        &gtk::ScrolledWindow::builder()
            .child(&conflicts)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build(),
    );
    stack.add_named(&conflict, Some("conflict"));
    card.append(&stack);

    let version = label("", &["dim-label", "caption", "numeric"]);
    tip(&version, "update.where");
    version.set_visible(false);
    card.append(&version);
    let action = adw::SplitButton::builder().height_request(40).build();
    live(&action, |action| {
        action.set_dropdown_tooltip(t("login.more"));
        action.set_menu_model(Some(&menu_of(&[
            (t("login.open_game_folder"), "app.open-game-dir"),
            (t("login.open_settings_folder"), "app.open-game-settings"),
        ])));
    });
    let sender = input.clone();
    action.connect_clicked(move |_| sender.emit(Msg::Action));
    card.append(&action);
    // The drawings lie between the card's own background and what it holds.
    let card_art = art_area();
    let panel = gtk::Overlay::builder()
        .child(&card_art)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card"])
        .build();
    panel.add_overlay(&card);
    panel.set_measure_overlay(&card, true);
    // A wrapping label's natural width is its whole line; the clamp keeps the card at 360.
    lower.append(
        &adw::Clamp::builder()
            .maximum_size(360)
            .tightening_threshold(360)
            // Set, not left alone: the progress text's hexpand would otherwise widen the card.
            .hexpand(false)
            .child(&panel)
            .build(),
    );
    content.append(&lower);

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&content));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.add_top_bar(&banner);
    view.set_content(Some(&toasts));
    let window_art = art_area();
    let layers = gtk::Overlay::builder().child(&window_art).build();
    layers.add_overlay(&view);
    layers.set_measure_overlay(&view, true);
    root.set_content(Some(&layers));
    let festival = Festival::new(FestivalParts {
        window_art,
        card_art,
        header,
        banner: hero.clone(),
        news_side,
        news: news.clone(),
        stack: stack.clone(),
        version: version.clone(),
        action: action.clone(),
        paths: RefCell::default(),
    });
    update.pill.connect_visible_notify({
        let festival = festival.clone();
        move |_| festival.redraw()
    });

    Widgets {
        toasts,
        banner,
        worlds,
        world_list,
        worlds_updated,
        hero,
        slides,
        carousel,
        banner_controls: [previous.upcast(), next.upcast(), controls.upcast()],
        categories,
        news_frame,
        news,
        avatar,
        account,
        account_button,
        stack,
        web,
        web_height,
        progress_title,
        spinner,
        bar,
        progress_left,
        progress_right,
        elapsed,
        pid,
        running_hint,
        conflicts,
        choices: Vec::new(),
        version,
        festival,
        theme_css,
        action,
        update,
        prefs: None,
    }
}

fn creation_icon(open: bool) -> (gtk::Image, &'static str) {
    let (icon, class, key) = if open {
        ("list-add-symbolic", "success", "worlds.creation_open")
    } else {
        ("window-close-symbolic", "error", "worlds.creation_closed")
    };
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class(class);
    (image, key)
}

/// One row per world: status in words and colour, and whether it takes new characters.
pub fn world_row(name: &str, status: i64, can_create: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("world-row");
    let dot = gtk::Image::from_icon_name("media-record-symbolic");
    dot.add_css_class(crate::logic::world_dot_class(status));
    row.append(&dot);
    let title = label(name, &["heading"]);
    title.set_hexpand(true);
    title.set_xalign(0.0);
    row.append(&title);
    let text = label(crate::logic::world_status_text(status), &[]);
    if let Some(class) = crate::logic::world_text_class(status) {
        text.add_css_class(class);
    }
    row.append(&text);
    let (mark, key) = creation_icon(can_create && status != 4);
    let words = t(key);
    mark.set_tooltip_text(Some(words));
    mark.update_property(&[gtk::accessible::Property::Label(words)]);
    mark.set_accessible_role(gtk::AccessibleRole::Img);
    row.append(&mark);
    row
}

pub fn news_row(category: NewsCategory, title: &str, date: &str) -> gtk::ListBoxRow {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    content.add_css_class("news-row");
    let class = match category {
        NewsCategory::Event => "accent",
        NewsCategory::Update => "success",
        NewsCategory::Maint => "warning",
        NewsCategory::Other => "dim-label",
    };
    let tag = label(crate::logic::category_label(category), &["news-tag", class]);
    tag.set_width_chars(4);
    tag.set_xalign(0.0);
    content.append(&tag);
    let title = label(title, &[]);
    title.set_hexpand(true);
    title.set_xalign(0.0);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    content.append(&title);
    content.append(&label(date, &["dim-label", "caption", "numeric"]));
    let row = gtk::ListBoxRow::builder()
        .child(&content)
        .activatable(true)
        .build();
    row.set_tooltip_text(Some(title.text().as_str()));
    row
}

/// A focusable slide, so keyboard users can open the banner's link too.
pub fn banner_slide(
    index: usize,
    count: usize,
    input: &relm4::Sender<Msg>,
) -> (gtk::Button, gtk::Picture) {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .hexpand(true)
        .vexpand(true)
        .build();
    picture.add_css_class("hero");
    let button = gtk::Button::builder()
        .child(&picture)
        .css_classes(["flat", "banner-slide"])
        .hexpand(true)
        .build();
    live(&button, move |button| {
        let (n, total) = ((index + 1).to_string(), count.to_string());
        let label = tf("banner.position", &[("n", &n), ("total", &total)]);
        let name = tf("common.opens_browser", &[("label", &label)]);
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
    });
    let sender = input.clone();
    button.connect_clicked(move |_| sender.emit(Msg::BannerActivated(index)));
    (button, picture)
}

/// How strongly the login card's scene shows behind the version line and the fields.
const SCENE_OPACITY: f32 = 0.34;

fn art_area() -> gtk::DrawingArea {
    gtk::DrawingArea::builder()
        .css_classes(["theme-art"])
        .can_target(false)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build()
}

/// A festival's drawings: motifs around the window and a scene in the login card.
#[derive(Clone)]
pub struct Festival(Rc<FestivalParts>);

struct FestivalParts {
    window_art: gtk::DrawingArea,
    card_art: gtk::DrawingArea,
    header: adw::HeaderBar,
    banner: gtk::Overlay,
    news_side: gtk::Box,
    news: gtk::ListBox,
    stack: gtk::Stack,
    version: gtk::Label,
    action: adw::SplitButton,
    /// The motif, then the scene; none for a theme without drawings.
    paths: RefCell<Option<(gsk::Path, gsk::Path)>>,
}

impl Festival {
    fn new(parts: FestivalParts) -> Self {
        let this = Self(Rc::new(parts));
        let parts = Rc::downgrade(&this.0);
        this.0.window_art.set_draw_func(move |_, cr, _, _| {
            if let Some(parts) = parts.upgrade() {
                parts.draw_window(cr);
            }
        });
        let parts = Rc::downgrade(&this.0);
        this.0.card_art.set_draw_func(move |_, cr, width, _| {
            if let Some(parts) = parts.upgrade() {
                parts.draw_card(cr, width.into());
            }
        });
        let window_art = this.0.window_art.downgrade();
        this.0.card_art.connect_resize(move |_, _, _| {
            if let Some(area) = window_art.upgrade() {
                area.queue_draw();
            }
        });
        let card_art = this.0.card_art.downgrade();
        let redraw = move || {
            if let Some(area) = card_art.upgrade() {
                area.queue_draw();
            }
        };
        let again = redraw.clone();
        this.0.stack.connect_visible_child_notify(move |_| redraw());
        this.0.version.connect_visible_notify(move |_| again());
        this
    }

    pub fn set(&self, art: Option<Art>) {
        let path = |data| gsk::Path::parse(data).ok();
        *self.0.paths.borrow_mut() = art.and_then(|art| path(art.motif).zip(path(art.scene)));
        self.redraw();
    }

    fn redraw(&self) {
        self.0.window_art.queue_draw();
        self.0.card_art.queue_draw();
    }
}

impl FestivalParts {
    fn rect(&self, widget: &impl IsA<gtk::Widget>) -> Option<Rect> {
        let bounds = widget.compute_bounds(&self.window_art)?;
        Some(Rect {
            x: bounds.x().into(),
            y: bounds.y().into(),
            w: bounds.width().into(),
            h: bounds.height().into(),
        })
    }

    fn spots(&self) -> Option<Vec<Spot>> {
        let mut title_taken = vec![];
        self.title_taken(self.header.upcast_ref(), &mut title_taken);
        Some(scatter::spots(&Layout {
            width: self.window_art.width().into(),
            height: self.window_art.height().into(),
            title_height: self.header.height().into(),
            title_taken,
            banner: self.rect(&self.banner)?,
            news: self.rect(&self.news_side)?,
            login: self.rect(&self.card_art)?,
        }))
    }

    /// The title and every button in the bar; which side they are on is a desktop setting.
    fn title_taken(&self, widget: &gtk::Widget, taken: &mut Vec<(f64, f64)>) {
        if !widget.is_mapped() {
            return;
        }
        if ["button", "label", "menubutton"].contains(&widget.css_name().as_str()) {
            taken.extend(self.rect(widget).map(|rect| (rect.x, rect.x + rect.w)));
            return;
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            self.title_taken(&widget, taken);
            child = widget.next_sibling();
        }
    }

    /// Everything outside the login card, fainter where the news list's card is.
    fn draw_window(&self, cr: &gtk::cairo::Context) {
        let paths = self.paths.borrow();
        let (Some((motif, _)), Some(spots), Some(login), Some(news)) = (
            paths.as_ref(),
            self.spots(),
            self.rect(&self.card_art),
            self.rect(&self.news),
        ) else {
            return;
        };
        let (width, height) = (self.window_art.width(), self.window_art.height());
        let color = self.window_art.color();
        let _ = cr.save();
        cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
        cr.rectangle(0.0, 0.0, width.into(), height.into());
        rounded(cr, login);
        rounded(cr, news);
        cr.clip();
        for spot in &spots {
            stroke_spot(cr, motif, spot, color.with_alpha(spot.opacity as f32));
        }
        let _ = cr.restore();
        rounded(cr, news);
        cr.clip();
        for spot in &spots {
            stroke_spot(cr, motif, spot, color.with_alpha(spot.card_opacity as f32));
        }
    }

    fn draw_card(&self, cr: &gtk::cairo::Context, width: f64) {
        let paths = self.paths.borrow();
        let (Some((motif, scene)), Some(spots), Some(card)) =
            (paths.as_ref(), self.spots(), self.rect(&self.card_art))
        else {
            return;
        };
        let color = self.card_art.color();
        // Only behind the login fields; downloads and a running game keep a plain card.
        if self.stack.visible_child_name().as_deref() == Some("form") {
            let below = if self.version.is_visible() {
                self.rect(&self.version).map(|rect| rect.y)
            } else {
                self.rect(&self.action).map(|rect| rect.y - 4.0)
            };
            let scale = width / 320.0;
            let _ = cr.save();
            cr.translate(0.0, below.unwrap_or(card.h) - card.y - 92.0 * scale);
            cr.scale(scale, scale);
            scene.to_cairo(cr);
            let _ = cr.restore();
            stroke(cr, 1.2, color.with_alpha(SCENE_OPACITY));
        }
        cr.translate(-card.x, -card.y);
        for spot in &spots {
            stroke_spot(cr, motif, spot, color.with_alpha(spot.card_opacity as f32));
        }
    }
}

/// Adds a card's outline, with libadwaita's corner radius.
fn rounded(cr: &gtk::cairo::Context, rect: Rect) {
    use std::f64::consts::FRAC_PI_2;
    let radius = 12.0_f64.min(rect.w / 2.0).min(rect.h / 2.0);
    let (left, right) = (rect.x + radius, rect.x + rect.w - radius);
    let (top, bottom) = (rect.y + radius, rect.y + rect.h - radius);
    cr.new_sub_path();
    for (corner, x, y) in [
        (3.0, right, top),
        (0.0, right, bottom),
        (1.0, left, bottom),
        (2.0, left, top),
    ] {
        cr.arc(x, y, radius, corner * FRAC_PI_2, (corner + 1.0) * FRAC_PI_2);
    }
    cr.close_path();
}

fn stroke_spot(cr: &gtk::cairo::Context, motif: &gsk::Path, spot: &Spot, color: gdk::RGBA) {
    let _ = cr.save();
    cr.translate(spot.x, spot.y);
    cr.rotate(spot.turn.to_radians());
    cr.scale(spot.size / 24.0, spot.size / 24.0);
    cr.translate(-12.0, -12.0);
    motif.to_cairo(cr);
    let _ = cr.restore();
    stroke(cr, spot.line, color);
}

/// Strokes the current path; the width is in logical pixels whatever the path's scale was.
fn stroke(cr: &gtk::cairo::Context, line: f64, color: gdk::RGBA) {
    cr.set_source_color(&color);
    cr.set_line_width(line);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.set_line_join(gtk::cairo::LineJoin::Round);
    let _ = cr.stroke();
}

/// Draws a motif in the middle of a theme's card, in the theme's own colour.
fn draw_sample(area: &gtk::DrawingArea, motif: &str, color: gdk::RGBA) {
    let Ok(motif) = gsk::Path::parse(motif) else {
        return;
    };
    area.set_draw_func(move |_, cr, width, height| {
        let spot = Spot {
            x: f64::from(width) / 2.0,
            y: f64::from(height) / 2.0,
            size: f64::from(height) * 0.85,
            turn: 0.0,
            line: 2.0,
            opacity: 1.0,
            card_opacity: 1.0,
        };
        stroke_spot(cr, &motif, &spot, color);
    });
}

/// A card per theme: its colours or motif, then its name.
fn theme_group(
    input: &relm4::Sender<Msg>,
    (group, title, about): (Group, &'static str, Option<&'static str>),
    current: &Theme,
    dark: bool,
    first: &mut Option<gtk::ToggleButton>,
) -> adw::PreferencesGroup {
    let grid = gtk::FlowBox::builder()
        .homogeneous(true)
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(3)
        .max_children_per_line(3)
        .row_spacing(6)
        .column_spacing(6)
        .build();
    for theme in THEMES.iter().filter(|theme| theme.group == group) {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let sample = gtk::DrawingArea::builder().content_height(44).build();
        sample.add_css_class("theme-swatch");
        sample.set_overflow(gtk::Overflow::Hidden);
        if let (Some(art), Some(accent)) = (theme.art, if dark { theme.dark } else { theme.light })
        {
            let color = gdk::RGBA::parse(accent.link).unwrap_or(gdk::RGBA::BLACK);
            draw_sample(&sample, art.motif, color);
        } else {
            sample.set_draw_func(|_, cr, width, height| {
                let width = f64::from(width) / theme.swatch.len() as f64;
                for (index, color) in theme.swatch.iter().enumerate() {
                    cr.set_source_color(&gdk::RGBA::parse(*color).unwrap_or(gdk::RGBA::BLACK));
                    cr.rectangle(width * index as f64, 0.0, width + 1.0, f64::from(height));
                    let _ = cr.fill();
                }
            });
        }
        body.append(&sample);
        let name = words(theme.name, &["heading"]);
        name.set_wrap(true);
        name.set_justify(gtk::Justification::Center);
        body.append(&name);
        if group != Group::Festival {
            let about = words(theme.description, &["dim-label", "caption"]);
            about.set_wrap(true);
            about.set_justify(gtk::Justification::Center);
            body.append(&about);
        }
        let card = gtk::ToggleButton::builder()
            .child(&body)
            .css_classes(["theme-card"])
            .active(theme.id == current.id)
            .build();
        card.set_group(first.as_ref());
        live(&card, |card| {
            card.update_property(&[
                gtk::accessible::Property::Label(t(theme.name)),
                gtk::accessible::Property::Description(t(theme.description)),
            ])
        });
        let sender = input.clone();
        card.connect_toggled(move |card| {
            if card.is_active() {
                sender.emit(Msg::PickTheme(theme.id));
            }
        });
        first.get_or_insert(card.clone());
        grid.insert(&card, -1);
    }
    let result = preferences_group(title, about);
    result.add(&grid);
    result
}

/// Following the system comes first, then each language under its own name.
fn language_group(input: &relm4::Sender<Msg>, saved: &str) -> adw::PreferencesGroup {
    let names = gtk::StringList::new(&[""]);
    for language in Language::ALL {
        names.append(language.name());
    }
    let index = Language::ALL
        .iter()
        .position(|language| language.tag() == saved)
        .map_or(0, |index| index + 1);
    let row = adw::ComboRow::builder().model(&names).build();
    titled(&row, "settings.language");
    let sender = input.clone();
    let picked = row.connect_selected_notify(move |row| {
        let language = (row.selected() as usize)
            .checked_sub(1)
            .and_then(|index| Language::ALL.get(index));
        sender.emit(Msg::PickLanguage(language.copied()));
    });
    live(&row, move |row| {
        // Replacing the first name moves the selection; that is no choice of the player's.
        row.block_signal(&picked);
        let selected = row.selected();
        names.splice(0, 1, &[t("settings.language_system")]);
        row.set_selected(selected);
        row.unblock_signal(&picked);
    });
    row.set_selected(index as u32);
    let group = adw::PreferencesGroup::new();
    group.add(&row);
    group
}

/// The frame rates offered; DXVK can hold any, and 0 sets no limit.
const FRAME_LIMITS: [u32; 9] = [0, 30, 40, 60, 90, 120, 144, 165, 240];

fn graphics_group(input: &relm4::Sender<Msg>, graphics: Graphics) -> adw::PreferencesGroup {
    let names = gtk::StringList::new(&[""]);
    for limit in &FRAME_LIMITS[1..] {
        names.append(&format!("{limit} FPS"));
    }
    let limits = adw::ComboRow::builder().model(&names).build();
    titled(&limits, "graphics.frame_limit");
    let index = FRAME_LIMITS
        .iter()
        .position(|limit| *limit == graphics.frame_limit)
        .unwrap_or(0);
    limits.set_selected(index as u32);
    let sender = input.clone();
    let picked = limits.connect_selected_notify(move |row| {
        if let Some(limit) = FRAME_LIMITS.get(row.selected() as usize) {
            sender.emit(Msg::PickFrameLimit(*limit));
        }
    });
    live(&limits, move |row| {
        // Replacing the first name moves the selection; that is no choice of the player's.
        row.block_signal(&picked);
        let selected = row.selected();
        names.splice(0, 1, &[t("graphics.frame_none")]);
        row.set_selected(selected);
        row.unblock_signal(&picked);
    });

    let hud = adw::SwitchRow::builder().active(graphics.hud).build();
    titled(&hud, "graphics.hud");
    live(&hud, |hud| hud.set_subtitle(t("graphics.hud_about")));
    let sender = input.clone();
    hud.connect_active_notify(move |row| sender.emit(Msg::ShowHud(row.is_active())));

    let game_mode = adw::SwitchRow::builder().active(graphics.game_mode).build();
    titled(&game_mode, "graphics.game_mode");
    live(&game_mode, |row| {
        row.set_subtitle(t("graphics.game_mode_about"))
    });
    let sender = input.clone();
    game_mode.connect_active_notify(move |row| sender.emit(Msg::GameMode(row.is_active())));

    let group = preferences_group("graphics.title", Some("graphics.applies"));
    group.add(&limits);
    group.add(&hud);
    group.add(&game_mode);
    group
}

/// Settings apply as soon as they change; there is no save button.
pub fn preferences(
    input: &relm4::Sender<Msg>,
    prefix: &str,
    proton: &'static str,
    umu: &'static str,
    theme: &Theme,
    language: &str,
    graphics: Graphics,
) -> Prefs {
    let dialog = adw::PreferencesDialog::builder()
        .search_enabled(true)
        .content_width(640)
        .content_height(720)
        .build();
    live(&dialog, |dialog| dialog.set_title(t("app.settings")));

    let general = preferences_page(
        "settings.general",
        "preferences-desktop-appearance-symbolic",
    );
    general.add(&language_group(input, language));
    let dark = adw::StyleManager::default().is_dark();
    let mut first = None;
    for group in [
        (Group::General, "theme.group_general", None),
        (Group::Game, "theme.group_game", None),
        (
            Group::Festival,
            "theme.group_festival",
            Some("theme.festival_note"),
        ),
    ] {
        general.add(&theme_group(input, group, theme, dark, &mut first));
    }
    dialog.add(&general);

    let accounts_page = preferences_page("account.title", "system-users-symbolic");
    let add_account = icon_button(input, "list-add-symbolic", || Msg::NewAccount);
    tip(&add_account, "account.add");
    named(&add_account, "account.add");
    let accounts_group = preferences_group("region.taiwan", Some("account.stored"));
    accounts_group.set_header_suffix(Some(&add_account));
    accounts_page.add(&accounts_group);
    dialog.add(&accounts_page);

    let game_page = preferences_page("game.title", "input-gaming-symbolic");
    let folders = preferences_group("game.title", None);
    let game = adw::ActionRow::builder().subtitle_selectable(true).build();
    titled(&game, "game.folder");
    let browse_game = text_button(input, "common.choose", || Msg::PickFolder(Folder::Game));
    game.add_suffix(&browse_game);
    folders.add(&game);
    let user_dir = adw::ActionRow::builder().subtitle_selectable(true).build();
    titled(&user_dir, "userdir.title");
    let (user_info, user_text) = info_button();
    live(&user_text, |text| text.set_label(t("userdir.about")));
    let pick_user_dir = text_button(input, "common.choose", || {
        Msg::PickFolder(Folder::UserDefault)
    });
    let restore_user_dir = text_button(input, "common.restore_default", || Msg::UserDir(None));
    user_dir.add_suffix(&user_info);
    user_dir.add_suffix(&pick_user_dir);
    user_dir.add_suffix(&restore_user_dir);
    folders.add(&user_dir);
    let profile = adw::ActionRow::new();
    titled(&profile, "profile.title");
    let (profile_help, profile_info) = info_button();
    let profile_button = gtk::MenuButton::builder()
        .always_show_arrow(true)
        .valign(gtk::Align::Center)
        .build();
    profile.add_suffix(&profile_help);
    profile.add_suffix(&profile_button);
    profile.set_activatable_widget(Some(&profile_button));
    folders.add(&profile);
    let actions = gio::SimpleActionGroup::new();
    let profile_action =
        gio::SimpleAction::new_stateful("profile", Some(glib::VariantTy::STRING), &"".to_variant());
    let sender = input.clone();
    profile_action.connect_activate(move |_, value| {
        if let Some(value) = value.and_then(|value| value.get::<String>()) {
            sender.emit(Msg::Profile(value));
        }
    });
    actions.add_action(&profile_action);
    let new_profile = gio::SimpleAction::new("new-profile", None);
    let sender = input.clone();
    new_profile.connect_activate(move |_, _| sender.emit(Msg::NewProfile));
    actions.add_action(&new_profile);
    for (name, message) in [
        ("rename-profile", Msg::AskRenameProfile as fn(String) -> Msg),
        ("delete-profile", Msg::AskDeleteProfile),
    ] {
        let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
        let sender = input.clone();
        action.connect_activate(move |_, profile| {
            if let Some(profile) = profile.and_then(|profile| profile.get::<String>()) {
                sender.emit(message(profile));
            }
        });
        actions.add_action(&action);
    }
    for (name, part) in [
        ("account-name", AccountPart::Name),
        ("account-password", AccountPart::Password),
        ("account-totp", AccountPart::Totp),
    ] {
        let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
        let sender = input.clone();
        action.connect_activate(move |_, id| {
            if let Some(id) = id.and_then(|id| id.get::<String>()) {
                sender.emit(Msg::EditAccount(id, part));
            }
        });
        actions.add_action(&action);
    }
    dialog.insert_action_group("prefs", Some(&actions));
    game_page.add(&folders);
    let sync_group = preferences_group("syncset.title", None);
    let sync = adw::ActionRow::builder().subtitle_selectable(true).build();
    titled(&sync, "sync.folder");
    let browse_sync = text_button(input, "common.choose", || Msg::PickFolder(Folder::Sync));
    let clear = text_button(input, "common.turn_off", || Msg::SyncDir(None));
    let (info, sync_hint) = info_button();
    sync.add_suffix(&info);
    sync.add_suffix(&browse_sync);
    sync.add_suffix(&clear);
    sync_group.add(&sync);
    game_page.add(&sync_group);
    // AboutDialog takes no custom buttons, so the launcher's own update lives here.
    let updates = preferences_group("update.title", None);
    let update_row = adw::ActionRow::new();
    let update_spinner = adw::Spinner::builder().visible(false).build();
    let update_label = gtk::Label::new(None);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.append(&update_spinner);
    content.append(&update_label);
    let update_button = action_button(input, || Msg::UpdateButton);
    update_button.set_child(Some(&content));
    update_row.add_suffix(&update_button);
    updates.add(&update_row);
    game_page.add(&updates);
    dialog.add(&game_page);

    let compat = preferences_page("runtime.compat", "applications-system-symbolic");
    let runtime = preferences_group("runtime.title", Some("runtime.verified"));
    let version = adw::ActionRow::new();
    titled(&version, "runtime.proton_version");
    live(&version, move |version| {
        version.set_subtitle(&tf("runtime.umu", &[("version", umu)]))
    });
    let builtin = label("", &["dim-label"]);
    live(&builtin, move |builtin| {
        builtin.set_label(&tf("runtime.builtin", &[("version", proton)]))
    });
    version.add_suffix(&builtin);
    runtime.add(&version);
    let prefix_row = adw::ActionRow::builder()
        .title("Wine Prefix")
        .subtitle(prefix)
        .subtitle_selectable(true)
        .build();
    let open = icon_button(input, "folder-open-symbolic", || Msg::OpenPrefix);
    tip(&open, "runtime.open_files");
    named(&open, "runtime.open_prefix");
    prefix_row.add_suffix(&open);
    runtime.add(&prefix_row);
    compat.add(&runtime);
    compat.add(&graphics_group(input, graphics));

    let tools = preferences_group("runtime.tools", None);
    let winecfg_row = adw::ActionRow::new();
    titled(&winecfg_row, "runtime.winecfg");
    live(&winecfg_row, |row| {
        row.set_subtitle(t("runtime.winecfg_about"))
    });
    let winecfg_btn = text_button(input, "runtime.winecfg", || Msg::OpenWinecfg);
    winecfg_row.add_suffix(&winecfg_btn);
    tools.add(&winecfg_row);

    let logs_row = adw::ActionRow::new();
    titled(&logs_row, "runtime.open_logs");
    live(&logs_row, |row| {
        row.set_subtitle(t("runtime.open_logs_about"))
    });
    let logs_btn = text_button(input, "runtime.open_logs", || Msg::OpenLogs);
    logs_row.add_suffix(&logs_btn);
    tools.add(&logs_row);

    let rebuild_row = adw::ActionRow::new();
    titled(&rebuild_row, "runtime.rebuild_prefix");
    live(&rebuild_row, |row| {
        row.set_subtitle(t("runtime.rebuild_prefix_about"))
    });
    let rebuild_btn = text_button(input, "runtime.rebuild_action", || {
        Msg::ConfirmRebuildPrefix
    });
    rebuild_btn.add_css_class("destructive-action");
    rebuild_row.add_suffix(&rebuild_btn);
    tools.add(&rebuild_row);
    compat.add(&tools);
    dialog.add(&compat);

    let sender = input.clone();
    dialog.connect_closed(move |_| sender.emit(Msg::PreferencesClosed));
    Prefs {
        dialog,
        game,
        sync,
        sync_hint,
        buttons: vec![browse_game, browse_sync, pick_user_dir],
        clear,
        user_dir,
        restore_user_dir,
        profile_button,
        profile_info,
        profile_action,
        update_row,
        update_button,
        update_label,
        update_spinner,
        accounts_page,
        accounts_group,
        account_rows: RefCell::new(Vec::new()),
    }
}

/// A dialog over the preferences with 取消 and `confirm`; `remove` adds a destructive answer.
fn account_dialog(
    title: &str,
    body: Option<&str>,
    confirm: &str,
    remove: Option<&str>,
) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(title), body);
    dialog.add_response("cancel", t("common.cancel"));
    if let Some(remove) = remove {
        dialog.add_response("remove", remove);
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    }
    dialog.add_response("save", confirm);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog
}

fn boxed_list(rows: &[&gtk::Widget]) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for row in rows {
        list.append(*row);
    }
    list
}

fn name_row(text: &str) -> adw::EntryRow {
    adw::EntryRow::builder()
        .title(t("account.name_optional"))
        .max_length(32)
        .text(text)
        .build()
}

fn email_row(text: &str) -> adw::EntryRow {
    adw::EntryRow::builder()
        .title(t("account.email"))
        .activates_default(true)
        .text(text)
        .build()
}

fn password_row(title: &str) -> adw::PasswordEntryRow {
    adw::PasswordEntryRow::builder()
        .title(title)
        .activates_default(true)
        .build()
}

/// 新增帳號. A password filled in is saved; an empty one is not.
pub fn add_account_dialog(input: &relm4::Sender<Msg>, email_hint: &str) -> adw::AlertDialog {
    let dialog = account_dialog(
        t("account.add"),
        Some(t("account.password_hint")),
        t("common.add"),
        None,
    );
    let (name, email, password) = (
        name_row(""),
        email_row(email_hint),
        password_row(t("account.password_optional")),
    );
    let totp = adw::SwitchRow::builder()
        .title(t("totp.enable"))
        .subtitle(t("totp.off_about"))
        .build();
    let key = TotpKeyRows::new(t("totp.key"));
    totp.bind_property("active", &key.key, "visible")
        .sync_create()
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.append(&boxed_list(&[
        name.upcast_ref(),
        email.upcast_ref(),
        password.upcast_ref(),
    ]));
    content.append(&boxed_list(&[
        totp.upcast_ref(),
        key.key.upcast_ref(),
        key.preview.upcast_ref(),
    ]));
    dialog.set_extra_child(Some(&content));

    // Weak, so a closed dialog and the secrets typed into it go away.
    let check = std::rc::Rc::new(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        email,
        #[weak]
        totp,
        #[weak]
        key,
        move || {
            let usable = key.usable().is_some();
            key.preview
                .set_visible(totp.is_active() && !key.key.text().trim().is_empty());
            dialog.set_response_enabled(
                "save",
                email.text().contains('@') && (!totp.is_active() || usable),
            );
        }
    ));
    check();
    email.connect_changed({
        let check = check.clone();
        move |_| check()
    });
    key.key.connect_changed({
        let check = check.clone();
        move |_| check()
    });
    // Turning it on asks first; only 開啟 keeps it on.
    totp.connect_active_notify({
        let alert = dialog.downgrade();
        move |totp| {
            check();
            if totp.is_active() {
                let totp = totp.clone();
                totp_risk_dialog(move |accepted| {
                    if !accepted {
                        totp.set_active(false);
                    }
                })
                .present(alert.upgrade().as_ref());
            }
        }
    });
    let sender = input.clone();
    dialog.connect_response(Some("save"), move |_, _| {
        let typed = password.text().to_string();
        sender.emit(Msg::AddAccount(AccountForm {
            name: name.text().to_string(),
            email: email.text().to_string(),
            password: (!typed.is_empty()).then_some(typed),
            totp_key: key.usable().filter(|_| totp.is_active()),
        }))
    });
    dialog
}

pub fn name_dialog(input: &relm4::Sender<Msg>, account: &Account) -> adw::AlertDialog {
    let dialog = account_dialog(t("account.edit"), None, t("common.save"), None);
    let (name, email) = (name_row(&account.name), email_row(&account.email));
    dialog.set_extra_child(Some(&boxed_list(&[name.upcast_ref(), email.upcast_ref()])));
    email.connect_changed(glib::clone!(
        #[weak]
        dialog,
        move |email| dialog.set_response_enabled("save", email.text().contains('@'))
    ));
    let (sender, id) = (input.clone(), account.id.clone());
    dialog.connect_response(Some("save"), move |_, _| {
        sender.emit(Msg::RenameAccount {
            id: id.clone(),
            name: name.text().to_string(),
            email: email.text().to_string(),
        })
    });
    dialog
}

/// 更改密碼 or 儲存密碼; it can also forget the saved one.
pub fn password_dialog(input: &relm4::Sender<Msg>, account: &Account) -> adw::AlertDialog {
    let (title, body, field, remove) = if account.saved_password {
        (
            t("account.password_change"),
            t("account.password_change_about"),
            t("account.password_new"),
            Some(t("account.password_remove")),
        )
    } else {
        (
            t("account.password_save"),
            t("account.password_autofill"),
            t("account.password"),
            None,
        )
    };
    let dialog = account_dialog(title, Some(body), t("common.save"), remove);
    let password = password_row(field);
    dialog.set_extra_child(Some(&boxed_list(&[password.upcast_ref()])));
    dialog.set_response_enabled("save", false);
    password.connect_changed(glib::clone!(
        #[weak]
        dialog,
        move |password| dialog.set_response_enabled("save", !password.text().is_empty())
    ));
    store_answer(&dialog, input, account, SecretKind::Password, move || {
        Some(password.text().to_string()).filter(|typed| !typed.is_empty())
    });
    dialog
}

/// Takes a new one-time password key; it can also forget the saved one.
pub fn totp_dialog(input: &relm4::Sender<Msg>, account: &Account) -> adw::AlertDialog {
    let (title, field, remove) = if account.saved_totp {
        (
            t("totp.key_update"),
            t("totp.key_new"),
            Some(t("totp.key_remove")),
        )
    } else {
        (t("totp.generate"), t("totp.key"), None)
    };
    let dialog = account_dialog(title, None, t("common.save"), remove);
    let key = TotpKeyRows::new(field);
    dialog.set_extra_child(Some(&boxed_list(&[
        key.key.upcast_ref(),
        key.preview.upcast_ref(),
    ])));
    dialog.set_response_enabled("save", false);
    key.key.connect_changed(glib::clone!(
        #[weak]
        dialog,
        #[weak]
        key,
        move |typed| {
            key.preview.set_visible(!typed.text().trim().is_empty());
            dialog.set_response_enabled("save", key.usable().is_some());
        }
    ));
    store_answer(&dialog, input, account, SecretKind::Totp, move || {
        key.usable()
    });
    dialog
}

/// 儲存 stores what was typed, the destructive answer forgets the saved secret.
fn store_answer(
    dialog: &adw::AlertDialog,
    input: &relm4::Sender<Msg>,
    account: &Account,
    kind: SecretKind,
    typed: impl Fn() -> Option<String> + 'static,
) {
    let (sender, id) = (input.clone(), account.id.clone());
    dialog.connect_response(None, move |_, response| {
        let value = match response {
            "save" => typed(),
            "remove" => None,
            _ => return,
        };
        // Nothing typed keeps the saved secret; only the destructive answer forgets it.
        if value.is_some() || response == "remove" {
            sender.emit(Msg::StoreSecret(id.clone(), kind, value));
        }
    });
}

/// The key field and the code it gives now, to compare with the phone's.
#[derive(Clone, glib::Downgrade)]
pub struct TotpKeyRows {
    key: adw::PasswordEntryRow,
    preview: adw::ActionRow,
    code: gtk::Label,
}

impl TotpKeyRows {
    fn new(title: &str) -> Self {
        let preview = adw::ActionRow::builder().visible(false).build();
        let code = label("", &["title-3", "numeric"]);
        preview.add_suffix(&code);
        let rows = Self {
            key: password_row(title),
            preview,
            code,
        };
        // The code changes every 30 seconds while the dialog is open.
        glib::timeout_add_seconds_local(
            1,
            glib::clone!(
                #[weak]
                rows,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    rows.usable();
                    glib::ControlFlow::Continue
                }
            ),
        );
        rows
    }

    /// Shows the typed key's code, or why it is no key; Some(key) once it is usable.
    fn usable(&self) -> Option<String> {
        let normalized = aetheryte_core::totp::normalize(&self.key.text()).ok();
        match normalized.as_deref().map(aetheryte_core::totp::code_now) {
            Some(Ok(now)) => {
                self.preview.set_title(t("login.otp_ready"));
                self.preview.set_subtitle(t("totp.compare"));
                self.code
                    .set_label(&format!("{} {}", &now.code[..3], &now.code[3..]));
            }
            _ => {
                self.preview.set_title("");
                self.preview.set_subtitle(t("totp.key_bad"));
                self.code.set_label("");
            }
        }
        normalized
    }
}

pub fn destructive_dialog(
    title: Option<&str>,
    body: &str,
    action: &str,
    label: &str,
) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(title, Some(body));
    dialog.add_responses(&[("cancel", t("common.cancel")), (action, label)]);
    dialog.set_response_appearance(action, adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    dialog
}

/// Explains what keeping the key here gives up; only 我了解風險 lets `answered` get true.
pub fn totp_risk_dialog(answered: impl Fn(bool) + 'static) -> adw::AlertDialog {
    let dialog = destructive_dialog(
        Some(t("totp.enable_title")),
        &format!("{}\n\n{}", t("totp.risk"), t("totp.risk_advice")),
        "enable",
        t("common.turn_on"),
    );
    dialog.set_response_enabled("enable", false);
    let understood = gtk::CheckButton::with_label(t("totp.understood"));
    understood.connect_toggled(glib::clone!(
        #[weak]
        dialog,
        move |check| dialog.set_response_enabled("enable", check.is_active())
    ));
    dialog.set_extra_child(Some(&understood));
    dialog.connect_response(None, move |_, response| answered(response == "enable"));
    dialog
}

/// Asks before removing an account and its saved password.
pub fn remove_account_dialog(input: &relm4::Sender<Msg>, account: &Account) -> adw::AlertDialog {
    let dialog = destructive_dialog(
        Some(t("account.remove_title")),
        &tf(
            if account.saved_totp {
                "account.remove_password_totp"
            } else {
                "account.remove_password"
            },
            &[("name", account.label())],
        ),
        "remove",
        t("common.remove"),
    );
    let id = account.id.clone();
    let sender = input.clone();
    dialog.connect_response(Some("remove"), move |_, _| {
        sender.emit(Msg::RemoveAccount(id.clone()))
    });
    dialog
}

pub fn new_profile(input: &relm4::Sender<Msg>, existing: Vec<String>) -> adw::AlertDialog {
    let sender = input.clone();
    profile_name_dialog(
        t("profile.new"),
        None,
        t("common.create"),
        "",
        existing,
        move |name| sender.emit(Msg::CreateProfile(name)),
    )
}

pub fn rename_profile(
    input: &relm4::Sender<Msg>,
    from: &str,
    others: Vec<String>,
    syncs: bool,
) -> adw::AlertDialog {
    let sender = input.clone();
    let old = from.to_owned();
    profile_name_dialog(
        &tf("profile.rename_title", &[("name", from)]),
        Some(&crate::logic::rename_note(syncs)),
        t("common.rename"),
        from,
        others,
        move |to| {
            sender.emit(Msg::RenameProfile {
                from: old.clone(),
                to,
            })
        },
    )
}

/// Asks before a profile's folder goes to the trash.
pub fn delete_profile(input: &relm4::Sender<Msg>, name: &str, syncs: bool) -> adw::AlertDialog {
    let dialog = destructive_dialog(
        Some(&tf("profile.delete_title", &[("name", name)])),
        &crate::logic::delete_note(syncs),
        "delete",
        t("common.delete"),
    );
    let sender = input.clone();
    let name = name.to_owned();
    dialog.connect_response(Some("delete"), move |_, _| {
        sender.emit(Msg::DeleteProfile(name.clone()))
    });
    dialog
}

/// Asks for a profile name, checked as it is typed; `apply` gets it once confirmed.
fn profile_name_dialog(
    title: &str,
    body: Option<&str>,
    action: &str,
    initial: &str,
    existing: Vec<String>,
    apply: impl Fn(String) + 'static,
) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(title), body);
    dialog.add_responses(&[("cancel", t("common.cancel")), ("create", action)]);
    dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("create"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("create", false);
    let name = adw::EntryRow::builder()
        .text(initial)
        .title(t("common.name"))
        .max_length(32)
        .activates_default(true)
        .build();
    let list = boxed_list(&[name.upcast_ref()]);
    let hint = label(t("profile.name_rule"), &["dim-label", "caption"]);
    hint.set_xalign(0.0);
    hint.set_wrap(true);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&list);
    content.append(&hint);
    dialog.set_extra_child(Some(&content));
    let alert = dialog.clone();
    name.connect_changed(move |name| {
        let text = name.text();
        let result = crate::logic::check_new_profile(&text, &existing);
        hint.set_label(result.err().unwrap_or(t("profile.name_rule")));
        hint.set_class_active("dim-label", result.is_ok());
        hint.set_class_active("error", result.is_err());
        alert.set_response_enabled("create", !text.is_empty() && result.is_ok());
    });
    dialog.connect_response(Some("create"), move |_, _| apply(name.text().to_string()));
    dialog
}

pub fn shortcuts() -> adw::ShortcutsDialog {
    let dialog = adw::ShortcutsDialog::new();
    let section = adw::ShortcutsSection::new(Some(t("settings.general")));
    section.add(adw::ShortcutsItem::new(t("app.settings"), "<Control>comma"));
    section.add(adw::ShortcutsItem::new(
        t("app.shortcuts"),
        "<Control>question",
    ));
    section.add(adw::ShortcutsItem::new(t("app.close_window"), "<Control>w"));
    dialog.add(section);
    dialog
}

pub fn about() -> adw::Dialog {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let title = adw::WindowTitle::new(t("app.about"), "");
    content.append(&adw::HeaderBar::builder().title_widget(&title).build());
    let body = gtk::Box::new(gtk::Orientation::Vertical, 20);
    body.set_margin_all(20);
    body.set_vexpand(true);
    let identity = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let icon = gtk::Image::from_icon_name("com.progamesigner.Aetheryte");
    icon.set_pixel_size(56);
    identity.append(&icon);
    let details = gtk::Box::new(gtk::Orientation::Vertical, 4);
    for line in [
        label("Aetheryte", &["title-2"]),
        label(env!("CARGO_PKG_VERSION"), &["dim-label"]),
        label("progamesigner", &["dim-label", "caption"]),
    ] {
        line.set_xalign(0.0);
        details.append(&line);
    }
    identity.append(&details);
    body.append(&identity);
    body.append(&crate::licenses::view());
    content.append(&body);
    adw::Dialog::builder()
        .title(t("app.about"))
        .content_width(680)
        .content_height(680)
        .child(&content)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display, run with xvfb-run -a"]
    fn buttons_follow_language_and_confirm_destructive_actions() {
        adw::init().unwrap();
        let (input, messages) = relm4::channel();
        let update = update_pill(&input);
        let changes = [
            "sync.both_changed",
            "sync.here_deleted",
            "sync.there_deleted",
        ]
        .map(|key| (key, conflict_change(Message::key(key))));
        let later = update
            .action
            .prev_sibling()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        for language in Language::ALL {
            crate::words::set_language(language);
            for (key, label) in &changes {
                assert_eq!(label.text().as_str(), t(key));
            }
            assert_eq!(later.label().as_deref(), Some(t("common.later")));
            assert!(update.action.has_css_class("suggested-action"));
            assert!(!later.has_css_class("suggested-action"));
            later.emit_clicked();
            update.action.emit_clicked();
            input.emit(Msg::Close);
            assert!(matches!(messages.recv_sync(), Some(Msg::UpdateLater)));
            assert!(matches!(messages.recv_sync(), Some(Msg::UpdateAction)));
            assert!(matches!(messages.recv_sync(), Some(Msg::Close)));

            let risk = totp_risk_dialog(|_| {});
            let check = risk
                .extra_child()
                .and_downcast::<gtk::CheckButton>()
                .unwrap();
            for accepted in [false, true, false] {
                check.set_active(accepted);
                assert_eq!(risk.is_response_enabled("enable"), accepted);
            }
            for (dialog, action) in [
                (risk, "enable"),
                (remove_account_dialog(&input, &Account::default()), "remove"),
                (delete_profile(&input, "test", false), "delete"),
            ] {
                assert_eq!(dialog.close_response(), "cancel");
                assert_ne!(dialog.default_response().as_deref(), Some(action));
                assert_eq!(
                    dialog.response_appearance(action),
                    adw::ResponseAppearance::Destructive
                );
            }
        }
    }
}
