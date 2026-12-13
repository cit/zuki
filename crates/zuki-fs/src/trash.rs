//! Freedesktop trash bin (XDG trash specification): the trash layout,
//! `.trashinfo` parsing, and the restore/empty operations.
//!
//! The env-based entry points (`root`, `files_dir`, `restore_entry`, …)
//! read `XDG_DATA_HOME`/`HOME` at call time, so a runtime override
//! (e.g. the UI smoke test) points the whole module at a different
//! trash. The `*_in` variants take an explicit root and carry the
//! testable logic.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::OpError;
use crate::archive::unique_path_with_kind;
use crate::remove_entry;

/// Trash root: `$XDG_DATA_HOME/Trash` (only when set and absolute),
/// otherwise `~/.local/share/Trash`. `None` without a home directory.
pub fn root() -> Option<PathBuf> {
    match env::var_os("XDG_DATA_HOME") {
        Some(value) if !value.is_empty() && Path::new(&value).is_absolute() => {
            Some(PathBuf::from(value).join("Trash"))
        }
        _ => {
            let home = env::var_os("HOME")?;
            Some(
                PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("Trash"),
            )
        }
    }
}

/// The `files` subdirectory of the trash root — what the trash view
/// lists.
pub fn files_dir() -> Option<PathBuf> {
    root().map(|root| root.join("files"))
}

/// The `info` subdirectory of the trash root (`.trashinfo` files).
pub fn info_dir() -> Option<PathBuf> {
    root().map(|root| root.join("info"))
}

fn home_or_dot() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn no_home() -> OpError {
    OpError::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "no home directory",
    ))
}

/// `true` when `path` points to the trash `files` directory of `root`
/// (symlinks resolved on both sides when possible).
pub fn is_files_dir_in(path: &Path, root: &Path) -> bool {
    let files = root.join("files");
    let left = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let right = files.canonicalize().unwrap_or(files);
    left == right
}

/// `true` when `path` is the trash `files` directory of the active
/// trash (see [`root`]).
pub fn is_files_dir(path: &Path) -> bool {
    let Some(root) = root() else {
        return false;
    };
    is_files_dir_in(path, &root)
}

