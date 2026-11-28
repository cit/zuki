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

#[cfg(test)]
mod tests {
    use super::*;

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
