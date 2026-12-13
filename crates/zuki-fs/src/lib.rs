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
    ToolFailed {
        program: String,
        detail: String,
    },
    EmptySources,
    ArchiveIsSource(String),
    SourceNameStartsWithDash(String),
    UnsafeArchiveEntry(String),
    /// A directory copied/moved into itself or one of its subfolders.
    IntoItself(PathBuf),
    /// FIFO, socket or device: not copied.
    SpecialFile(PathBuf),
    /// The trash refused the entry (it is left untouched).
    TrashFailed(String),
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
            OpError::IntoItself(path) => t(
                "y-err-into-itself",
                &[("path", Value::str(path.display().to_string()))],
            ),
            OpError::SpecialFile(path) => t(
                "y-err-special-file",
                &[("path", Value::str(path.display().to_string()))],
            ),
            OpError::TrashFailed(error) => t(
                "y-err-trash-failed",
                &[("error", Value::str(error.clone()))],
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

// ---------------------------------------------------------------------
// Copy / move / rename
//
// Safety rules shared by all three (each was a real data-loss bug, see
// the code review of 2026-12-13):
// - **Target = source** (`P` in the item's own folder): copying makes
//   a numbered copy, moving is a no-op. Before, the "old target" (=
//   the source) was deleted first and the copy then failed.
// - **A folder into itself / its own subfolder** is refused
//   (`IntoItself`) — the copy used to re-read the growing source and
//   nest until ENAMETOOLONG.
// - **Overwriting is atomic** (`replace_atomically`): the old target
//   is renamed aside, the new one written, and only then the old one
//   removed; on failure the old target is put back. Before, the target
//   was deleted first and lost when the copy/rename failed.
// - **Collision checks never follow symlinks** (`exists_nofollow`): a
//   dangling symlink at the target counted as "free" and `fs::copy`
//   wrote through it, outside the destination folder.
// - **Special files** (FIFO, socket, device) are refused
//   (`SpecialFile`): opening a FIFO for copying blocks forever.
// ---------------------------------------------------------------------

/// Whether anything (also a dangling symlink) exists at `path`.
fn exists_nofollow(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Whether `a` and `b` name the same existing file system object.
fn same_object(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Whether directory `dir` is `ancestor` itself or lies below it.
fn is_inside(dir: &Path, ancestor: &Path) -> bool {
    match (fs::canonicalize(dir), fs::canonicalize(ancestor)) {
        (Ok(dir), Ok(ancestor)) => dir.starts_with(ancestor),
        _ => false,
    }
}

/// First free `stem_N.ext` name in `dst_dir` (N = 1, 2, …).
fn numbered_target(dst_dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let stem = Path::new(name)
        .file_stem()
        .unwrap_or(name)
        .to_string_lossy()
        .into_owned();
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().into_owned());
    (1usize..)
        .map(|count| match &ext {
            Some(ext) => dst_dir.join(format!("{stem}_{count}.{ext}")),
            None => dst_dir.join(format!("{stem}_{count}")),
        })
        .find(|candidate| !exists_nofollow(candidate))
        .expect("an unbounded counter always finds a free name")
}

/// Refuses FIFOs, sockets and devices (copying them blocks or makes no
/// sense).
fn ensure_not_special(path: &Path, file_type: fs::FileType) -> Result<(), OpError> {
    use std::os::unix::fs::FileTypeExt;
    if file_type.is_fifo()
        || file_type.is_socket()
        || file_type.is_block_device()
        || file_type.is_char_device()
    {
        return Err(OpError::SpecialFile(path.to_path_buf()));
    }
    Ok(())
}

/// Writes `target` via `write` while an existing `target` is kept safe:
/// it is renamed aside first and removed only after `write` succeeded;
/// on failure the partial result is removed and the old target restored.
fn replace_atomically<F>(target: &Path, write: F) -> Result<(), OpError>
where
    F: FnOnce(&Path) -> Result<(), OpError>,
{
    if !exists_nofollow(target) {
        return write(target);
    }
    let name = target
        .file_name()
        .ok_or_else(|| OpError::MissingName(target.to_path_buf()))?
        .to_string_lossy()
        .into_owned();
    let parent = target.parent().unwrap_or(Path::new("."));
    let aside = (0u32..)
        .map(|n| parent.join(format!(".{name}.zuki-replaced-{}-{n}", std::process::id())))
        .find(|candidate| !exists_nofollow(candidate))
        .expect("an unbounded counter always finds a free name");
    fs::rename(target, &aside)?;
    match write(target) {
        Ok(()) => {
            let _ = remove_entry(&aside);
            Ok(())
        }
        Err(error) => {
            if exists_nofollow(target) {
                let _ = remove_entry(target);
            }
            let _ = fs::rename(&aside, target);
            Err(error)
        }
    }
}

/// Copies `src` to exactly `target` (no renaming). With `force` an
/// existing target is replaced (directories are merged).
fn copy_entry(src: &Path, target: &Path, force: bool) -> Result<(), OpError> {
    let metadata = fs::symlink_metadata(src)?;
    let file_type = metadata.file_type();
    ensure_not_special(src, file_type)?;
    let occupied = exists_nofollow(target);
    if occupied && !force {
        return Err(OpError::TargetExists(target.to_path_buf()));
    }
    if file_type.is_dir() {
        let target_is_dir = fs::symlink_metadata(target).is_ok_and(|m| m.is_dir());
        if occupied && target_is_dir {
            // Overwrite a directory = merge: files only in the target
            // survive.
            copy_dir_contents(src, target, force)
        } else {
            replace_atomically(target, |t| {
                fs::create_dir(t)?;
                copy_dir_contents(src, t, force)
            })
        }
    } else if file_type.is_symlink() {
        let destination = fs::read_link(src)?;
        replace_atomically(target, |t| Ok(std::os::unix::fs::symlink(&destination, t)?))
    } else {
        replace_atomically(target, |t| {
            fs::copy(src, t)?;
            Ok(())
        })
    }
}

/// Copies the children of `src` into the existing directory `target`.
/// The source listing is taken BEFORE the first write.
fn copy_dir_contents(src: &Path, target: &Path, force: bool) -> Result<(), OpError> {
    let names = fs::read_dir(src)?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<Result<Vec<_>, _>>()?;
    for name in names {
        copy_entry(&src.join(&name), &target.join(&name), force)?;
    }
    Ok(())
}

/// Copies a file or a directory recursively into `dst_dir`.
///
/// The target name is derived from the source. A free name is used as
/// is; an occupied one gets a numbered name (`stem_1.ext`) unless
/// `force`, which overwrites (atomically; directories are merged).
/// Copying an entry onto itself always makes a numbered copy; copying a
/// directory into itself or a subfolder fails with
/// [`OpError::IntoItself`]. Returns the actual target path.
pub fn copy_tree(src: &Path, dst_dir: &Path, force: bool) -> Result<PathBuf, OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?;
    let metadata = fs::symlink_metadata(src)?;
    if metadata.is_dir() && is_inside(dst_dir, src) {
        return Err(OpError::IntoItself(src.to_path_buf()));
    }
    let mut target = dst_dir.join(name);
    if exists_nofollow(&target) && (!force || same_object(src, &target)) {
        target = numbered_target(dst_dir, name);
    }
    copy_entry(src, &target, force)?;
    Ok(target)
}

/// Moves `src` to exactly `target` (which must be free): `rename(2)`,
/// across file systems copy + delete (a failed copy leaves no partial
/// target behind; the source is only deleted after a full copy).
fn move_to(src: &Path, target: &Path) -> Result<(), OpError> {
    match fs::rename(src, target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            if let Err(error) = copy_entry(src, target, false) {
                if exists_nofollow(target) {
                    let _ = remove_entry(target);
                }
                return Err(error);
            }
            remove_entry(src)
        }
        Err(error) => Err(error.into()),
    }
}

