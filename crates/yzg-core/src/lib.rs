//! Reine Kernlogik: Dateieinträge, Zustand, Actions und Reducer.
//!
//! Dieses Crate kennt kein GTK und keine Threads. Die UI sendet [`Action`]s,
//! der Reducer verändert den [`AppState`] und liefert [`Effect`]s, die von der
//! UI in Worker-Jobs übersetzt werden.

pub mod action;
pub mod archive;
pub mod entry;
pub mod fileinfo;
pub mod state;

pub use action::{Action, Effect, actions_from_binding};
pub use archive::{
    ArchiveKind, default_compress_name, ensure_archive_ext, trim_archive_ext,
};
pub use entry::{EntryKind, FileEntry};
pub use state::{
    AppState, CoreEvent, NavigationKind, SortBy, SortOrder, Status, apply_event, reduce,
};
