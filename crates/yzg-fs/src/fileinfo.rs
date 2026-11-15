//! Datei-Infos sammeln (reines I/O, läuft in der FileOps-Lane).
//!
//! [`query`] liefert die gezeigten Zeilen des Datei-Infos-Dialogs für
//! einen einzelnen Pfad: Metadaten (Permissions, Owner/Gruppe,
//! Zeitstempel, Inode, Hardlinks), Symlink-Ziel, Eintragsanzahl bei
//! Verzeichnissen. Owner/Gruppen-Namen kommen aus `/etc/passwd` bzw.
//! `/etc/group` (fehlende Einträge → numerische ID). Die Formatierung
//! (Rechte-String, Zeitstempel) liegt in `yzg_core::fileinfo`.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use yzg_core::fileinfo::{format_mode, format_unix_time};
use yzg_core::EntryKind;

use crate::{OpError, format_size};

/// Ergebnis von [`query`]: die Zeilen des Datei-Infos-Dialogs.
///
/// Jeder Eintrag ist `(Feldname, Wert)` in Anzeigereihenfolge; Felder,
/// die für den Eintragstyp nicht zutreffen, fehlen (z. B. `Link target`
/// nur bei Symlinks, `Entries` nur bei Verzeichnissen).
#[derive(Debug)]
pub struct FileInfoRows {
    pub rows: Vec<(String, String)>,
}

/// Sammele die Metadaten für `path` (Symlinks werden NICHT gefolgt —
/// `symlink_metadata`). `display_name` ist der Name wie in der UI.
pub fn query(path: &Path, display_name: &str) -> Result<FileInfoRows, OpError> {
    let meta = fs::symlink_metadata(path)?;
    let kind = classify(&meta);
    let mode = meta.mode();
    let size = meta.size();
    let modified = system_time_secs(meta.modified());
    let created = system_time_secs(meta.created());
    let uid = meta.uid();
    let gid = meta.gid();
    let inode = meta.ino();
    let nlink = meta.nlink();

    let owner = name_or_id(&passwd_table(), uid);
    let group = name_or_id(&group_table(), gid);

    let mut rows: Vec<(String, String)> = Vec::new();

    let kind_label = match kind {
        EntryKind::Directory => "directory",
        EntryKind::File => "file",
        EntryKind::Symlink => "symlink",
        EntryKind::Other => "other",
    };
    rows.push(("Type".into(), format!("{display_name} — {kind_label}")));

    if kind == EntryKind::Symlink && let Ok(target) = fs::read_link(path) {
        rows.push(("Link target".into(), target.display().to_string()));
        // Existiert das Ziel? (dangling → Hinweis). Relative Ziele
        // auflösen relativ zum Verzeichnis des Links.
        let resolved = if target.is_absolute() {
            target.clone()
        } else {
            path.parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join(&target)
        };
        match fs::symlink_metadata(&resolved) {
            Ok(zmeta) => rows.push((
                "Target type".into(),
                kind_label_of(zmeta.file_type().is_symlink(), zmeta.is_dir(), zmeta.is_file())
                    .to_string(),
            )),
            Err(_) => rows.push(("Target".into(), "dangling (target missing)".into())),
        }
    }

    rows.push((
        "Mode".into(),
        format!("{} ({:#o})", format_mode(mode, kind), mode),
    ));
    rows.push(("Owner".into(), owner.to_string()));
    rows.push(("Group".into(), group.to_string()));

    match kind {
        EntryKind::Directory => {
            // Kein „Size" für Verzeichnisse — metadaten-Size ist
            // Dateisystem-abhängig und nichtssagend.
            let count = fs::read_dir(path).map(|rd| rd.count()).unwrap_or(usize::MAX);
            rows.push((
                "Entries".into(),
                if count == usize::MAX {
                    "unreadable".into()
                } else {
                    count.to_string()
                },
            ));
        }
        _ => {
            rows.push(("Size".into(), format_size(size).to_string()));
        }
    }

    if modified >= 0 {
        rows.push(("Modified".into(), format_unix_time(modified)));
    }
    if created >= 0 {
        rows.push(("Created".into(), format_unix_time(created)));
    }
    if nlink > 1 || kind == EntryKind::Other {
        rows.push(("Hard links".into(), nlink.to_string()));
    }
    rows.push(("Inode".into(), inode.to_string()));
    rows.push(("Path".into(), path.display().to_string()));

    Ok(FileInfoRows { rows })
}

