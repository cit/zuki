//! Task-Manager overlay (yazi `w`): list of running and most recently
//! finished file ops as a modal card in the middle of the window.
//!
//! Filters itself out of the global key routing: while the
//! overlay is open, keys go to [`TasksOverlay::handle_key`] (j/k/x/
//! Enter/Esc/w), the rest of the app is blocked (Yazi `[tasks]` context).

use gtk4 as gtk;
use gtk4::prelude::*;
use zuki_core::i18n::{Value, t, t0};

/// How a task is displayed in the list.
#[derive(Clone, Debug)]
pub(crate) struct TaskRow {
    /// Progress: completed units (files), `None` = indeterminate.
    pub done: Option<usize>,
    pub total: Option<usize>,
    /// Display line, e.g. "Copy 3 items → /tmp" or "Delete report.txt".
    pub label: String,
    /// Running vs. finished/aborted (will be greyed out).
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
            .label(t0("y-tasks-title"))
            .xalign(0.0)
            .build();
        title.add_css_class("keycap");

        let summary = gtk::Label::builder().xalign(1.0).build();
        summary.add_css_class("zuki-tasks-summary");

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&title);
        head.append(&{
            let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            spacer
        });
        head.append(&summary);

        let list = gtk::ListBox::new();
        list.add_css_class("zuki-tasks-list");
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

    /// Currently marked row (index in the last `render` list).
    pub(crate) fn selection(&self) -> usize {
        self.selection.get()
    }

    /// Rebuilds the rows. Keeps the selection stable (clamped) and
    /// sums the total progress for the header line.
    pub(crate) fn render(&self, rows: &[TaskRow]) {
        while let Some(first) = self.list.first_child() {
            self.list.remove(&first);
        }
        let sel = self.selection.get().min(rows.len().saturating_sub(1));
        self.selection.set(sel);

        let mut running = 0usize;
        for (i, row) in rows.iter().enumerate() {
            let title = gtk::Label::builder().xalign(0.0).build();
            // Markup: the label comes from our own strings (paste/remove
            // labels are built escaped at job start).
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
                row_widget.add_css_class("zuki-tasks-selected");
            }
            self.list.append(&row_widget);
        }

        self.summary.set_label(&if rows.is_empty() {
            t0("y-no-tasks")
        } else {
            t(
                "y-tasks-summary",
                &[
                    ("running", Value::num(running as i64)),
                    ("total", Value::num(rows.len() as i64)),
                ],
            )
        });
    }

    /// Keyboard: returns `Some(Move)` for j/k/↑/↓ with a new selection,
    /// other keys are decided by the caller (Enter/x/Esc).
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
