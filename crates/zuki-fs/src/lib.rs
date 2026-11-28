//! Filesystem access for the listing and file ops.
//!
//! This layer does synchronous I/O and only runs in the
//! listing/file ops lane of the scheduler, never on the GTK main thread.

pub mod archive;
pub mod fileinfo;
pub mod trash;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use zuki_core::i18n::{Value, t, t0};
use zuki_core::{SortBy, SortOrder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug)]
pub struct FsEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Raw symlink target as stored on disk (`read_link`), `Some` only
    /// for symlinks — independent of `kind`, which for a *valid* link
    /// is the target's type (a link to a directory is listed as a
    /// directory). Displayed in the listing as `name -> target`
    /// (yazi parity).
    pub symlink_target: Option<String>,
}

impl FsEntry {
    pub fn is_dir(&self) -> bool {
        self.kind.is_dir()
    }
}

/// Listing error; the display text follows the UI locale (see [`OpError`]).
#[derive(Debug)]
pub enum FsError {
    ReadDirectory(std::io::Error),
    NotADirectory(PathBuf),
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            FsError::ReadDirectory(error) => t(
                "y-err-read-directory",
                &[("message", Value::str(error.to_string()))],
            ),
            FsError::NotADirectory(path) => t(
                "y-err-not-directory",
                &[("path", Value::str(path.display().to_string()))],
            ),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for FsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FsError::ReadDirectory(error) => Some(error),
            FsError::NotADirectory(_) => None,
        }
    }
}

impl From<std::io::Error> for FsError {
    fn from(error: std::io::Error) -> Self {
        FsError::ReadDirectory(error)
    }
}

/// Error for copy/move/rename/create; provides source/target as context.
///
/// The display text is translated (`zuki_core::i18n`) instead of thiserror
/// attributes so the messages follow the UI locale.
#[derive(Debug)]
pub enum OpError {
    Io(std::io::Error),
    TargetExists(PathBuf),
    MissingName(PathBuf),
    NotArchive(String),
    CannotCompressAs(String),
    NotSingleFileFormat(String),
    ToolFailed { program: String, detail: String },
    EmptySources,
    ArchiveIsSource(String),
    SourceNameStartsWithDash(String),
    UnsafeArchiveEntry(String),
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            OpError::Io(error) => t("y-err-io", &[("message", Value::str(error.to_string()))]),
            OpError::TargetExists(path) => t(
                "y-err-target-exists",
                &[("path", Value::str(path.display().to_string()))],
            ),
            OpError::MissingName(path) => t(
                "y-err-missing-name",
                &[("path", Value::str(path.display().to_string()))],
            ),
            OpError::NotArchive(name) => {
                t("y-err-not-archive", &[("name", Value::str(name.clone()))])
            }
            OpError::CannotCompressAs(name) => t(
                "y-err-cannot-compress-as",
                &[("name", Value::str(name.clone()))],
            ),
            OpError::NotSingleFileFormat(name) => t(
                "y-err-not-single-file",
                &[("name", Value::str(name.clone()))],
            ),
            OpError::ToolFailed { program, detail } => t(
                "y-err-tool-failed",
                &[
                    ("program", Value::str(program.clone())),
                    ("detail", Value::str(detail.clone())),
                ],
            ),
            OpError::EmptySources => t0("y-err-empty-sources"),
            OpError::ArchiveIsSource(name) => t(
                "y-err-archive-is-source",
                &[("name", Value::str(name.clone()))],
            ),
            OpError::SourceNameStartsWithDash(name) => t(
                "y-err-source-name-dash",
                &[("name", Value::str(name.clone()))],
            ),
            OpError::UnsafeArchiveEntry(entry) => t(
                "y-err-unsafe-archive-entry",
                &[("entry", Value::str(entry.clone()))],
            ),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for OpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            OpError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for OpError {
    fn from(error: std::io::Error) -> Self {
        OpError::Io(error)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ListingOptions {
    pub show_hidden: bool,
    pub sort_by: SortBy,
    pub sort_order: SortOrder,
}

impl Default for ListingOptions {
    fn default() -> Self {
        Self {
            show_hidden: false,
            sort_by: SortBy::Alphabetical,
            sort_order: SortOrder::Ascending,
        }
    }
}

/// Last intermediate result before the complete end. Sent once at
/// least one batch of `LISTING_BATCH` entries has accumulated.
pub const LISTING_BATCH: usize = 300;

/// Reads a directory and sends sort-ready batches to `send`.
///
/// First entries land in the UI immediately, the rest follows incrementally.
/// The application of the sorting happens after the last batch, provided
/// sorting is needed. Calls receive `done=true` only with the last
/// (sorted) complete result.
///
/// Intermediate batches carry only the GROWTH since the previous batch
/// (the caller accumulates; the final batch is the full sorted list and
/// replaces the accumulation). Sending the full cumulative snapshot each
/// time would be O(n²) in the number of entries. `send` returning `false`
/// stops the read (cancellation): no final batch is sent for that run.
pub fn read_directory_incremental(
    path: &Path,
    options: &ListingOptions,
    mut send: impl FnMut(Vec<FsEntry>, bool) -> bool,
) -> Result<(), FsError> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(FsError::NotADirectory(path.to_path_buf()));
    }

    let mut entries = Vec::new();
    let mut sent = 0usize;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if let Some(entry) = build_entry(&entry, options.show_hidden) {
            entries.push(entry);
            if entries.len() % LISTING_BATCH == 0 {
                let batch = entries[sent..].to_vec();
                sent = entries.len();
                if !send(batch, false) {
                    return Ok(()); // cancelled: stop, no final batch
                }
            }
        }
    }