/// Gemeinsame Infos für mehrere markierte Einträge (yazi-Parität:
/// Anzahl + Gesamtgröße). Je Pfad nur `symlink_metadata` (kein
/// Owner-Parse, keine Eintragszählung — bei 500 Markierungen zu
/// teuer). Gesamtgröße zählt nur reguläre Dateien.
pub fn common_rows(paths: &[PathBuf]) -> Vec<(String, String)> {
    let mut files = 0usize;
    let mut dirs = 0usize;
    let mut symlinks = 0usize;
    let mut others = 0usize;
    let mut missing = 0usize;
    let mut total_size: u64 = 0;

    for path in paths {
        match fs::symlink_metadata(path) {
            Ok(meta) => match classify(&meta) {
                EntryKind::File => {
                    files += 1;
                    total_size = total_size.saturating_add(meta.size());
                }
                EntryKind::Directory => dirs += 1,
                EntryKind::Symlink => symlinks += 1,
                EntryKind::Other => others += 1,
            },
            Err(_) => missing += 1,
        }
    }

    let mut parts: Vec<String> = Vec::new();
    if files > 0 {
        parts.push(if files == 1 { "1 file".into() } else { format!("{files} files") });
    }
    if dirs > 0 {
        parts.push(if dirs == 1 { "1 directory".into() } else { format!("{dirs} directories") });
    }
    if symlinks > 0 {
        parts.push(if symlinks == 1 { "1 symlink".into() } else { format!("{symlinks} symlinks") });
    }
    if others > 0 {
        parts.push(if others == 1 { "1 other".into() } else { format!("{others} others") });
    }

    let mut rows: Vec<(String, String)> = Vec::new();
    rows.push((
        "Entries".into(),
        if paths.len() == 1 { "1 entry".into() } else { format!("{} entries", paths.len()) },
    ));
    rows.push(("Of which".into(), parts.join(", ")));
    if files > 0 {
        rows.push(("Total size".into(), format_size(total_size).to_string()));
    }
    if missing > 0 {
        rows.push(("Unreadable".into(), format!("{missing} missing")));
    }
    rows
}

fn kind_label_of(is_symlink: bool, is_dir: bool, is_file: bool) -> &'static str {
    if is_symlink {
        "symlink"
    } else if is_dir {
        "directory"
    } else if is_file {
        "file"
    } else {
        "other"
    }
}

/// `std::fs::Metadata` → [`EntryKind`] (wie in `read_directory`).
/// Symlink wird vor is_dir geprüft, weil `symlink_metadata` auf Links
/// nicht auflöst.
fn classify(meta: &std::fs::Metadata) -> EntryKind {
    if meta.file_type().is_symlink() {
        EntryKind::Symlink
    } else if meta.is_dir() {
        EntryKind::Directory
    } else if meta.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

fn system_time_secs(st: Result<SystemTime, std::io::Error>) -> i64 {
    st.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(-1)
}

/// `/etc/passwd` → `[(uid, name)]`. Fehlt die Datei oder ist eine
/// Zeile kaputt, liefern wir, was parsebar ist.
pub(crate) fn passwd_table() -> Vec<(u32, String)> {
    read_file_lines("/etc/passwd")
        .map(|contents| parse_passwd(&contents))
        .unwrap_or_default()
}

/// `/etc/group` → `[(gid, name)]`.
pub(crate) fn group_table() -> Vec<(u32, String)> {
    read_file_lines("/etc/group")
        .map(|contents| parse_group(&contents))
        .unwrap_or_default()
}

pub(crate) fn parse_passwd(contents: &str) -> Vec<(u32, String)> {
    // /etc/passwd: name:passwd:uid:gid:gecos:home:shell
    contents
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?.to_string();
            let _ = fields.next(); // passwd
            let uid = fields.next()?.parse::<u32>().ok()?;
            Some((uid, name))
        })
        .collect()
}

pub(crate) fn parse_group(contents: &str) -> Vec<(u32, String)> {
    // /etc/group: name:passwd:gid:member
    contents
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?.to_string();
            let _ = fields.next(); // passwd
            let gid = fields.next()?.parse::<u32>().ok()?;
            Some((gid, name))
        })
        .collect()
}

