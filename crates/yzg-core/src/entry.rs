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
}