    // Remainder batch or total content below the batch threshold is sent
    // unsorted first, so the UI does not have to wait for the sorting.
    if entries.len() > sent {
        let batch = entries[sent..].to_vec();
        if !send(batch, false) {
            return Ok(());
        }
    }

    sort_entries(&mut entries, options);
    let _ = send(entries, true);
    Ok(())
}

fn build_entry(entry: &fs::DirEntry, show_hidden: bool) -> Option<FsEntry> {
    let name = entry.file_name().to_string_lossy().into_owned();
    if !show_hidden && name.starts_with('.') {
        return None;
    }

    let entry_path = entry.path();
    let symlink = entry.file_type().ok().is_some_and(|kind| kind.is_symlink());
    // The raw target as stored (relative or absolute) — for the
    // `name -> target` display in the listing. A failed read_link
    // (race: removed between readdir and readlink) just hides the
    // arrow, the entry itself stays listed.
    let symlink_target = if symlink {
        fs::read_link(&entry_path)
            .ok()
            .map(|target| target.to_string_lossy().into_owned())
    } else {
        None
    };
    // Links are listed as the type of their target, so a link to a
    // directory can be entered like one.
    let target = fs::metadata(&entry_path).ok();
    let kind = match &target {
        Some(metadata) if metadata.is_dir() => EntryKind::Directory,
        Some(metadata) if metadata.is_file() => EntryKind::File,
        Some(_) => EntryKind::Other,
        // The target cannot be resolved: a dangling (or looping) link.
        None if symlink => EntryKind::Symlink,
        None => EntryKind::Other,
    };
    // Size and time of a dangling link come from the link itself.
    let metadata = target.or_else(|| entry.metadata().ok());

    Some(FsEntry {
        name,
        path: entry_path,
        kind,
        size: metadata
            .as_ref()
            .map(|metadata| metadata.len())
            .unwrap_or(0),
        modified: metadata.and_then(|metadata| metadata.modified().ok()),
        symlink_target,
    })
}

/// Sorts the rest: directories always before files, then everything
/// is based on `SortBy` and `SortOrder`.
fn sort_entries(entries: &mut [FsEntry], options: &ListingOptions) {
    let descending = options.sort_order.is_descending();
    entries.sort_by(|a, b| {
        let dirs = b.kind.is_dir().cmp(&a.kind.is_dir());
        if dirs != std::cmp::Ordering::Equal {
            return dirs;
        }
        let by = match options.sort_by {
            SortBy::Alphabetical => name_cmp(a, b),
            SortBy::Extension => ext_cmp(a, b),
            SortBy::Modified => mtime_cmp(a, b),
            SortBy::Size => a.size.cmp(&b.size),
        };
        let ordered = if descending { by.reverse() } else { by };
        if ordered != std::cmp::Ordering::Equal {
            ordered
        } else {
            a.name.cmp(&b.name)
        }
    });
}

