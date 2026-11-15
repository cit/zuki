//! Dateisystem-Zugriffe für das Listing und File-Ops.
//!
//! Dieser Layer macht synchrones I/O und läuft ausschließlich in der
//! Listing-/FileOps-Lane des Schedulers, nie auf dem GTK-Hauptthread.

pub mod archive;
pub mod fileinfo;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use yzg_core::{SortBy, SortOrder};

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
}

impl FsEntry {
    pub fn is_dir(&self) -> bool {
        self.kind.is_dir()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FsError {
    #[error("cannot read directory: {0}")]
    ReadDirectory(#[from] std::io::Error),
    #[error("path is not a directory: {0}")]
    NotADirectory(PathBuf),
}

/// Fehler bei Copy/Move/Rename/Create; gibt Quelle/Ziel als Kontext an.
#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("target exists: {0}")]
    TargetExists(PathBuf),
    #[error("missing file name: {0}")]
    MissingName(PathBuf),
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

/// Letztes Zwischenergebnis vor dem vollständigen Ende. Wird gesendet,
/// sobald mindestens ein Batch von `LISTING_BATCH` Einträgen aufgehäuft ist.
pub const LISTING_BATCH: usize = 300;

/// Liest ein Verzeichnis und sendet Sortierfertige Batches an `send`.
///
/// Erste Einträge landen sofort in der UI, der Rest folgt inkrementell.
/// Die Anwendung der Sortierung passiert nach dem letzten Batch, sofern
/// sortiert werden muss. Aufrufe erhalten `done=true` erst beim letzten
/// (sortierten) Gesamtergebnis.
pub fn read_directory_incremental(
    path: &Path,
    options: &ListingOptions,
    mut send: impl FnMut(Vec<FsEntry>, bool),
) -> Result<(), FsError> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(FsError::NotADirectory(path.to_path_buf()));
    }

    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if let Some(entry) = build_entry(&entry, options.show_hidden) {
            entries.push(entry);
            if entries.len() % LISTING_BATCH == 0 {
                send(entries.clone(), false);
            }
        }
    }

    // Restbatch oder Gesamtinhalt unterhalb der Batch-Schwelle zuerst
    // unsortiert senden, damit das UI nicht auf die Sortierung warten muss.
    if !entries.is_empty() {
        send(entries.clone(), false);
    }

    sort_entries(&mut entries, options);
    send(entries, true);
    Ok(())
}

fn build_entry(entry: &fs::DirEntry, show_hidden: bool) -> Option<FsEntry> {
    let name = entry.file_name().to_string_lossy().into_owned();
    if !show_hidden && name.starts_with('.') {
        return None;
    }

    let entry_path = entry.path();
    let symlink = entry.file_type().ok().is_some_and(|kind| kind.is_symlink());
    let metadata = fs::metadata(&entry_path)
        .ok()
        .or_else(|| entry.metadata().ok());
    let kind = match (&metadata, symlink) {
        (Some(metadata), _) if metadata.is_dir() => EntryKind::Directory,
        (Some(metadata), _) if metadata.is_file() => EntryKind::File,
        (Some(_), _) => EntryKind::Other,
        (None, true) => EntryKind::Symlink,
        (None, false) => EntryKind::Other,
    };

    Some(FsEntry {
        name,
        path: entry_path,
        kind,
        size: metadata
            .as_ref()
            .map(|metadata| metadata.len())
            .unwrap_or(0),
        modified: metadata.and_then(|metadata| metadata.modified().ok()),
    })
}

/// Sortiert den Rest: Verzeichnisse immer vor Dateien, danach richtet sich
/// alles nach `SortBy` und `SortOrder`.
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
    let lower = a.name.to_lowercase().cmp(&b.name.to_lowercase());
    if lower != std::cmp::Ordering::Equal {
        lower
    } else {
        a.name.cmp(&b.name)
    }
}

