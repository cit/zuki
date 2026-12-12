//! File entry as a plain data structure (no I/O).

use std::fmt;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryKind {
    Directory,
    File,
    Symlink,
    Other,
}

impl EntryKind {
    pub fn is_dir(self) -> bool {
        matches!(self, EntryKind::Directory)
    }
}

impl fmt::Display for EntryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EntryKind::Directory => "directory",
            EntryKind::File => "file",
            EntryKind::Symlink => "symlink",
            EntryKind::Other => "other",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// UI projection: whether this entry is currently in
    /// `AppState::selected`. Set when the store is built; the core state
    /// remains the `BTreeSet<entries_idx>`. Default: false.
    pub selected: bool,
    /// Raw symlink target as stored on disk, `Some` only for symlinks.
    /// Shown in the listing as `name -> target` (yazi parity).
    pub symlink_target: Option<String>,
}

impl FileEntry {
    /// Constructor without UI flags; `selected` defaults to `false`.
    pub fn bare(
        name: String,
        path: PathBuf,
        kind: EntryKind,
        size: u64,
        modified: Option<SystemTime>,
        symlink_target: Option<String>,
    ) -> Self {
        Self {
            name,
            path,
            kind,
            size,
            modified,
            selected: false,
            symlink_target,
        }
    }
}

impl FileEntry {
    pub fn is_dir(&self) -> bool {
        self.kind.is_dir()
    }

    /// Listing display: plain name, or `name -> target` for symlinks
    /// (yazi parity, e.g. `makefile -> ../Makefile`).
    pub fn display_name(&self) -> String {
        match &self.symlink_target {
            Some(target) => format!("{} -> {}", self.name, target),
            None => self.name.clone(),
        }
    }
}

impl fmt::Display for FileEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

/// Whether two listings of the same directory are content-identical:
/// equal length and, position by position, equal name, kind, size,
/// mtime and symlink target. The UI projection flag `selected` is
/// deliberately NOT compared — it is set when the store is built, not
/// when the directory is read.
///
/// Used by the UI to skip no-op FS-watch reloads: transient files
/// (tool sockets, lock files, temp files) are created and deleted
/// within the debounce window, so the re-read usually yields exactly
/// the old listing — rebuilding the store for that would only cause
/// a visible list flicker and a busy main thread.
pub fn entries_unchanged(old: &[FileEntry], new: &[FileEntry]) -> bool {
    old.len() == new.len()
        && old.iter().zip(new.iter()).all(|(a, b)| {
            a.name == b.name
                && a.kind == b.kind
                && a.size == b.size
                && a.modified == b.modified
                && a.symlink_target == b.symlink_target
        })
}

/// What an in-place listing reload means for the preview of the
/// cursor entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewRefresh {
    /// Same file, unchanged (size, mtime, kind, link target): keep the
    /// preview as it is — no flicker when OTHER files in the directory
    /// change.
    Keep,
    /// Same file, changed on disk: re-render it in place, keeping the
    /// PDF page and the text scroll position.
    InPlace,
    /// Another entry (or a navigation reload): a fresh preview.
    Fresh,
}

/// Decides how the preview follows a listing reload. `old`/`new` are
/// the cursor entry before and after; `in_place` = FS-watch / tab
/// refresh reload (navigation reloads always get a fresh preview).
pub fn preview_refresh(
    old: Option<&FileEntry>,
    new: Option<&FileEntry>,
    in_place: bool,
) -> PreviewRefresh {
    match (old, new) {
        (Some(a), Some(b)) if in_place && a.path == b.path => {
            if a.kind == b.kind
                && a.size == b.size
                && a.modified == b.modified
                && a.symlink_target == b.symlink_target
            {
                PreviewRefresh::Keep
            } else {
                PreviewRefresh::InPlace
            }
        }
        _ => PreviewRefresh::Fresh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_follows_only_a_changed_cursor_file() {
        let t0 = std::time::UNIX_EPOCH + std::time::Duration::from_secs(10);
        let t1 = std::time::UNIX_EPOCH + std::time::Duration::from_secs(11);
        let file = |name: &str, size, modified| {
            FileEntry::bare(
                name.to_string(),
                PathBuf::from("/w").join(name),
                EntryKind::File,
                size,
                Some(modified),
                None,
            )
        };
        let a = file("a.log", 10, t0);
        // Unchanged cursor file (another file changed): keep.
        assert_eq!(
            preview_refresh(Some(&a), Some(&a), true),
            PreviewRefresh::Keep
        );
        // Grown or touched: re-render in place.
        assert_eq!(
            preview_refresh(Some(&a), Some(&file("a.log", 20, t0)), true),
            PreviewRefresh::InPlace
        );
        assert_eq!(
            preview_refresh(Some(&a), Some(&file("a.log", 10, t1)), true),
            PreviewRefresh::InPlace
        );
        // Cursor landed on another entry (the old one was deleted).
        assert_eq!(
            preview_refresh(Some(&a), Some(&file("b.log", 10, t0)), true),
            PreviewRefresh::Fresh
        );
        // Navigation reloads are always fresh, empty listings too.
        assert_eq!(
            preview_refresh(Some(&a), Some(&a), false),
            PreviewRefresh::Fresh
        );
        assert_eq!(preview_refresh(None, Some(&a), true), PreviewRefresh::Fresh);
        assert_eq!(preview_refresh(Some(&a), None, true), PreviewRefresh::Fresh);
    }

    fn entry(name: &str, target: Option<&str>) -> FileEntry {
        FileEntry::bare(
            name.to_string(),
            PathBuf::from("/work").join(name),
            EntryKind::File,
            0,
            None,
            target.map(str::to_string),
        )
    }

    #[test]
    fn display_name_shows_symlink_target_arrow() {
        assert_eq!(
            entry("makefile", Some("../Makefile")).display_name(),
            "makefile -> ../Makefile"
        );
        assert_eq!(entry("plain", None).display_name(), "plain");
    }

    #[test]
    fn entries_unchanged_accepts_identical_listings() {
        let a = vec![entry("a.txt", None), entry("b.txt", Some("/target"))];
        let b = vec![entry("a.txt", None), entry("b.txt", Some("/target"))];
        assert!(entries_unchanged(&a, &b));
        assert!(entries_unchanged(&[], &[]));
    }

    #[test]
    fn entries_unchanged_detects_content_changes() {
        let old = vec![entry("a.txt", None), entry("b.txt", Some("/target"))];
        let mut new = old.clone();

        new[0].name = "a2.txt".to_string();
        assert!(!entries_unchanged(&old, &new));
        new[0].name = "a.txt".to_string();

        new[0].size = 42;
        assert!(!entries_unchanged(&old, &new));
        new[0].size = 0;

        new[1].modified = Some(SystemTime::now());
        assert!(!entries_unchanged(&old, &new));
        new[1].modified = None;

        new[1].kind = EntryKind::Directory;
        assert!(!entries_unchanged(&old, &new));
        new[1].kind = EntryKind::File;

        new[1].symlink_target = Some("/other".to_string());
        assert!(!entries_unchanged(&old, &new));
    }

    #[test]
    fn entries_unchanged_rejects_different_lengths() {
        let one = vec![entry("a", None)];
        assert!(!entries_unchanged(&one, &[]));
        assert!(!entries_unchanged(&[], &one));
    }

    #[test]
    fn entries_unchanged_ignores_selected_flag() {
        let old = vec![entry("a", None)];
        let mut new = old.clone();
        new[0].selected = true;
        assert!(entries_unchanged(&old, &new));
    }
}