fn name_cmp(a: &FsEntry, b: &FsEntry) -> std::cmp::Ordering {
    cmp_ignore_case(&a.name, &b.name).then_with(|| a.name.cmp(&b.name))
}

fn ext_cmp(a: &FsEntry, b: &FsEntry) -> std::cmp::Ordering {
    let a_ext = Path::new(&a.name)
        .extension()
        .map(|ext| ext.to_string_lossy())
        .unwrap_or_default();
    let b_ext = Path::new(&b.name)
        .extension()
        .map(|ext| ext.to_string_lossy())
        .unwrap_or_default();
    cmp_ignore_case(&a_ext, &b_ext).then_with(|| name_cmp(a, b))
}

/// Case-insensitive lexicographic compare without materializing a
/// lowercased copy of either string (sorting compares O(N log N)
/// pairs; two `to_lowercase` allocations per pair showed up in
/// profiles). `char::to_lowercase` is allocation-free per char, so
/// this walks both lowercased sequences in lockstep. The ordering is
/// identical to comparing the fully lowercased strings.
fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ia = a.chars().flat_map(char::to_lowercase);
    let mut ib = b.chars().flat_map(char::to_lowercase);
    loop {
        match (ia.next(), ib.next()) {
            (Some(ca), Some(cb)) => {
                if ca != cb {
                    return ca.cmp(&cb);
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn mtime_cmp(a: &FsEntry, b: &FsEntry) -> std::cmp::Ordering {
    match (a.modified, b.modified) {
        (Some(left), Some(right)) => left.cmp(&right),
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, None) => name_cmp(a, b),
    }
}

/// Synchronous variant: the result is sorted immediately (all at once).
pub fn read_directory(path: &Path, options: &ListingOptions) -> Result<Vec<FsEntry>, FsError> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(FsError::NotADirectory(path.to_path_buf()));
    }

    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if let Some(entry) = build_entry(&entry, options.show_hidden) {
            entries.push(entry);
        }
    }
    sort_entries(&mut entries, options);
    Ok(entries)
}

/// Reads at most `cap` entries from a directory (the first `cap` in
/// readdir order) and returns them sorted among themselves. The second
/// result says whether the directory holds more entries than were read
/// (`truncated`) — when truncated, the true total is unknown by design.
///
/// For previews: a directory with hundreds of thousands of entries
/// would otherwise force a `metadata()` syscall per entry (see
/// `build_entry`) to display the first few names. Note the trade-off:
/// the capped set is NOT the top-`cap` of a fully sorted listing
/// (that would require the full read), but a sorted sample — fine for
/// a preview, stable across runs on unchanged directories.
pub fn read_directory_capped(
    path: &Path,
    options: &ListingOptions,
    cap: usize,
) -> Result<(Vec<FsEntry>, bool), FsError> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(FsError::NotADirectory(path.to_path_buf()));
    }

    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entries.len() >= cap {
            // Cap reached and the directory holds more: truncated.
            // Checked before building the entry so a cap of 0
            // returns zero entries.
            truncated = true;
            break;
        }
        if let Some(entry) = build_entry(&entry, options.show_hidden) {
            entries.push(entry);
        }
    }
    sort_entries(&mut entries, options);
    Ok((entries, truncated))
}

