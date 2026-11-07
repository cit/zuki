//! Task-Manager-Overlay (yazi `w`): Liste laufender und zuletzt
//! abgeschlossener Datei-Ops als modale Karte in der Fenster-Mitte.
//!
//! Filtert sich selbst aus dem globalen Key-Routing heraus: solange das
//! Overlay offen ist, gehen Tasten in [`TasksOverlay::handle_key`] (j/k/x/
//! Enter/Esc/w), der Rest der App ist blockiert (Yazi-`[tasks]`-Kontext).

use gtk4 as gtk;
use gtk4::prelude::*;

/// Wie ein Task in der Liste dargestellt wird.
#[derive(Clone, Debug)]
pub(crate) struct TaskRow {
    /// Fortschritt: erledigte Einheiten (Dateien), `None` = indeterminiert.
    pub done: Option<usize>,
    pub total: Option<usize>,
    /// Anzeigezeile, z. B. „Copy 3 items → /tmp" oder „Delete report.txt".
    pub label: String,
    /// Laufend vs. abgeschlossen/abgebrochen (wird ausgegraut).
    pub running: bool,
}

#[derive(Clone)]
pub(crate) struct TasksOverlay {
    revealer: gtk::Revealer,
    list: gtk::ListBox,
    summary: gtk::Label,
    selection: std::rc::Rc<std::cell::Cell<usize>>,
}

impl TasksOverlay {
    pub(crate) fn new() -> Self {
        let title = gtk::Label::builder()
            .label("Tasks")
            .xalign(0.0)
            .build();
        title.add_css_class("keycap");

        let summary = gtk::Label::builder().xalign(1.0).build();
        summary.add_css_class("yzg-tasks-summary");

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&title);
        head.append(&{
            let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            spacer
        });
        head.append(&summary);

        let list = gtk::ListBox::new();
        list.add_css_class("yzg-tasks-list");
        list.set_selection_mode(gtk::SelectionMode::None);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("which-key");
        card.set_size_request(520, -1);
        card.append(&head);
        card.append(&list);

        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .transition_duration(140)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::End)
            .margin_bottom(48)
            .build();
        revealer.set_child(Some(&card));
        revealer.set_reveal_child(false);

        Self {
            revealer,
            list,
            summary,
            selection: std::rc::Rc::new(std::cell::Cell::new(0)),
        }
    }

    pub(crate) fn widget(&self) -> &gtk::Revealer {
        &self.revealer
    }

    pub(crate) fn is_open(&self) -> bool {
        self.revealer.property("reveal-child")
    }

    pub(crate) fn open(&self) {
        self.revealer.set_reveal_child(true);
    }

    pub(crate) fn close(&self) {
        self.revealer.set_reveal_child(false);
    }

    /// Aktuell markierte Zeile (Index in der letzten `render`-Liste).
    pub(crate) fn selection(&self) -> usize {
        self.selection.get()
    }

    /// Baut die Zeilen neu. Hält die Selektion stabil (geclamped) und
    /// summiert den Gesamt-Fortschritt für die Kopfzeile.
    pub(crate) fn render(&self, rows: &[TaskRow]) {
        while let Some(first) = self.list.first_child() {
            self.list.remove(&first);
        }
        let sel = self.selection.get().min(rows.len().saturating_sub(1));
        self.selection.set(sel);

        let mut running = 0usize;
        for (i, row) in rows.iter().enumerate() {
            let title = gtk::Label::builder().xalign(0.0).build();
            // Markup: Label kommt aus unseren eigenen Strings (Paste/Remove-
            // Labels werden beim Job-Start escaped gebaut).
            title.set_markup(&row.label);
            if !row.running {
                title.add_css_class("dim-label");
            } else {
                running += 1;
            }

            let progress_text = match (row.done, row.total) {
                (Some(d), Some(t)) if t > 0 => format!("{d}/{t}"),
                (_, Some(t)) => format!("0/{t}"),
                _ => "…".to_string(),
            };
            let progress = gtk::Label::builder()
                .label(&progress_text)
                .xalign(1.0)
                .build();
            if !row.running {
                progress.add_css_class("dim-label");
            }

            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            line.append(&title);
            line.append(&{
                let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                spacer.set_hexpand(true);
                spacer
            });
            line.append(&progress);

            let row_widget = gtk::ListBoxRow::new();
            row_widget.set_child(Some(&line));
            if i == sel {
                row_widget.add_css_class("yzg-tasks-selected");
            }
            self.list.append(&row_widget);
        }

        self.summary.set_label(&if rows.is_empty() {
            "No tasks".to_string()
        } else {
            format!(
                "{} running · {} total",
                running,
                rows.len()
            )
        });
    }

    /// Tastatur: liefert `Some(Move)` für j/k/↑/↓ mit neuer Selektion,
    /// andere Tasten entscheidet der Aufrufer (Enter/x/Esc).
    pub(crate) fn move_selection(&self, up: bool, row_count: usize) -> usize {
        if row_count == 0 {
            return 0;
        }
        let cur = self.selection.get();
        let next = if up {
            cur.saturating_sub(1)
        } else {
            (cur + 1).min(row_count - 1)
        };
        self.selection.set(next);
        next
    }
}