/// Moves (renames) a file/a directory into `dst_dir`; falls back to
/// copy+delete at file system boundaries. An occupied target fails with
/// [`OpError::TargetExists`] unless `force`, which replaces it
/// atomically. Moving an entry onto itself is a no-op; moving a
/// directory into itself or a subfolder fails with
/// [`OpError::IntoItself`].
pub fn move_entry(src: &Path, dst_dir: &Path, force: bool) -> Result<PathBuf, OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?;
    let target = dst_dir.join(name);
    if same_object(src, &target) {
        return Ok(target);
    }
    let metadata = fs::symlink_metadata(src)?;
    if metadata.is_dir() && is_inside(dst_dir, src) {
        return Err(OpError::IntoItself(src.to_path_buf()));
    }
    if exists_nofollow(&target) {
        if !force {
            return Err(OpError::TargetExists(target));
        }
        replace_atomically(&target, |t| move_to(src, t))?;
    } else {
        move_to(src, &target)?;
    }
    Ok(target)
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

/// Renames `from` to the absolute path `to`. An occupied `to` fails
/// with [`OpError::TargetExists`] unless `force`, which replaces it
/// atomically. Renaming to itself is a no-op.
pub fn rename_entry(from: &Path, to: &Path, force: bool) -> Result<(), OpError> {
    if from == to {
        return Ok(());
    }
    if exists_nofollow(to) && !same_object(from, to) {
        if !force {
            return Err(OpError::TargetExists(to.to_path_buf()));
        }
        return replace_atomically(to, |t| Ok(fs::rename(from, t)?));
    }
    fs::rename(from, to)?;
    Ok(())
}

