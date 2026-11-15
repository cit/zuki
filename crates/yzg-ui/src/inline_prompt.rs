//! Inline-Prompt unten im Fenster — für Find (`/`/`?`) und Filter (`f`).
//!
//! Anders als `BottomMenu` (Which-Key) ist dies kein Selektionsmenü, sondern
//! ein dauerhaftes Entry-Feld: jede Änderung kann synchron in den Reducer
//! gehen, Enter bestätigt, Esc bricht ab. Während der Prompt offen ist,
//! wird das globale Keymap am Fenster stumm geschaltet — Tasten gehören
//! ausschließlich dem Entry.

use gtk4 as gtk;
use gtk4::prelude::*;

/// Welche Funktion der Prompt gerade erfüllt — Find braucht eine Richtung,
/// Filter nicht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromptKind {
    /// `/`-Suche (vorwärts).
    FindForward,
    /// `?`-Suche (rückwärts).
    FindPrevious,
    /// `f`-Filter.
    Filter,
    /// `t r`-Tab-Rename. Kein Live-Update — erst Enter committet.
    TabRename,
    /// `;`/`shell --interactive`: externes Kommando eintippen, Enter
    /// führt es via `sh -c` im cwd aus. Kein Live-Update — erst
    /// Enter committet.
    Shell,
    /// `ca`: Archiv-Namen-Prompt. Vorbefüllt mit dem Cursor-Name ohne
    /// Extension (vorselektiert, damit man überschreiben kann). Kein
    /// Live-Update — erst Enter committet (`Action::Compress`).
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

    fn placeholder(self) -> &'static str {
        match self {
            PromptKind::FindForward | PromptKind::FindPrevious => "Find pattern …",
            PromptKind::Filter => "Filter pattern …",
            PromptKind::TabRename => "Tab name (empty = auto) …",
            PromptKind::Shell => "shell command (empty = cancel) …",
            PromptKind::Compress => "archive name (empty = cancel) …",
        }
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
            .placeholder_text("Pattern …")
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

    /// Öffnet den Prompt in einem leeren Zustand für `kind`.
    pub(crate) fn open(&self, kind: PromptKind) {
        self.open_with_initial(kind, "");
    }

    /// Öffnet den Prompt mit vorbefülltem Entry-Text und selektiert
    /// den ganzen Inhalt, damit der Nutzer direkt überschreiben kann
    /// (Rename-Fall: bisheriger Name ist vorselektiert).
    pub(crate) fn open_with_initial(&self, kind: PromptKind, text: &str) {
        self.prefix.set_text(kind.prefix());
        self.entry.set_placeholder_text(Some(kind.placeholder()));
        // `set_text` feuert `changed`; für Rename ist der Handler ohnehin
        // eine No-Op, bei Find/Filter waere das ein Reducer-Poke auf den
        // alten Query-Text — deshalb setzen wir den Text immer in
        // `open_with_initial`, wo `open()` mit "" aufruft.
        self.entry.set_text(text);
        if !text.is_empty() {
            self.entry.select_region(0, -1);
        }
        // Cursor ans Ende, falls nichts selektiert ist.
        self.entry.set_position(-1);
        self.revealer.set_reveal_child(true);
        // Fokus ins Entry, sobald das Revealer-Klappt aufgeklappt ist.
        let target = self.entry.clone();
        glib::idle_add_local_once(move || {
            target.grab_focus();
        });
    }

    pub(crate) fn close(&self) {
        self.revealer.set_reveal_child(false);
    }

    /// True, wenn der Prompt sichtbar sein soll. Nicht `reveals_child()`
    /// verwenden — das ist während der Slide-Animation „halb offen“, wir
    /// brauchen den Soll-Zustand für die logischen Guards.
    pub(crate) fn is_open(&self) -> bool {
        // GTK nennt die Property `reveal-child`; der Getter heißt analog dem
        // Setter `get_reveal_child`. Nicht zu verwechseln mit `reveals_child`,
        // das ist True während der Animation.
        self.revealer.property("reveal-child")
    }
}
