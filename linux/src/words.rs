//! The interface's words in the language in use, and the widgets that follow a change of it.

use std::cell::RefCell;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use aetheryte_core::text::{Language, Message, Platform, Texts, texts};
use relm4::gtk::{self, glib, pango, prelude::*};

static TEXTS: LazyLock<[Texts; Language::ALL.len()]> =
    LazyLock::new(|| Language::ALL.map(|language| texts(language, Platform::Linux)));
/// An index into Language::ALL; the tray reads it off the main thread.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Shows a widget's words again; false once the widget is gone.
type Show = Box<dyn Fn() -> bool>;

thread_local! {
    static LIVE: RefCell<Vec<Show>> = const { RefCell::new(Vec::new()) };
}

pub fn language() -> Language {
    Language::ALL[CURRENT.load(Ordering::Relaxed)]
}

/// Changes every word on screen that `live` put there.
pub fn set_language(language: Language) {
    CURRENT.store(language as usize, Ordering::Relaxed);
    let mut widgets = LIVE.take();
    widgets.retain(|show| show());
    LIVE.with_borrow_mut(|live| live.append(&mut widgets));
    for window in gtk::Window::list_toplevels() {
        typeset(&window);
    }
}

/// Draws the characters that Chinese and Japanese share in the shapes of the language in use.
pub fn typeset(widget: &gtk::Widget) {
    let language = pango::Language::from_string(language().tag());
    widget.pango_context().set_language(Some(&language));
    widget.queue_resize();
    let mut child = widget.first_child();
    while let Some(widget) = child {
        typeset(&widget);
        child = widget.next_sibling();
    }
}

/// The text of a key; an unknown key shows itself.
pub fn t(key: &'static str) -> &'static str {
    TEXTS[language() as usize].get(key).copied().unwrap_or(key)
}

/// The text of a key with its values filled in.
pub fn tf(key: &str, values: &[(&str, &str)]) -> String {
    show(
        &values
            .iter()
            .fold(Message::key(key), |message, (name, value)| {
                message.with(name, *value)
            }),
    )
}

pub fn show(message: &Message) -> String {
    message.show(&TEXTS[language() as usize])
}

/// Two sentences in a row; only languages that end them with "." need a space between.
pub fn sentences(first: &str, second: &str) -> String {
    let space = if first.ends_with('.') { " " } else { "" };
    format!("{first}{space}{second}")
}

/// Sets a widget's words now and again whenever the language changes, for as long as it lives.
pub fn live<W: IsA<glib::Object>>(widget: &W, show: impl Fn(&W) + 'static) {
    show(widget);
    if let Some(widget) = widget.dynamic_cast_ref::<gtk::Widget>() {
        typeset(widget);
    }
    let widget = widget.downgrade();
    LIVE.with_borrow_mut(|live| {
        live.push(Box::new(move || {
            widget.upgrade().inspect(|widget| show(widget)).is_some()
        }))
    });
}