fn ext_cmp(a: &FsEntry, b: &FsEntry) -> std::cmp::Ordering {
    let a_ext = Path::new(&a.name)
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let b_ext = Path::new(&b.name)
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    a_ext.cmp(&b_ext).then_with(|| name_cmp(a, b))
}

fn mtime_cmp(a: &FsEntry, b: &FsEntry) -> std::cmp::Ordering {
    match (a.modified, b.modified) {
        (Some(left), Some(right)) => left.cmp(&right),
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, None) => name_cmp(a, b),
    }
}

/// Synchrone Variante: Ergebnis ist sofort sortiert (alles auf einmal).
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

/// Formatiert eine Byte-Größe kompakt (z. B. `1.4 MiB`).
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

/// Kopiert eine Datei oder rekursiv ein Verzeichnis.
///
/// Der Zielname wird aus der Quelle abgeleitet; `dst` ist das Zielverzeichnis.
/// `force = true` überschreibt bestehende Ziele, `false` bricht mit
/// [`OpError::TargetExists`] ab.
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
            // Überschreiben: wir verschmelzen statt zu löschen, damit
            // nicht-betroffene Dateien im Ziel erhalten bleiben.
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

/// Verschiebt (renamed) eine Datei/ein Verzeichnis; fällt bei
/// Dateisystemgrenzen auf Copy+Delete zurück (EXDEV).
pub fn move_entry(src: &Path, dst_dir: &Path, force: bool) -> Result<PathBuf, OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?;
    let target = dst_dir.join(name);
    if target.exists() && !force {
        return Err(OpError::TargetExists(target));
    }
    if target.exists() {
        // Hartes Überschreiben: altes Ziel zuerst entfernen, sonst schlägt
        // rename(2) bei nicht-leeren Verzeichnissen fehl.
        remove_entry(&target)?;
    }
    match fs::rename(src, &target) {
        Ok(()) => Ok(target),
        Err(error) if error.raw_os_error() == Some(18) => {
            // EXDEV: Gerät überschritten — Copy + Delete.
            let made = copy_tree(src, dst_dir, force)?;
            remove_entry(src)?;
            Ok(made)
        }
        Err(error) => Err(error.into()),
    }
}

/// Entfernt eine Datei oder rekursiv ein Verzeichnis (permanent).
pub fn remove_entry(path: &Path) -> Result<(), OpError> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Benennt `from` in den absoluten Pfad `to` um.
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

/// Legt eine Datei (mit Elternverzeichnissen) oder ein Verzeichnis an.
/// `is_dir` unterscheidet beide Fälle; bei vorhandener Datei no-op.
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
        // Touch-artig: neue leere Datei, nicht-truncierend.
        fs::File::create_new(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("yzg-fs-{label}-{}-{stamp}", std::process::id()));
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
        })
        .unwrap();
        // Mindestens ein Zwischenbatch plus sortiertes Finale.
        assert!(sizes.len() >= 2);
        assert_eq!(*sizes.last().unwrap(), (LISTING_BATCH * 2 + 10) * 10_000);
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

        // Ohne force wird ein Konflikt per "_N"-Suffix umbenannt.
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

        // Konflikt ohne force: neuer Name file_1.txt.
        let new_path = copy_tree(&src_file, &dst_root.0, false).unwrap();
        assert_eq!(
            new_path.file_name().unwrap().to_string_lossy(),
            "file_1.txt"
        );
        assert_eq!(std::fs::read_to_string(&new_path).unwrap(), "data");
        // Das ursprüngliche Ziel bleibt unberührt.
        assert_eq!(std::fs::read_to_string(&dst_file).unwrap(), "old");

        // Nochmaliges Einfügen zählt hoch: file_2.txt.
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

        // Ohne force: Fehler, kein Verlust des Ziels.
        let result = rename_entry(&src, &dst, false).unwrap_err();
        assert!(matches!(result, OpError::TargetExists(_)));
        assert_eq!(fs::read_to_string(&dst).unwrap(), "new");

        // Mit force wird ersetzt.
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

        // Doppelt anlegen ohne force schlägt fehl.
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
