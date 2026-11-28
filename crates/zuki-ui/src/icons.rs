//! Themed icons for directory entries (FR-CFG-008, "GTK symbolic" mode).
//!
//! The file type comes from the shared MIME database via GIO and is
//! guessed from the file name only, so binding a row never touches the
//! disk. GIO answers with a preference list such as
//! `image-png-symbolic`, `image-x-generic-symbolic`, `image-png`,
//! `image-x-generic`; the icon theme renders the first name it has.
//!
//! Only the `-symbolic` names are kept and a generic symbolic file icon
//! is appended. That keeps the file list monochrome: Adwaita, for
//! example, has no `text-x-script-symbolic` but a full-color
//! `text-x-script`, which would otherwise be picked for scripts and JSON.
//! `gio::ThemedIcon` adds the non-symbolic variants back as a last
//! resort, but only after the generic symbolic icon, so they matter only
//! for themes without it.
//!
//! **Directories are the deliberate exception:** they use the theme's
//! full-color `folder` icon (the classic blue GNOME folder). A monochrome
//! `folder-symbolic` outline is hard to distinguish from file icons at
//! list size, while the colored folder reads instantly (Nautilus look).

use gio::prelude::*;
use zuki_core::{EntryKind, FileEntry};

/// Last resort for every file: the plain "document" icon.
const GENERIC_FILE: &str = "text-x-generic-symbolic";
/// The theme's full-color folder (see the module docs why this one
/// icon is not symbolic).
const FOLDER: &str = "folder";
const SYMLINK: &str = "emblem-symbolic-link-symbolic";

/// The icon for `entry`, ready for `gtk::Image::set_from_gicon`.
pub(crate) fn icon_for(entry: &FileEntry) -> gio::ThemedIcon {
    let names = icon_names(entry);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    gio::ThemedIcon::from_names(&names)
}

/// Icon names for `entry` in order of preference (most specific first).
pub(crate) fn icon_names(entry: &FileEntry) -> Vec<String> {
    match entry.kind {
        // Directories always look like folders (full-color, see module
        // docs). The themed icons for Documents, Pictures, Music …
        // resemble the file-type icons and would make a directory look
        // like a file.
        EntryKind::Directory => vec![FOLDER.to_string()],
        // Only dangling links arrive as `Symlink`; the listing resolves
        // every other link to the type of its target.
        EntryKind::Symlink => vec![SYMLINK.to_string()],
        EntryKind::File => file_icon_names(&entry.name),
        EntryKind::Other => vec![GENERIC_FILE.to_string()],
    }
}

/// Icon names for a regular file, derived from its name alone.
fn file_icon_names(name: &str) -> Vec<String> {
    let (content_type, _uncertain) = gio::content_type_guess(Some(name), None::<&[u8]>);
    let icon = gio::content_type_get_symbolic_icon(&content_type);
    let names = icon
        .downcast_ref::<gio::ThemedIcon>()
        .map(|themed| themed.names())
        .unwrap_or_default();
    symbolic_with_fallback(names.iter().map(|name| name.as_str()))
}

/// Keeps the `-symbolic` candidates (in order, without duplicates) and
/// appends the generic file icon.
fn symbolic_with_fallback<'a>(candidates: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for candidate in candidates
        .filter(|name| name.ends_with("-symbolic"))
        .chain([GENERIC_FILE])
    {
        if !names.iter().any(|name| name == candidate) {
            names.push(candidate.to_string());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn entry(name: &str, kind: EntryKind) -> FileEntry {
        FileEntry::bare(
            name.to_string(),
            PathBuf::from("/work").join(name),
            kind,
            0,
            None,
            None,
        )
    }

    #[test]
    fn keeps_symbolic_names_in_order_and_appends_the_generic_icon() {
        let names = symbolic_with_fallback(
            [
                "image-png-symbolic",
                "image-x-generic-symbolic",
                "image-png",
                "image-x-generic",
            ]
            .into_iter(),
        );
        assert_eq!(
            names,
            [
                "image-png-symbolic",
                "image-x-generic-symbolic",
                "text-x-generic-symbolic"
            ]
        );
    }

    #[test]
    fn generic_icon_is_not_duplicated() {
        let names = symbolic_with_fallback(
            [
                "text-plain-symbolic",
                "text-x-generic-symbolic",
                "text-plain",
            ]
            .into_iter(),
        );
        assert_eq!(names, ["text-plain-symbolic", "text-x-generic-symbolic"]);
        // No candidates at all (unknown icon type) → just the generic icon.
        assert_eq!(
            symbolic_with_fallback(std::iter::empty()),
            ["text-x-generic-symbolic"]
        );
    }

    // The following tests read the shared MIME database of the system
    // (shared-mime-info, a dependency of GTK); they use types whose
    // generic icon has been stable for years.
    #[test]
    fn files_get_the_generic_icon_of_their_type() {
        for (name, generic) in [
            ("notes.txt", "text-x-generic-symbolic"),
            ("photo.png", "image-x-generic-symbolic"),
            ("song.mp3", "audio-x-generic-symbolic"),
            ("clip.mp4", "video-x-generic-symbolic"),
            ("backup.zip", "package-x-generic-symbolic"),
            ("sheet.ods", "x-office-spreadsheet-symbolic"),
        ] {
            let names = icon_names(&entry(name, EntryKind::File));
            assert!(
                names.iter().any(|n| n == generic),
                "{name}: expected {generic} in {names:?}"
            );
        }
    }

    #[test]
    fn every_file_icon_list_is_symbolic_and_ends_generic() {
        for name in ["photo.png", "unknown.xyz123", "noext", ".gitignore", ""] {
            let names = icon_names(&entry(name, EntryKind::File));
            assert!(
                names.iter().all(|n| n.ends_with("-symbolic")),
                "{name}: {names:?}"
            );
            assert_eq!(
                names.last().map(String::as_str),
                Some(GENERIC_FILE),
                "{name}"
            );
        }
    }

    #[test]
    fn kind_wins_over_the_name() {
        // A directory or link named like an archive is not a package.
        assert_eq!(
            icon_names(&entry("backup.zip", EntryKind::Directory)),
            ["folder"]
        );
        assert_eq!(
            icon_names(&entry("backup.zip", EntryKind::Symlink)),
            ["emblem-symbolic-link-symbolic"]
        );
        assert_eq!(
            icon_names(&entry("socket", EntryKind::Other)),
            ["text-x-generic-symbolic"]
        );
    }

    #[test]
    fn themed_icon_prefers_every_symbolic_name_over_colored_ones() {
        for name in ["photo.png", "run.sh", "data.json", "unknown.xyz123"] {
            let file = entry(name, EntryKind::File);
            let wanted = icon_names(&file);
            let names: Vec<String> = icon_for(&file)
                .names()
                .iter()
                .map(|n| n.to_string())
                .collect();
            // Our preference list comes first, unchanged …
            assert_eq!(names[..wanted.len()], wanted[..], "{name}");
            // … and whatever GLib appends is non-symbolic, i.e. the generic
            // symbolic icon is always tried before any full-color icon.
            assert!(
                names[wanted.len()..]
                    .iter()
                    .all(|n| !n.ends_with("-symbolic")),
                "{name}: {names:?}"
            );
        }
    }
}
