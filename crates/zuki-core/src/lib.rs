//! Pure core logic: file entries, state, actions and reducer.
//!
//! This crate knows no GTK and no threads. The UI sends [`Action`]s,
//! the reducer modifies the [`AppState`] and yields [`Effect`]s, which are
//! translated by the UI into worker jobs.

pub mod action;
pub mod archive;
pub mod clip;
pub mod context_menu;
pub mod entry;
pub mod fileinfo;
pub mod i18n;
pub mod mouse;
pub mod state;

pub use action::{Action, CopyType, Effect, actions_from_binding, expand_path};
pub use archive::{ArchiveKind, default_compress_name, ensure_archive_ext, trim_archive_ext};
pub use clip::clip_text;
pub use entry::{EntryKind, FileEntry, PreviewRefresh, entries_unchanged, preview_refresh};
pub use state::{
    AppState, CoreEvent, NavigationKind, SortBy, SortOrder, Status, apply_event, paste_focus,
    reduce,
};