/// Percent-decode an RFC 3986 percent-encoded string (`%41` → `A`).
/// Invalid sequences (bad hex, trailing `%`) are kept verbatim.
pub fn percent_decode(input: &str) -> String {
    fn hex_value(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses a `.trashinfo` file: the decoded `Path=` value, made
/// absolute (a relative value is resolved against the home directory,
/// per the spec). `None` for a missing file, a missing/empty value, or
/// a value containing `..` components (see [`has_parent_dir`]).
pub fn parse_trashinfo(path: &Path) -> Option<PathBuf> {
    let content = fs::read_to_string(path).ok()?;
    let value = content
        .lines()
        .find_map(|line| line.strip_prefix("Path="))?
        .trim();
    let decoded = percent_decode(value);
    if decoded.is_empty() {
        return None;
    }
    let path = PathBuf::from(decoded);
    let path = if path.is_absolute() {
        path
    } else {
        // Relative `Path=` values are relative to the home directory.
        let home = env::var_os("HOME")?;
        PathBuf::from(home).join(path)
    };
    // A crafted `.trashinfo` may carry percent-encoded `../` chains
    // (`Path=%2Fhome%2Fx%2F..%2F..%2F..%2Fetc%2F...`); restoring such
    // an entry would write outside the original location. Reject → the
    // caller falls back to the fallback directory.
    if has_parent_dir(&path) {
        return None;
    }
    Some(path)
}

/// `true` when any component of `path` is `..`. Legitimate trashinfo
/// values never contain `..`; only a crafted (attacker-controlled)
/// one would, to escape the original location on restore.
fn has_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
}

/// The original location of the trashed entry `name` according to
/// `info/<name>.trashinfo` inside `root`; `None` for foreign entries
/// without an info file.
pub fn original_in(root: &Path, name: &str) -> Option<PathBuf> {
    let info = root.join("info").join(format!("{name}.trashinfo"));
    parse_trashinfo(&info)
}

/// The original location of the trashed entry `name` (active trash).
pub fn original_for(name: &str) -> Option<PathBuf> {
    let root = root()?;
    original_in(&root, name)
}

/// `true` when `path` is inside (or is) the trash `root`.
fn is_inside(root: &Path, path: &Path) -> bool {
    let left = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let right = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    left.starts_with(&right)
}

/// Restore target for the trashed entry `name`: the original parent
/// directory (from `info/<name>.trashinfo` in `root`) when it still
/// exists and is not the trash itself or one of its subdirectories,
/// otherwise `fallback`. The restored NAME is the original one from the
/// `.trashinfo` too — the trash renames on collision (`a.txt.2`), and
/// that internal name used to come back with the file. Same-kind name
/// collisions take a `-1`, `-2`, … suffix (extension kept, like
/// extraction).
pub fn resolve_target_in(root: &Path, name: &str, is_dir: bool, fallback: &Path) -> PathBuf {
    let original = original_in(root, name);
    let restored_name = original
        .as_ref()
        .and_then(|original| original.file_name())
        .map(|file| file.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let base = original
        .and_then(|original| original.parent().map(Path::to_path_buf))
        .filter(|parent| {
            parent.is_dir() && !is_inside(root, parent) && !is_files_dir_in(parent, root)
        })
        .unwrap_or_else(|| fallback.to_path_buf());
    unique_path_with_kind(&base.join(restored_name), is_dir)
}

/// Restore target for the trashed entry `name` (active trash; fallback
/// = home directory).
pub fn resolve_restore_target(name: &str, is_dir: bool) -> PathBuf {
    let Some(root) = root() else {
        return PathBuf::from(name);
    };
    resolve_target_in(&root, name, is_dir, &home_or_dot())
}

/// Restores one trashed entry (inside `files/` of `root`): moves it to
/// its resolved target and deletes the `.trashinfo` (best effort).
/// Returns the final target path. A cross-device rename fails with the
/// io error (v1 has no copy fallback).
pub fn restore_entry_in(root: &Path, trashed: &Path, fallback: &Path) -> Result<PathBuf, OpError> {
    let name = trashed
        .file_name()
        .ok_or_else(|| OpError::MissingName(trashed.to_path_buf()))?
        .to_string_lossy()
        .into_owned();
    let is_dir = fs::symlink_metadata(trashed)
        .map(|meta| meta.is_dir())
        .unwrap_or(false);
    let target = resolve_target_in(root, &name, is_dir, fallback);
    fs::rename(trashed, &target)?;
    let _ = fs::remove_file(root.join("info").join(format!("{name}.trashinfo")));
    Ok(target)
}

/// Restores one trashed entry (active trash; fallback = home).
pub fn restore_entry(trashed: &Path) -> Result<PathBuf, OpError> {
    let root = root().ok_or_else(no_home)?;
    restore_entry_in(&root, trashed, &home_or_dot())
}

/// Permanently deletes the trashed entry `name` (in `files/` of
/// `root`) and its `.trashinfo`.
pub fn erase_in(root: &Path, name: &str) -> Result<(), OpError> {
    remove_entry(&root.join("files").join(name))?;
    let _ = fs::remove_file(root.join("info").join(format!("{name}.trashinfo")));
    Ok(())
}

/// Permanently deletes the trashed entry `name` (active trash).
pub fn erase(name: &str) -> Result<(), OpError> {
    let root = root().ok_or_else(no_home)?;
    erase_in(&root, name)
}

/// Lists the trashed entry names in `files/` of `root` (an empty/
/// missing files directory yields an empty list).
pub fn list_names_in(root: &Path) -> Result<Vec<String>, OpError> {
    let files = root.join("files");
    let dir = match fs::read_dir(&files) {
        Ok(dir) => dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut names = Vec::new();
    for entry in dir {
        let Ok(entry) = entry else {
            continue;
        };
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// Lists the trashed entry names (active trash).
pub fn list_names() -> Result<Vec<String>, OpError> {
    let root = root().ok_or_else(no_home)?;
    list_names_in(&root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(byte: u8) -> String {
        format!("%{byte:02X}")
    }

    #[test]
    fn percent_decode_handles_sequences() {
        assert_eq!(percent_decode("/tmp/a%20b%2Fc.txt"), "/tmp/a b/c.txt");
        assert_eq!(percent_decode("a%41b"), "aAb");
        assert_eq!(percent_decode("a%4b"), "aK"); // valid hex → uppercase K
        assert_eq!(percent_decode("a%zz"), "a%zz"); // invalid hex kept
        assert_eq!(percent_decode("a%"), "a%"); // trailing % kept
        assert_eq!(percent_decode(""), "");
    }

    #[test]
    fn percent_decode_roundtrips_percent() {
        // A literal % must be encoded as %25 before decoding.
        assert_eq!(percent_decode(&format!("100{}off", hex(0x25))), "100%off");
    }

    #[test]
    fn parse_trashinfo_reads_path_value() {
        let tmp = std::env::temp_dir().join(format!("zuki-fs-trashinfo-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        let info = tmp.join("a.txt.trashinfo");
        fs::write(
            &info,
            "[Trash Info]\nPath=/tmp/target%2Fweird/file.txt\nDeletionDate=2026-01-01T00:00:00\n",
        )
        .unwrap();
        assert_eq!(
            parse_trashinfo(&info),
            Some(PathBuf::from("/tmp/target/weird/file.txt"))
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_trashinfo_missing_file_or_value() {
        let missing = Path::new("/nonexistent/a.trashinfo");
        assert_eq!(parse_trashinfo(missing), None);
        let tmp =
            std::env::temp_dir().join(format!("zuki-fs-trashinfo-none-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        let info = tmp.join("b.trashinfo");
        fs::write(&info, "[Trash Info]\nDeletionDate=2026-01-01T00:00:00\n").unwrap();
        assert_eq!(parse_trashinfo(&info), None);
        fs::write(&info, "[Trash Info]\nPath=\n").unwrap();
        assert_eq!(parse_trashinfo(&info), None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_trashinfo_relative_path_uses_home() {
        let Some(home) = env::var_os("HOME") else {
            return; // test environment without HOME
        };
        let tmp =
            std::env::temp_dir().join(format!("zuki-fs-trashinfo-rel-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        let info = tmp.join("c.trashinfo");
        fs::write(&info, "[Trash Info]\nPath=docs/c.txt\n").unwrap();
        assert_eq!(
            parse_trashinfo(&info),
            Some(PathBuf::from(&home).join("docs/c.txt"))
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_trashinfo_rejects_parent_dir_traversal() {
        let tmp =
            std::env::temp_dir().join(format!("zuki-fs-trashinfo-evil-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let _ = fs::create_dir_all(&tmp);
        let info = tmp.join("evil.trashinfo");
        // Percent-encoded absolute path with a `../` chain.
        fs::write(
            &info,
            "[Trash Info]\nPath=%2Fhome%2Fuser%2F..%2F..%2F..%2Fetc%2Fcron.d%2Fevil\n",
        )
        .unwrap();
        assert_eq!(parse_trashinfo(&info), None);
        // Relative variant (resolved against HOME; without HOME the
        // home lookup already yields None).
        fs::write(&info, "[Trash Info]\nPath=..%2F..%2Fetc%2Fcron.d%2Fevil\n").unwrap();
        assert_eq!(parse_trashinfo(&info), None);
        // A literal (not encoded) `..` is rejected as well.
        fs::write(&info, "[Trash Info]\nPath=/tmp/../../etc/evil\n").unwrap();
        assert_eq!(parse_trashinfo(&info), None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_target_crafted_trashinfo_falls_back() {
        let (root, _) = workspace("crafted");
        let fallback = root.parent().unwrap();
        fs::write(
            root.join("info").join("evil.trashinfo"),
            "Path=/tmp/..%2F..%2F..%2Fetc%2Fcron.d%2Fevil\n",
        )
        .unwrap();
        // The traversal value is rejected by the parser → the restore
        // target must be the fallback, never the crafted location.
        assert_eq!(
            resolve_target_in(&root, "evil", false, fallback),
            fallback.join("evil")
        );
        let _ = fs::remove_dir_all(fallback);
    }

    // Parallel tests get distinct fixture workspaces (same PID
    // otherwise).
    static FIXTURE_COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// Temporary workspace: `(trash root, target dir OUTSIDE the trash
    /// root)` — a restore into a dir inside the trash root would be
    /// rejected by design.
    fn workspace(tag: &str) -> (PathBuf, PathBuf) {
        let n = FIXTURE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let ws =
            std::env::temp_dir().join(format!("zuki-fs-trash-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&ws);
        let root = ws.join("trash");
        fs::create_dir_all(root.join("files")).unwrap();
        fs::create_dir_all(root.join("info")).unwrap();
        let target = ws.join("orig");
        fs::create_dir_all(&target).unwrap();
        (root, target)
    }

    #[test]
    fn resolve_target_uses_original_parent_and_dedups() {
        let (root, target_dir) = workspace("dedup");
        fs::write(
            root.join("info").join("a.txt.trashinfo"),
            format!("Path={}\n", target_dir.join("a.txt").display()),
        )
        .unwrap();
        // Free target.
        assert_eq!(
            resolve_target_in(&root, "a.txt", false, &root),
            target_dir.join("a.txt")
        );
        // File collision → -1 (extension kept).
        fs::write(target_dir.join("a.txt"), "").unwrap();
        assert_eq!(
            resolve_target_in(&root, "a.txt", false, &root),
            target_dir.join("a-1.txt")
        );
        // A directory does not collide with a file of the same name.
        let _ = fs::remove_file(target_dir.join("a.txt"));
        assert_eq!(
            resolve_target_in(&root, "a.txt", true, &root),
            target_dir.join("a.txt")
        );
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn restore_uses_the_original_name_not_the_trash_name() {
        // GIO stores a second trashed `a.txt` as `a.txt.2`; the restore
        // must bring back `a.txt`, not `a.txt.2`.
        let (root, target_dir) = workspace("origname");
        fs::write(
            root.join("info").join("a.txt.2.trashinfo"),
            format!("Path={}\n", target_dir.join("a.txt").display()),
        )
        .unwrap();
        assert_eq!(
            resolve_target_in(&root, "a.txt.2", false, &root),
            target_dir.join("a.txt")
        );
        // Without a readable .trashinfo the trash name is all we have.
        let fallback = root.parent().unwrap();
        assert_eq!(
            resolve_target_in(&root, "b.txt.3", false, fallback),
            fallback.join("b.txt.3")
        );
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn resolve_target_falls_back_on_missing_or_foreign_parent() {
        let (root, _) = workspace("fallback");
        // Fallback = the workspace dir (outside the trash root).
        let fallback = root.parent().unwrap();
        // No .trashinfo at all → foreign entry → fallback.
        assert_eq!(
            resolve_target_in(&root, "stray.txt", false, fallback),
            fallback.join("stray.txt")
        );
        // Original parent deleted → fallback.
        fs::write(
            root.join("info").join("gone.txt.trashinfo"),
            format!(
                "Path={}\n",
                root.join("vanished").join("gone.txt").display()
            ),
        )
        .unwrap();
        assert_eq!(
            resolve_target_in(&root, "gone.txt", false, fallback),
            fallback.join("gone.txt")
        );
        // Original parent inside the trash → fallback (the entry must
        // not land back in the trash).
        fs::write(
            root.join("info").join("nested.txt.trashinfo"),
            format!("Path={}\n", root.join("files").join("nested.txt").display()),
        )
        .unwrap();
        assert_eq!(
            resolve_target_in(&root, "nested.txt", false, fallback),
            fallback.join("nested.txt")
        );
        let _ = fs::remove_dir_all(fallback);
    }

    #[test]
    fn restore_roundtrip_file_and_directory() {
        let (root, target_dir) = workspace("restore");
        let fallback = root.parent().unwrap();
        // File entry.
        fs::write(root.join("files").join("a.txt"), "payload").unwrap();
        fs::write(
            root.join("info").join("a.txt.trashinfo"),
            format!("Path={}\n", target_dir.join("a.txt").display()),
        )
        .unwrap();
        let restored =
            restore_entry_in(&root, &root.join("files").join("a.txt"), fallback).unwrap();
        assert_eq!(restored, target_dir.join("a.txt"));
        assert_eq!(fs::read_to_string(&restored).unwrap(), "payload");
        assert!(!root.join("info").join("a.txt.trashinfo").exists());

        // Directory entry (the trashed tree keeps its content).
        fs::create_dir_all(root.join("files").join("tree").join("sub")).unwrap();
        fs::write(
            root.join("files").join("tree").join("sub").join("f.txt"),
            "x",
        )
        .unwrap();
        fs::write(
            root.join("info").join("tree.trashinfo"),
            format!("Path={}\n", target_dir.join("tree").display()),
        )
        .unwrap();
        let restored = restore_entry_in(&root, &root.join("files").join("tree"), fallback).unwrap();
        assert_eq!(restored, target_dir.join("tree"));
        assert_eq!(
            fs::read_to_string(target_dir.join("tree").join("sub").join("f.txt")).unwrap(),
            "x"
        );
        let _ = fs::remove_dir_all(fallback);
    }

    #[test]
    fn erase_removes_entry_and_info() {
        let (root, _) = workspace("erase");
        fs::write(root.join("files").join("a.txt"), "x").unwrap();
        fs::write(root.join("info").join("a.txt.trashinfo"), "Path=/x\n").unwrap();
        erase_in(&root, "a.txt").unwrap();
        assert!(!root.join("files").join("a.txt").exists());
        assert!(!root.join("info").join("a.txt.trashinfo").exists());
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn list_names_lists_the_files_dir() {
        let (root, _) = workspace("list");
        fs::write(root.join("files").join("b"), "").unwrap();
        fs::create_dir_all(root.join("files").join("a")).unwrap();
        assert_eq!(
            list_names_in(&root).unwrap(),
            vec!["a".to_string(), "b".to_string()]
        );
        // Missing files dir → empty list.
        let n = FIXTURE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let empty_root =
            std::env::temp_dir().join(format!("zuki-fs-trash-none-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&empty_root);
        fs::create_dir_all(&empty_root).unwrap();
        assert_eq!(list_names_in(&empty_root).unwrap(), Vec::<String>::new());
        let _ = fs::remove_dir_all(root.parent().unwrap());
        let _ = fs::remove_dir_all(&empty_root);
    }

    #[test]
    fn is_files_dir_in_matches_only_the_files_dir() {
        let (root, _) = workspace("isdir");
        let files = root.join("files");
        assert!(is_files_dir_in(&files, &root));
        assert!(!is_files_dir_in(&root.join("info"), &root));
        assert!(!is_files_dir_in(&root, &root));
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn trashinfo_name_is_an_osstring_roundtrip() {
        // Guard: non-UTF-8 names pass through the name handling
        // (string lossy) without panicking.
        use std::os::unix::ffi::OsStringExt;
        let (root, _) = workspace("osstring");
        let name = std::ffi::OsString::from_vec(vec![
            b'w', b'e', b'i', b'r', b'd', 0xff, b'.', b't', b'x', b't',
        ]);
        let path = root.join("files").join(&name);
        fs::write(&path, "").unwrap();
        // The info file exists but its original parent is missing →
        // fallback.
        fs::write(
            root.join("info")
                .join(format!("{}.trashinfo", name.to_string_lossy())),
            "Path=/nonexistent-orig-dir/weird.txt\n",
        )
        .unwrap();
        let fallback = root.parent().unwrap();
        let target = resolve_target_in(&root, &name.to_string_lossy(), false, fallback);
        assert!(target.starts_with(fallback));
        let _ = fs::remove_dir_all(fallback);
    }
}