fn read_file_lines(path: &str) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn name_or_id(table: &[(u32, String)], id: u32) -> String {
    table
        .iter()
        .find(|(uid, _)| *uid == id)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_regular_file_fields() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-fi-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("hello.txt");
        fs::write(&f, "hallo").unwrap();

        let info = query(&f, "hello.txt").unwrap();
        let keys: Vec<&str> = info.rows.iter().map(|(k, _)| k.as_str()).collect();
        assert!(keys.contains(&"Type"));
        assert!(keys.contains(&"Mode"));
        assert!(keys.contains(&"Owner"));
        assert!(keys.contains(&"Group"));
        assert!(keys.contains(&"Size"));
        assert!(keys.contains(&"Modified"));
        assert!(keys.contains(&"Inode"));
        assert!(keys.contains(&"Path"));
        assert!(!keys.contains(&"Entries"));
        assert!(!keys.contains(&"Link target"));

        let size = info.rows.iter().find(|(k, _)| k == "Size").unwrap();
        assert_eq!(size.1, format_size(5));
        let mode = info.rows.iter().find(|(k, _)| k == "Mode").unwrap();
        assert!(mode.1.starts_with('-'), "mode: {}", mode.1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn query_directory_shows_entries_not_size() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-fi-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("x"), "").unwrap();
        fs::write(dir.join("y"), "").unwrap();
        fs::create_dir_all(dir.join("subdir")).unwrap();

        let info = query(&dir, "dir").unwrap();
        let count = info
            .rows
            .iter()
            .find(|(k, _)| k == "Entries")
            .map(|(_, v)| v.as_str())
            .unwrap();
        assert_eq!(count, "3");
        let keys: Vec<&str> = info.rows.iter().map(|(k, _)| k.as_str()).collect();
        assert!(!keys.contains(&"Size"), "dirs must not show size");
        let mode = info.rows.iter().find(|(k, _)| k == "Mode").unwrap();
        assert!(mode.1.starts_with('d'), "mode: {}", mode.1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn query_symlink_shows_target() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-fi-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("real.txt"), "x").unwrap();
        std::os::unix::fs::symlink(dir.join("real.txt"), dir.join("link")).unwrap();

        let info = query(&dir.join("link"), "link").unwrap();
        let target = info.rows.iter().find(|(k, _)| k == "Link target");
        assert!(target.is_some(), "symlink must show target: {:?}", info.rows);
        let mode = info.rows.iter().find(|(k, _)| k == "Mode").unwrap();
        assert!(mode.1.starts_with('l'), "symlink mode: {}", mode.1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dangling_symlink_is_reported() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-fi-dangle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(dir.join("missing"), dir.join("dangle")).unwrap();

        let info = query(&dir.join("dangle"), "dangle").unwrap();
        let dangling = info.rows.iter().any(|(k, v)| k == "Target" && v.contains("dangling"));
        assert!(dangling, "dangling target must be reported: {:?}", info.rows);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_path_is_an_error() {
        let err = query(Path::new("/nonexistent/yzg-fi"), "x").unwrap_err();
        assert!(matches!(err, OpError::Io(_)));
    }

    #[test]
    fn parse_passwd_and_group() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\ncit:x:1000:1000:Cit:/home/cit:/bin/zsh\nbroken:line\n";
        let table = parse_passwd(passwd);
        assert_eq!(table, vec![(0u32, "root".into()), (1000, "cit".into())]);

        let group = "root:x:0:\ncit:x:1000:cit\n";
        let table = parse_group(group);
        assert_eq!(table, vec![(0u32, "root".into()), (1000, "cit".into())]);

        // Fehlende uid → numerisch.
        assert_eq!(name_or_id(&table, 4242), "4242");
        assert_eq!(name_or_id(&table, 0), "root");
    }

    #[test]
    fn common_rows_aggregates_count_and_size() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-fi-common-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f1 = dir.join("a.txt");
        let f2 = dir.join("b.txt");
        fs::write(&f1, "12345").unwrap();
        fs::write(&f2, "12345678").unwrap();
        fs::create_dir_all(dir.join("d")).unwrap();
        std::os::unix::fs::symlink(&f1, dir.join("l")).unwrap();

        let rows = common_rows(&[f1, f2, dir.join("d"), dir.join("l")]);
        let map: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert!(map.contains(&("Entries", "4 entries")), "{map:?}");
        assert!(
            map.contains(&("Of which", "2 files, 1 directory, 1 symlink")),
            "{map:?}"
        );
        // Gesamtgröße nur reguläre Dateien: 5 + 8 = 13.
        assert!(
            map.contains(&("Total size", format_size(13).as_str())),
            "{map:?}"
        );
        assert!(!map.iter().any(|(k, _)| *k == "Unreadable"), "{map:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn common_rows_handles_single_and_missing() {
        let dir =
            std::env::temp_dir().join(format!("yzg-fs-fi-common1-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("only.bin");
        fs::write(&f, "0123456789").unwrap();

        // Einzelner Eintrag: Plural sauber.
        let rows = common_rows(&[f.clone()]);
        let map: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert!(map.contains(&("Entries", "1 entry")), "{map:?}");
        assert!(map.contains(&("Of which", "1 file")), "{map:?}");
        assert!(
            map.contains(&("Total size", format_size(10).as_str())),
            "{map:?}"
        );

        // Fehlender Pfad → Unreadable-Zeile, kein Panic.
        let rows = common_rows(&[f, PathBuf::from("/nonexistent/yzg-fi-x")]);
        let map: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert!(map.contains(&("Entries", "2 entries")), "{map:?}");
        assert!(map.contains(&("Unreadable", "1 missing")), "{map:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}
