//! Reusable overlay menu at the bottom window edge.
//!
//! Currently it shows the Which-Key continuations of a key sequence. Later
//! overlays (command palette, context actions) can use the same area.

use gtk4 as gtk;
use gtk4::prelude::*;
use zuki_core::i18n::t0;

pub(crate) struct BottomMenu {
    revealer: gtk::Revealer,
    title: gtk::Label,
    list: gtk::Box,
}

impl BottomMenu {
    pub(crate) fn new() -> Self {
        let title = gtk::Label::builder().xalign(0.0).build();
        title.add_css_class("keycap");

        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(300)
            .child(&list)
            .build();

        let hint = gtk::Label::builder()
            .xalign(0.0)
            .label(t0("y-esc-cancel"))
            .build();
        hint.add_css_class("dim-label");
        hint.add_css_class("caption");

        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.add_css_class("which-key");
        card.set_size_request(460, -1);
        card.append(&title);
        card.append(&scroll);
        card.append(&hint);

        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .transition_duration(140)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(10)
            .build();
        revealer.set_child(Some(&card));
        revealer.set_reveal_child(false);

        Self {
            revealer,
            title,
            list,
        }
    }

    pub(crate) fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    /// Replaces the content and blends the menu in. `entries` are
    /// `(key, description)` pairs.
    pub(crate) fn show(&self, title: &str, entries: &[(String, String)]) {
        self.title.set_text(title);
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        for (key, description) in entries {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);

            let key_label = gtk::Label::builder()
                .label(key)
                .width_chars(6)
                .xalign(0.5)
                .build();
            key_label.add_css_class("keycap");

            let description_label = gtk::Label::builder()
                .label(description)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(36)
                .build();
            description_label.set_tooltip_text(Some(description));

            row.append(&key_label);
            row.append(&description_label);
            self.list.append(&row);
        }
        self.revealer.set_reveal_child(true);
    }

    pub(crate) fn hide(&self) {
        self.revealer.set_reveal_child(false);
    }

    pub(crate) fn is_shown(&self) -> bool {
        self.revealer.reveals_child()
    }

    pub(crate) fn entry_count(&self) -> u32 {
        let mut count = 0;
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            count += 1;
            child = widget.next_sibling();
        }
        count
    }
}