/// Formats a byte size compactly (e.g. `1.4 MiB`).
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Copies a file or a directory recursively.
///
/// The target name is derived from the source; `dst` is the target directory.
/// `force = true` overwrites existing targets, `false` aborts with
/// [`OpError::TargetExists`].
pub fn copy_tree(src: &Path, dst_dir: &Path, force: bool) -> Result<PathBuf, OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?;
    let mut target = dst_dir.join(name);
    if target.exists() && !force {
        // Generate a new target name with a numeric suffix to avoid conflict
        let stem = Path::new(name)
            .file_stem()
            .unwrap_or(name)
            .to_string_lossy();
        let ext_opt = Path::new(name).extension().map(|e| e.to_string_lossy());
        let mut count = 1usize;
        loop {
            let new_name = if let Some(ext) = &ext_opt {
                format!("{}_{}.{}", stem, count, ext)
            } else {
                format!("{}_{}", stem, count)
            };
            let candidate = dst_dir.join(&new_name);
            if !candidate.exists() {
                target = candidate;
                break;
            }
            count += 1;
        }
    }
    let metadata = fs::symlink_metadata(src)?;
    if metadata.is_dir() {
        copy_dir(src, &target, force)?;
    } else if metadata.file_type().is_symlink() {
        if target.exists() {
            fs::remove_file(&target)?;
        }
        let destination = fs::read_link(src)?;
        std::os::unix::fs::symlink(destination, &target)?;
    } else {
        if target.exists() {
            fs::remove_file(&target)?;
        }
        fs::copy(src, &target)?;
    }
    Ok(target)
}

fn copy_dir(src: &Path, dst: &Path, force: bool) -> Result<(), OpError> {
    if dst.exists() {
        if force {
            // Overwrite: we merge instead of deleting, so that
            // unaffected files in the target are preserved.
        } else {
            return Err(OpError::TargetExists(dst.to_path_buf()));
        }
    } else {
        fs::create_dir_all(dst)?;
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        copy_tree(&src.join(&name), dst, force)?;
    }
    Ok(())
}

/// Moves (renames) a file/a directory; falls back to
/// copy+delete at filesystem boundaries (EXDEV).
pub fn move_entry(src: &Path, dst_dir: &Path, force: bool) -> Result<PathBuf, OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?;
    let target = dst_dir.join(name);
    if target.exists() && !force {
        return Err(OpError::TargetExists(target));
    }
    if target.exists() {
        // Hard overwrite: remove the old target first, otherwise
        // rename(2) fails on non-empty directories.
        remove_entry(&target)?;
    }
    match fs::rename(src, &target) {
        Ok(()) => Ok(target),
        Err(error) if error.raw_os_error() == Some(18) => {
            // EXDEV: device exceeded — copy + delete.
            let made = copy_tree(src, dst_dir, force)?;
            remove_entry(src)?;
            Ok(made)
        }
        Err(error) => Err(error.into()),
    }
}

/// Removes a file or a directory recursively (permanently).
pub fn remove_entry(path: &Path) -> Result<(), OpError> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Renames `from` to the absolute path `to`.
pub fn rename_entry(from: &Path, to: &Path, force: bool) -> Result<(), OpError> {
    if to.exists() && !force {
        return Err(OpError::TargetExists(to.to_path_buf()));
    }
    if to.exists() {
        remove_entry(to)?;
    }
    fs::rename(from, to)?;
    Ok(())
}