/// Moves `path` to the freedesktop trash (GIO). Never falls back to a
/// permanent delete: when the trash is unavailable (no trash on that
/// file system, missing permissions) the entry stays where it is and
/// the error says so — permanent deletion is the user's explicit `D`.
pub fn move_to_trash(path: &Path) -> Result<(), OpError> {
    use gio::prelude::FileExt;
    gio::File::for_path(path)
        .trash(None::<&gio::Cancellable>)
        .map_err(|error| OpError::TrashFailed(error.message().to_string()))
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

    // --- Data-safety regressions (code review 2026-12-13) -------------

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn force_copy_onto_itself_keeps_the_source() {
        // `P` in the file's own folder: the source used to be deleted
        // as "old target" before the copy (which then failed).
        let dir = TempDir::new("self-copy");
        let src = dir.0.join("a.txt");
        fs::write(&src, "data").unwrap();
        let made = copy_tree(&src, &dir.0, true).unwrap();
        assert_eq!(read(&src), "data");
        assert_eq!(made, dir.0.join("a_1.txt"));
        assert_eq!(read(&made), "data");
    }

    #[test]
    fn force_copy_of_a_directory_onto_itself_keeps_its_content() {
        let dir = TempDir::new("self-copy-dir");
        let src = dir.0.join("d");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("f"), "x").unwrap();
        let made = copy_tree(&src, &dir.0, true).unwrap();
        assert_eq!(read(&src.join("f")), "x");
        assert_eq!(read(&made.join("f")), "x");
    }

    #[test]
    fn force_move_onto_itself_is_a_no_op() {
        let dir = TempDir::new("self-move");
        let src = dir.0.join("a.txt");
        fs::write(&src, "data").unwrap();
        assert_eq!(move_entry(&src, &dir.0, true).unwrap(), src);
        assert_eq!(read(&src), "data");
    }

    #[test]
    fn copying_or_moving_a_folder_into_itself_is_refused() {
        // Used to nest until ENAMETOOLONG (678 levels in the review).
        let dir = TempDir::new("into-itself");
        let src = dir.0.join("d");
        let sub = src.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(src.join("f"), "x").unwrap();
        for force in [false, true] {
            assert!(matches!(
                copy_tree(&src, &sub, force),
                Err(OpError::IntoItself(_))
            ));
            assert!(matches!(
                copy_tree(&src, &src, force),
                Err(OpError::IntoItself(_))
            ));
            assert!(matches!(
                move_entry(&src, &sub, force),
                Err(OpError::IntoItself(_))
            ));
        }
        // Nothing was created inside.
        assert_eq!(fs::read_dir(&sub).unwrap().count(), 0);
        assert_eq!(read(&src.join("f")), "x");
    }

    #[test]
    fn special_files_are_refused_instead_of_blocking() {
        // Opening a FIFO for copying blocked the FileOps worker forever.
        let dir = TempDir::new("fifo");
        let src = dir.0.join("d");
        fs::create_dir(&src).unwrap();
        let fifo = src.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("mkfifo missing — skipping FIFO test");
            return;
        }
        let dst = dir.0.join("out");
        fs::create_dir(&dst).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (s, d) = (src.clone(), dst.clone());
        std::thread::spawn(move || {
            let _ = tx.send(copy_tree(&s, &d, false));
        });
        let result = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("copy must not block on a FIFO");
        assert!(matches!(result, Err(OpError::SpecialFile(_))));
    }

    #[test]
    fn a_dangling_symlink_at_the_target_is_not_written_through() {
        let dir = TempDir::new("dangling");
        let outside = dir.0.join("outside");
        fs::create_dir(&outside).unwrap();
        let dst = dir.0.join("dst");
        fs::create_dir(&dst).unwrap();
        std::os::unix::fs::symlink(outside.join("victim"), dst.join("a.txt")).unwrap();
        let src = dir.0.join("a.txt");
        fs::write(&src, "data").unwrap();
        let made = copy_tree(&src, &dst, false).unwrap();
        assert_eq!(made, dst.join("a_1.txt"));
        assert!(!outside.join("victim").exists(), "wrote through the link");
        // With force the link itself is replaced, still nothing outside.
        let made = copy_tree(&src, &dst, true).unwrap();
        assert_eq!(made, dst.join("a.txt"));
        assert!(
            !fs::symlink_metadata(&made)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(!outside.join("victim").exists());
    }

    #[test]
    fn force_overwrite_replaces_files_and_folders() {
        let dir = TempDir::new("overwrite");
        let src = dir.0.join("src");
        let dst = dir.0.join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(dst.join("x")).unwrap();
        fs::write(dst.join("x/keep"), "old").unwrap();
        fs::write(src.join("a.txt"), "new").unwrap();
        fs::write(dst.join("a.txt"), "old").unwrap();
        copy_tree(&src.join("a.txt"), &dst, true).unwrap();
        assert_eq!(read(&dst.join("a.txt")), "new");
        // A file over a folder replaces it.
        fs::write(src.join("x"), "file now").unwrap();
        move_entry(&src.join("x"), &dst, true).unwrap();
        assert_eq!(read(&dst.join("x")), "file now");
        // No aside leftovers.
        let names: Vec<_> = fs::read_dir(&dst)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.contains("zuki-replaced")),
            "{names:?}"
        );
    }

    #[test]
    fn a_failed_overwrite_restores_the_old_target() {
        // Before, the target was deleted first and lost when the
        // write failed.
        let dir = TempDir::new("restore");
        let target = dir.0.join("t.txt");
        fs::write(&target, "old").unwrap();
        let result = replace_atomically(&target, |t| {
            fs::write(t, "partial")?;
            Err(OpError::EmptySources)
        });
        assert!(result.is_err());
        assert_eq!(read(&target), "old");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn rename_onto_itself_is_a_no_op() {
        let dir = TempDir::new("rename-self");
        let file = dir.0.join("a.txt");
        fs::write(&file, "data").unwrap();
        rename_entry(&file, &file, true).unwrap();
        assert_eq!(read(&file), "data");
    }

    #[test]
    fn a_refused_trash_never_deletes() {
        // `d` used to fall back to a permanent delete whenever the
        // trash failed — silently, with a success toast.
        let dir = TempDir::new("trash");
        assert!(matches!(
            move_to_trash(&dir.0.join("missing")),
            Err(OpError::TrashFailed(_))
        ));
        // A read-only parent: the entry cannot be moved anywhere.
        let ro = dir.0.join("ro");
        fs::create_dir(&ro).unwrap();
        let file = ro.join("keep.txt");
        fs::write(&file, "data").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        if fs::write(ro.join("probe"), "").is_ok() {
            // root ignores the mode bits — nothing to prove here.
            fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
            eprintln!("running as root — skipping read-only trash check");
            return;
        }
        let result = move_to_trash(&file);
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(result, Err(OpError::TrashFailed(_))));
        assert_eq!(read(&file), "data");
    }
}
