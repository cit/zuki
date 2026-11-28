//! Inline prompt at the bottom of the window — for find (`/`/`?`) and filter (`f`).
//!
//! Unlike `BottomMenu` (Which-Key), this is not a selection menu but
//! a permanent entry field: every change can flow synchronously into the
//! reducer, Enter confirms, Esc aborts. While the prompt is open,
//! the global keymap on the window is muted — keys belong
//! exclusively to the entry.

use gtk4 as gtk;
use gtk4::prelude::*;
use zuki_core::i18n::t0;

/// Which function the prompt is fulfilling right now — find needs a direction,
/// filter does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromptKind {
    /// `/` search (forward).
    FindForward,
    /// `?` search (backward).
    FindPrevious,
    /// `f` filter.
    Filter,
    /// `t r` tab rename. No live update — only Enter commits.
    TabRename,
    /// `;`/`shell --interactive`: type an external command, Enter
    /// runs it via `sh -c` in cwd. No live update — only
    /// Enter commits.
    Shell,
    /// `ca`: archive-name prompt. Prefilled with the cursor name without
    /// extension (preselected so you can overwrite it). No
    /// live update — only Enter commits (`Action::Compress`).
    Compress,
}

impl PromptKind {
    fn prefix(self) -> &'static str {
        match self {
            PromptKind::FindForward => "/",
            PromptKind::FindPrevious => "?",
            PromptKind::Filter => "F",
            PromptKind::TabRename => "T",
            PromptKind::Shell => "$",
            PromptKind::Compress => "C",
        }
    }

    fn placeholder(self) -> String {
        t0(match self {
            PromptKind::FindForward | PromptKind::FindPrevious => "y-prompt-find",
            PromptKind::Filter => "y-prompt-filter",
            PromptKind::TabRename => "y-prompt-tab",
            PromptKind::Shell => "y-prompt-shell",
            PromptKind::Compress => "y-prompt-compress",
        })
    }
}

#[derive(Clone)]
pub(crate) struct InlinePrompt {
    revealer: gtk::Revealer,
    prefix: gtk::Label,
    entry: gtk::Entry,
}

impl InlinePrompt {
    pub(crate) fn new() -> Self {
        let prefix = gtk::Label::builder()
            .label("/")
            .width_chars(2)
            .xalign(0.5)
            .build();
        prefix.add_css_class("keycap");

        let entry = gtk::Entry::builder()
            .placeholder_text(t0("y-prompt-pattern"))
            .hexpand(true)
            .build();

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&prefix);
        row.append(&entry);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("which-key");
        card.set_size_request(460, -1);
        card.append(&row);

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
            prefix,
            entry,
        }
    }

    pub(crate) fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    pub(crate) fn entry(&self) -> &gtk::Entry {
        &self.entry
    }

    /// Opens the prompt in an empty state for `kind`.
    pub(crate) fn open(&self, kind: PromptKind) {
        self.open_with_initial(kind, "");
    }

    /// Opens the prompt with prefilled entry text and selects
    /// the whole content so the user can directly overwrite it
    /// (rename case: the previous name is preselected).
    pub(crate) fn open_with_initial(&self, kind: PromptKind, text: &str) {
        self.prefix.set_text(kind.prefix());
        self.entry.set_placeholder_text(Some(&kind.placeholder()));
        // `set_text` fires `changed`; for rename the handler is anyway
        // a no-op; for find/filter that would be a reducer poke at the
        // old query text — so we always set the text in
        // `open_with_initial`, where `open()` is called with "".
        self.entry.set_text(text);
        // `GtkEditable::set_position` CLEARS any selection (GTK4
        // contract), so it may only run when nothing is preselected —
        // calling it after `select_region` would collapse the
        // selection and rename/compress prompts would APPEND to the
        // prefill instead of replacing it.
        if text.is_empty() {
            self.entry.set_position(-1);
        } else {
            self.entry.select_region(0, -1);
        }
        self.revealer.set_reveal_child(true);
        // Focus into the entry as soon as the revealer is unfolded.
        let target = self.entry.clone();
        glib::idle_add_local_once(move || {
            target.grab_focus();
        });
    }

    pub(crate) fn close(&self) {
        self.revealer.set_reveal_child(false);
    }

    /// True if the prompt should be visible. Not `reveals_child()`
    /// — that is "half open" during the slide animation, we
    /// need the target state for the logical guards.
    pub(crate) fn is_open(&self) -> bool {
        // GTK calls the property `reveal-child`; the getter is named
        // analogously to the setter `get_reveal_child`. Not to be confused
        // with `reveals_child`, which is true during the animation.
        self.revealer.property("reveal-child")
    }
}