/// Creates a file (with parent directories) or a directory.
/// `is_dir` distinguishes both cases; no-op for an existing file.
pub fn create_entry(path: &Path, is_dir: bool) -> Result<(), OpError> {
    if is_dir {
        fs::create_dir_all(path)?;
    } else {
        if path.exists() {
            return Err(OpError::TargetExists(path.to_path_buf()));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Touch-like: a new empty file, non-truncating.
        fs::File::create_new(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages_keep_their_english_wording() {
        assert_eq!(
            OpError::TargetExists(PathBuf::from("/x/a")).to_string(),
            "target exists: /x/a"
        );
        assert_eq!(
            OpError::MissingName(PathBuf::from("/")).to_string(),
            "missing file name: /"
        );
        assert_eq!(
            OpError::NotArchive("a.txt".into()).to_string(),
            "not an archive: a.txt"
        );
        assert_eq!(
            OpError::CannotCompressAs("a.rar".into()).to_string(),
            "cannot compress as a.rar"
        );
        assert_eq!(
            OpError::NotSingleFileFormat("a.zip".into()).to_string(),
            "not a single-file format: a.zip"
        );
        assert_eq!(
            OpError::ToolFailed {
                program: "tar".into(),
                detail: "exit status: 2".into(),
            }
            .to_string(),
            "tar failed (exit status: 2)"
        );
        assert_eq!(OpError::EmptySources.to_string(), "empty source list");
        assert_eq!(
            OpError::from(std::io::Error::other("boom")).to_string(),
            "io: boom"
        );
        assert_eq!(
            FsError::NotADirectory(PathBuf::from("/x/a")).to_string(),
            "path is not a directory: /x/a"
        );
        assert_eq!(
            FsError::from(std::io::Error::other("boom")).to_string(),
            "cannot read directory: boom"
        );
    }
    use std::fs::{self, File};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("zuki-fs-{label}-{}-{stamp}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sorts_directories_first_and_filters_hidden() {
        let dir = TempDir::new("sort");
        fs::create_dir(dir.0.join("zdir")).unwrap();
        File::create(dir.0.join("afile")).unwrap();
        File::create(dir.0.join(".hidden")).unwrap();

        let names = read_directory(&dir.0, &Default::default())
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["zdir", "afile"]);

        let options = ListingOptions {
            show_hidden: true,
            ..Default::default()
        };
        let names = read_directory(&dir.0, &options)
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["zdir", ".hidden", "afile"]);
    }

    #[test]
    fn links_are_listed_as_their_target_and_dangling_links_as_symlinks() {
        let dir = TempDir::new("links");
        fs::create_dir(dir.0.join("real-dir")).unwrap();
        File::create(dir.0.join("real-file")).unwrap();
        // One absolute and one relative link: the raw target (as stored
        // on disk) is what the listing shows, so both forms are kept.
        std::os::unix::fs::symlink(dir.0.join("real-dir"), dir.0.join("to-dir")).unwrap();
        std::os::unix::fs::symlink("real-file", dir.0.join("to-file")).unwrap();
        std::os::unix::fs::symlink(dir.0.join("missing"), dir.0.join("dangling")).unwrap();
        std::os::unix::fs::symlink(dir.0.join("loop"), dir.0.join("loop")).unwrap();

        let entries = read_directory(&dir.0, &ListingOptions::default()).unwrap();
        let find = |name: &str| -> &FsEntry {
            entries
                .iter()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("{name} not listed"))
        };
        assert_eq!(find("to-dir").kind, EntryKind::Directory);
        assert_eq!(find("to-file").kind, EntryKind::File);
        assert_eq!(find("dangling").kind, EntryKind::Symlink);
        assert_eq!(find("loop").kind, EntryKind::Symlink);
        assert_eq!(find("real-dir").kind, EntryKind::Directory);
        assert_eq!(find("real-file").kind, EntryKind::File);
        // Symlink targets: Some for every symlink (valid or dangling),
        // with the raw stored path; None for regular entries.
        assert_eq!(
            find("to-dir").symlink_target.as_deref(),
            Some(dir.0.join("real-dir").to_str().unwrap())
        );
        assert_eq!(find("to-file").symlink_target.as_deref(), Some("real-file"));
        assert_eq!(
            find("dangling").symlink_target.as_deref(),
            Some(dir.0.join("missing").to_str().unwrap())
        );
        assert_eq!(
            find("loop").symlink_target.as_deref(),
            Some(dir.0.join("loop").to_str().unwrap())
        );
        assert_eq!(find("real-dir").symlink_target, None);
        assert_eq!(find("real-file").symlink_target, None);
    }

    #[test]
    fn reports_non_directory() {
        let dir = TempDir::new("notdir");
        let file = dir.0.join("file");
        File::create(&file).unwrap();
        assert!(matches!(
            read_directory(&file, &Default::default()),
            Err(FsError::NotADirectory(_))
        ));
    }

    #[test]
    fn cmp_ignore_case_matches_lowercase_string_order() {
        // The char walk must agree with comparing the fully lowercased
        // strings (prefix cases, multi-byte, ß is not equal to ss).
        for (a, b) in [
            ("Apple", "apple"),
            ("Apple", "app"),
            ("app", "Apple2"),
            ("Äpfel", "Aepfel"),
            ("straße", "STRASSE"),
            ("x", ""),
            ("", "x"),
        ] {
            assert_eq!(
                cmp_ignore_case(a, b),
                a.to_lowercase().cmp(&b.to_lowercase()),
                "{a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn sorts_alphabetically_case_insensitively() {
        let dir = TempDir::new("case");
        for name in ["b.txt", "A.txt", "c.txt", "a.txt"] {
            File::create(dir.0.join(name)).unwrap();
        }
        let entries = read_directory(&dir.0, &Default::default()).unwrap();
        let names = entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["A.txt", "a.txt", "b.txt", "c.txt"]);
    }

    #[test]
    fn read_directory_capped_stops_at_cap_and_flags_truncation() {
        let dir = TempDir::new("cap");
        for i in 0..12 {
            File::create(dir.0.join(format!("f{i:02}.txt"))).unwrap();
        }
        // Below the cap: everything, not truncated.
        let (entries, truncated) = read_directory_capped(&dir.0, &Default::default(), 20).unwrap();
        assert_eq!(entries.len(), 12);
        assert!(!truncated);
        // Above the cap: exactly the cap, truncated.
        let (entries, truncated) = read_directory_capped(&dir.0, &Default::default(), 5).unwrap();
        assert_eq!(entries.len(), 5);
        assert!(truncated);
        // The capped set is the first `cap` in READDIR order, which is
        // not guaranteed to be creation order — so only invariants can
        // be checked: sorted among themselves, and a subset of the
        // directory.
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        let mut sorted_names = names.clone();
        sorted_names.sort_unstable();
        assert_eq!(names, sorted_names);
        for name in &names {
            assert!(name.starts_with("f") && name.ends_with(".txt"));
        }
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KiB");
        assert_eq!(format_size(1536), "1.5 KiB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MiB");
    }

    #[test]
    fn sorts_by_extension() {
        let dir = TempDir::new("ext");
        File::create(dir.0.join("a.rs")).unwrap();
        File::create(dir.0.join("z.png")).unwrap();
        File::create(dir.0.join("b.rs")).unwrap();

        let options = ListingOptions {
            sort_by: SortBy::Extension,
            ..Default::default()
        };
        let names = read_directory(&dir.0, &options)
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["z.png", "a.rs", "b.rs"]);
    }

    #[test]
    fn sorts_by_modified_time_descending() {
        let dir = TempDir::new("mtime");
        let older = dir.0.join("older");
        let newer = dir.0.join("newer");
        File::create(&older).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        File::create(&newer).unwrap();

        let options = ListingOptions {
            sort_by: SortBy::Modified,
            sort_order: SortOrder::Descending,
            ..Default::default()
        };
        let names = read_directory(&dir.0, &options)
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["newer", "older"]);
    }

    #[test]
    fn incremental_streams_batches() {
        let dir = TempDir::new("incr");
        for index in 0..LISTING_BATCH * 2 + 10 {
            File::create(dir.0.join(format!("{index:04}"))).unwrap();
        }

        let mut sizes = Vec::new();
        read_directory_incremental(&dir.0, &Default::default(), |batch, done| {
            sizes.push(if done {
                batch.len() * 10_000
            } else {
                batch.len()
            });
            true
        })
        .unwrap();
        // Delta batches: each intermediate carries only the growth
        // (300 + 300 + the 10-entry remainder), then the sorted full
        // result (marked by the 10_000 factor).
        assert_eq!(
            &sizes[..],
            &[
                LISTING_BATCH,
                LISTING_BATCH,
                10,
                (LISTING_BATCH * 2 + 10) * 10_000
            ]
        );
    }

    #[test]
    fn incremental_stops_when_send_refuses() {
        let dir = TempDir::new("incr-stop");
        for index in 0..LISTING_BATCH * 3 {
            File::create(dir.0.join(format!("{index:04}"))).unwrap();
        }
        let mut batches = 0usize;
        let mut sent_total = 0usize;
        read_directory_incremental(&dir.0, &Default::default(), |batch, done| {
            assert!(!done, "a refused run must not send a final batch");
            batches += 1;
            sent_total += batch.len();
            batches < 2
        })
        .unwrap();
        assert_eq!(batches, 2);
        assert_eq!(sent_total, LISTING_BATCH * 2);
    }

    #[test]
    fn copy_tree_copies_file_and_directory_recursively() {
        let source_root = TempDir::new("copy-src");
        let target_root = TempDir::new("copy-dst");
        let sub = source_root.0.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.txt"), "hello").unwrap();
        fs::write(source_root.0.join("top.txt"), "world").unwrap();

        let file_target = copy_tree(&source_root.0.join("top.txt"), &target_root.0, false).unwrap();
        assert_eq!(fs::read_to_string(file_target).unwrap(), "world");

        let dir_target = copy_tree(&sub, &target_root.0, false).unwrap();
        assert_eq!(
            fs::read_to_string(dir_target.join("a.txt")).unwrap(),
            "hello"
        );

        // Without force, a conflict is renamed via a "_N" suffix.
        let renamed = copy_tree(&sub, &target_root.0, false).unwrap();
        assert_eq!(renamed, target_root.0.join("sub_1"));
        assert_eq!(fs::read_to_string(renamed.join("a.txt")).unwrap(), "hello");
    }

    #[test]
    fn copy_tree_renames_on_conflict() {
        let src_root = TempDir::new("copy-conflict-src");
        let dst_root = TempDir::new("copy-conflict-dst");
        let src_file = src_root.0.join("file.txt");
        std::fs::write(&src_file, "data").unwrap();
        let dst_file = dst_root.0.join("file.txt");
        std::fs::write(&dst_file, "old").unwrap();

        // Conflict without force: new name file_1.txt.
        let new_path = copy_tree(&src_file, &dst_root.0, false).unwrap();
        assert_eq!(
            new_path.file_name().unwrap().to_string_lossy(),
            "file_1.txt"
        );
        assert_eq!(std::fs::read_to_string(&new_path).unwrap(), "data");
        // The original target is left untouched.
        assert_eq!(std::fs::read_to_string(&dst_file).unwrap(), "old");

        // Inserting again counts up: file_2.txt.
        let again = copy_tree(&src_file, &dst_root.0, false).unwrap();
        assert_eq!(again.file_name().unwrap().to_string_lossy(), "file_2.txt");
    }

    #[test]
    fn move_entry_renames_within_same_filesystem() {
        let root = TempDir::new("move");
        let dest_root = root.0.join("dest");
        fs::create_dir_all(&dest_root).unwrap();
        let src = root.0.join("a.txt");
        fs::write(&src, "x").unwrap();

        let moved = move_entry(&src, &dest_root, false).unwrap();
        assert_eq!(moved, dest_root.join("a.txt"));
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(moved).unwrap(), "x");
    }

    #[test]
    fn rename_entry_overwrites_with_force() {
        let root = TempDir::new("rename");
        let src = root.0.join("old.txt");
        let dst = root.0.join("new.txt");
        fs::write(&src, "old").unwrap();
        fs::write(&dst, "new").unwrap();

        // Without force: error, no loss of the target.
        let result = rename_entry(&src, &dst, false).unwrap_err();
        assert!(matches!(result, OpError::TargetExists(_)));
        assert_eq!(fs::read_to_string(&dst).unwrap(), "new");

        // With force it is replaced.
        rename_entry(&src, &dst, true).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "old");
    }

    #[test]
    fn create_entry_creates_file_and_directory() {
        let root = TempDir::new("create");
        let file = root.0.join("sub").join("doc.txt");
        create_entry(&file, false).unwrap();
        assert!(file.exists());
        assert!(file.is_file());

        // Creating twice without force fails.
        assert!(create_entry(&file, false).is_err());

        let dir = root.0.join("sub").join("nested");
        create_entry(&dir, true).unwrap();
        assert!(dir.is_dir());
    }

    #[test]
    fn remove_entry_deletes_recursive() {
        let root = TempDir::new("remove");
        let sub = root.0.join("tree");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.txt"), "x").unwrap();

        remove_entry(&sub).unwrap();
        assert!(!sub.exists());
    }
}
