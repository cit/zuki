//! Clipboard text for the `copy <type>` actions (yazi parity).
//!
//! Pure text construction — the UI only writes the result to the
//! system clipboard (`gdk::Clipboard`).

use std::path::{Path, PathBuf};

use crate::action::CopyType;

/// Builds the clipboard text for `ty` over `paths` — one line per
/// entry, joined with `\n`, no trailing newline (yazi `copy` actor).
///
/// `DirPath`/`DirUrl` are the paths/URLs of the directory
/// **containing** each entry (yazi semantics — for a directory entry
/// that is its parent, not itself); an entry without a parent (the
/// filesystem root) is skipped. If that leaves no line and the type is
/// a directory type, the cwd itself is copied — yazi copies the CWD
/// path "even if the directory is empty".
pub fn clip_text(ty: CopyType, paths: &[PathBuf], cwd: &Path) -> String {
    let mut lines = Vec::with_capacity(paths.len());
    for path in paths {
        match ty {
            CopyType::Path => lines.push(path.display().to_string()),
            CopyType::Url => lines.push(file_url(path)),
            CopyType::DirPath => {
                if let Some(parent) = path.parent() {
                    lines.push(parent.display().to_string());
                }
            }
            CopyType::DirUrl => {
                if let Some(parent) = path.parent() {
                    lines.push(file_url(parent));
                }
            }
            CopyType::Filename => lines.push(
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            CopyType::NameWithoutExt => lines.push(
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
        }
    }
    if lines.is_empty() && matches!(ty, CopyType::DirPath | CopyType::DirUrl) {
        // yazi fallback: copy the CWD path even if the directory is
        // empty (or only the root is focused).
        lines.push(match ty {
            CopyType::DirPath => cwd.display().to_string(),
            _ => file_url(cwd),
        });
    }
    lines.join("\n")
}

/// `file://` URL of an absolute path (RFC 3986 percent-encoding, no
/// authority — the same rendering as yazi's `UrlBuf` for local paths).
fn file_url(path: &Path) -> String {
    let mut url = String::with_capacity(path.as_os_str().len() + 8);
    url.push_str("file://");
    for c in path.to_string_lossy().chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '.' | '_' | '~' | '/' => url.push(c),
            _ => {
                for byte in c.encode_utf8(&mut [0u8; 4]).bytes() {
                    url.push_str(&format!("%{byte:02X}"));
                }
            }
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn path_mode_copies_absolute_paths() {
        assert_eq!(
            clip_text(CopyType::Path, &[p("/home/u/a.txt")], Path::new("/home/u")),
            "/home/u/a.txt"
        );
        assert_eq!(
            clip_text(
                CopyType::Path,
                &[p("/a/b.txt"), p("/c/d.txt")],
                Path::new("/")
            ),
            "/a/b.txt\n/c/d.txt"
        );
    }

    #[test]
    fn url_mode_copies_file_urls() {
        assert_eq!(
            clip_text(CopyType::Url, &[p("/home/u/a.txt")], Path::new("/home/u")),
            "file:///home/u/a.txt"
        );
        // Space and non-ASCII characters are percent-encoded.
        assert_eq!(
            clip_text(
                CopyType::Url,
                &[p("/home/u/a b/ü.txt")],
                Path::new("/home/u")
            ),
            "file:///home/u/a%20b/%C3%BC.txt"
        );
    }

    #[test]
    fn dir_modes_copy_the_containing_directory() {
        // Also for a directory entry: the CONTAINING directory
        // (yazi semantics), not the entry itself.
        assert_eq!(
            clip_text(CopyType::DirPath, &[p("/home/u/sub")], Path::new("/home/u")),
            "/home/u"
        );
        assert_eq!(
            clip_text(CopyType::DirUrl, &[p("/home/u/sub")], Path::new("/home/u")),
            "file:///home/u"
        );
    }

    #[test]
    fn dir_modes_fall_back_to_cwd_when_nothing_is_left() {
        // No focus at all (empty directory) → cwd (yazi behavior).
        assert_eq!(
            clip_text(CopyType::DirPath, &[], Path::new("/work")),
            "/work"
        );
        assert_eq!(
            clip_text(CopyType::DirUrl, &[], Path::new("/work")),
            "file:///work"
        );
        // Root entry: no containing directory → skipped, fallback kicks in.
        assert_eq!(
            clip_text(CopyType::DirPath, &[p("/")], Path::new("/work")),
            "/work"
        );
        // A file under root still yields its containing directory.
        assert_eq!(
            clip_text(CopyType::DirPath, &[p("/a.txt")], Path::new("/work")),
            "/"
        );
    }

    #[test]
    fn filename_and_stem_modes() {
        assert_eq!(
            clip_text(CopyType::Filename, &[p("/home/u/a/b.txt")], Path::new("/")),
            "b.txt"
        );
        assert_eq!(
            clip_text(
                CopyType::NameWithoutExt,
                &[p("/home/u/a/b.txt")],
                Path::new("/")
            ),
            "b"
        );
        // Multiple extensions: only the last one is dropped.
        assert_eq!(
            clip_text(
                CopyType::NameWithoutExt,
                &[p("/home/u/a.tar.gz")],
                Path::new("/")
            ),
            "a.tar"
        );
        // Dotfile: no extension → the full name is kept (Rust's
        // `file_stem`, same as yazi's stem).
        assert_eq!(
            clip_text(
                CopyType::NameWithoutExt,
                &[p("/home/u/.bashrc")],
                Path::new("/")
            ),
            ".bashrc"
        );
        // No extension at all → the full name.
        assert_eq!(
            clip_text(
                CopyType::NameWithoutExt,
                &[p("/home/u/noext")],
                Path::new("/")
            ),
            "noext"
        );
    }

    #[test]
    fn multiple_entries_are_one_line_each() {
        assert_eq!(
            clip_text(
                CopyType::Filename,
                &[p("/a/one.txt"), p("/b/two.txt"), p("/c/three.txt")],
                Path::new("/")
            ),
            "one.txt\ntwo.txt\nthree.txt"
        );
        assert_eq!(
            clip_text(
                CopyType::DirUrl,
                &[p("/a/one.txt"), p("/b/two.txt")],
                Path::new("/")
            ),
            "file:///a\nfile:///b"
        );
    }
}
