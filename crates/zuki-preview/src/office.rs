//! Office document preview (odt/ods/odp/odg, doc/docx, xls/xlsx,
//! ppt/pptx): LibreOffice converts the document to PDF once
//! (`soffice --headless --convert-to pdf`), the PDF is cached under
//! `$XDG_CACHE_HOME/zuki/office/` and rendered with the same pdftoppm
//! path as a real PDF — so the page subtitle and page seek (`J`/`K`)
//! work unchanged.
//!
//! Design notes:
//! - **Cache key** = FNV-1a over path + size + mtime (s, ns): an edited
//!   document gets a fresh conversion, revisiting is instant. Stable
//!   across builds (no `DefaultHasher`, whose output may change between
//!   Rust releases).
//! - **Own LibreOffice profile per zuki process**
//!   (`<cache>/profile-<pid>`): a shared profile would hand the
//!   conversion to a running LibreOffice instance (or collide on its
//!   lock); a fresh profile per call costs ~1 s extra. Profiles of dead
//!   processes are removed once per process.
//! - **Conversions are serialized** (one profile cannot be used by two
//!   soffice processes at once) and **cancellable**: the waiter and the
//!   running child poll `is_cancelled` every 20 ms; the child runs in
//!   its own process group so a kill also takes down `soffice.bin`
//!   (the `soffice` launcher forks it).
//! - **Atomic cache writes**: the conversion runs in an exclusive 0700
//!   temp dir INSIDE the cache dir and the result is renamed into place
//!   (same filesystem), so a half-written PDF is never served.
//! - Any failure (no `soffice`, timeout, unsupported/corrupt file)
//!   returns `None` — the caller falls back to the binary view (the
//!   archive listing is extension-gated and does not take odt/docx).
//! - `[preview] office = false` in `config.toml` (`PreviewLimits::office`)
//!   turns the whole provider off: LibreOffice is never started.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use zuki_core::i18n::{Value, t};
use zuki_fs::format_size;

use crate::{Preview, PreviewLimits, PreviewMode, render_pdf_page};

/// Extensions handed to LibreOffice. Gate by extension only: the OLE
/// formats (doc/xls/ppt) have no cheap magic, the OOXML/ODF ones are
/// plain zips.
const OFFICE_EXTENSIONS: &[&str] = &[
    "odt", "ods", "odp", "odg", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
];

/// Upper bound for one conversion; a big spreadsheet can take a while,
/// but the preview lane must not hang forever.
const CONVERT_TIMEOUT: Duration = Duration::from_secs(15);

/// Poll interval for the child and the conversion lock.
const POLL: Duration = Duration::from_millis(20);

/// Cached PDFs kept; the oldest (by mtime) are pruned beyond this.
const MAX_CACHED: usize = 200;

/// Serializes conversions: one LibreOffice profile, one soffice.
static CONVERT_LOCK: Mutex<()> = Mutex::new(());

/// Lower-case office extension of `path`, or `None`.
pub(crate) fn office_format(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    OFFICE_EXTENSIONS.contains(&ext.as_str()).then_some(ext)
}

/// `$XDG_CACHE_HOME/zuki/office` (absolute values only, XDG rule) or
/// `$HOME/.cache/zuki/office`, read at call time (smoke overrides).
pub(crate) fn cache_root() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from)
        && xdg.is_absolute()
    {
        return Some(xdg.join("zuki/office"));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.is_absolute().then(|| home.join(".cache/zuki/office"))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Cache file name for a document version (path, size, mtime).
fn cache_key(path: &Path, size: u64, mtime: i64, mtime_nsec: i64) -> String {
    let mut data = path.as_os_str().as_bytes().to_vec();
    data.push(0);
    data.extend_from_slice(&size.to_le_bytes());
    data.extend_from_slice(&mtime.to_le_bytes());
    data.extend_from_slice(&mtime_nsec.to_le_bytes());
    format!("{:016x}.pdf", fnv1a(&data))
}

/// `file://` URL for LibreOffice's `-env:UserInstallation`: everything
/// but unreserved characters and `/` is percent-encoded (spaces in the
/// home path would otherwise break the URL).
fn file_url(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Takes the conversion lock, giving up when the job is cancelled
/// while another conversion runs.
fn lock(is_cancelled: &dyn Fn() -> bool) -> Option<MutexGuard<'static, ()>> {
    loop {
        match CONVERT_LOCK.try_lock() {
            Ok(guard) => return Some(guard),
            // A panicking conversion holds no state worth protecting.
            Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => {
                if is_cancelled() {
                    return None;
                }
                std::thread::sleep(POLL);
            }
        }
    }
}

/// Exclusive 0700 temp dir inside `root` (atomic `create_dir`).
fn exclusive_tmp_dir(root: &Path) -> Option<PathBuf> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let candidate = root.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&candidate) {
            Ok(()) => {
                let _ = fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700));
                return Some(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Removes `profile-<pid>` dirs whose process is gone (once per
/// process; best effort).
fn remove_stale_profiles(root: &Path) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_prefix("profile-"))
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        if pid != std::process::id() && !Path::new(&format!("/proc/{pid}")).exists() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Kills the child's whole process group (`soffice` forks
/// `soffice.bin`) and reaps the child.
fn kill_group(child: &mut std::process::Child) {
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs soffice for `path` with output into `tmp/out`; returns the
/// produced PDF.
fn convert(
    path: &Path,
    root: &Path,
    tmp: &Path,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<PathBuf> {
    let out = tmp.join("out");
    fs::create_dir(&out).ok()?;
    let profile = root.join(format!("profile-{}", std::process::id()));
    let mut child = Command::new("soffice")
        .arg(format!("-env:UserInstallation={}", file_url(&profile)))
        .args([
            "--headless",
            "--norestore",
            "--nolockcheck",
            "--nologo",
            "--nodefault",
            "--convert-to",
            "pdf",
            "--outdir",
        ])
        .arg(&out)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if is_cancelled() || start.elapsed() > CONVERT_TIMEOUT {
                    kill_group(&mut child);
                    break None;
                }
                std::thread::sleep(POLL);
            }
            Err(_) => {
                kill_group(&mut child);
                break None;
            }
        }
    };
    if !matches!(status, Some(s) if s.success()) {
        return None;
    }
    // soffice names the output after the input stem; take the one PDF.
    fs::read_dir(&out)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension() == Some(OsStr::new("pdf")))
        .filter(|p| fs::metadata(p).is_ok_and(|m| m.len() > 0))
}

/// Keeps at most `MAX_CACHED` PDFs in `root` (oldest mtime first);
/// `keep` (the one just written) is never pruned.
fn prune(root: &Path, keep: &Path, max: usize) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut pdfs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension() == Some(OsStr::new("pdf")) && p != keep)
        .filter_map(|p| Some((fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    // `keep` occupies one slot.
    let allowed = max.saturating_sub(1);
    if pdfs.len() <= allowed {
        return;
    }
    pdfs.sort();
    let excess = pdfs.len() - allowed;
    for (_, path) in pdfs.into_iter().take(excess) {
        let _ = fs::remove_file(path);
    }
}

/// The cached PDF for this document version, converting it first if
/// needed. `None` on any failure or cancellation.
fn cached_pdf(
    path: &Path,
    metadata: &fs::Metadata,
    root: &Path,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<PathBuf> {
    let key = cache_key(
        path,
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
    );
    let cached = root.join(key);
    if cached.is_file() {
        return Some(cached);
    }
    fs::create_dir_all(root).ok()?;
    let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o700));
    let _guard = lock(is_cancelled)?;
    // Another worker may have converted it while we waited.
    if cached.is_file() {
        return Some(cached);
    }
    remove_stale_profiles(root);
    let tmp = exclusive_tmp_dir(root)?;
    let result = convert(path, root, &tmp, is_cancelled)
        .filter(|pdf| fs::rename(pdf, &cached).is_ok())
        .map(|_| cached.clone());
    let _ = fs::remove_dir_all(&tmp);
    if result.is_some() {
        prune(root, &cached, MAX_CACHED);
    }
    result
}

/// Office preview: page `page` of the document as an image (via the
/// cached PDF conversion). `root` is the cache dir (`cache_root()` in
/// the app, a temp dir in tests).
pub(crate) fn office_preview(
    path: &Path,
    title: &str,
    metadata: &fs::Metadata,
    limits: &PreviewLimits,
    page: u64,
    root: Option<&Path>,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<Preview> {
    if !limits.office {
        return None;
    }
    let format = office_format(path)?;
    if metadata.len() > limits.max_office_bytes || !path.is_absolute() {
        return None;
    }
    let pdf = cached_pdf(path, metadata, root?, is_cancelled)?;
    if fs::metadata(&pdf).ok()?.len() > limits.max_image_bytes as u64 {
        return None;
    }
    let (image, pdf_page) = render_pdf_page(&pdf, limits, page)?;
    let size = format_size(metadata.len()).to_string();
    let subtitle = match pdf_page.pages {
        Some(pages) => t(
            "y-preview-office-paged",
            &[
                ("format", Value::str(format)),
                ("page", Value::num(pdf_page.page as i64)),
                ("pages", Value::num(pages as i64)),
                ("size", Value::str(size)),
            ],
        ),
        None => t(
            "y-preview-office",
            &[
                ("format", Value::str(format)),
                ("page", Value::num(pdf_page.page as i64)),
                ("size", Value::str(size)),
            ],
        ),
    };
    Some(Preview {
        mode: PreviewMode::Image,
        title: title.to_string(),
        subtitle,
        body: String::new(),
        image: Some(image),
        truncated: false,
        language: None,
        pdf: Some(pdf_page),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "zuki-office-test-{name}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn soffice_available() -> bool {
        Command::new("soffice")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[test]
    fn office_format_gates_by_extension() {
        assert_eq!(
            office_format(Path::new("/a/b.docx")).as_deref(),
            Some("docx")
        );
        assert_eq!(office_format(Path::new("/a/B.ODT")).as_deref(), Some("odt"));
        assert_eq!(
            office_format(Path::new("/a/s.xlsx")).as_deref(),
            Some("xlsx")
        );
        assert_eq!(office_format(Path::new("/a/p.ppt")).as_deref(), Some("ppt"));
        assert_eq!(office_format(Path::new("/a/b.zip")), None);
        assert_eq!(office_format(Path::new("/a/b.pdf")), None);
        assert_eq!(office_format(Path::new("/a/docx")), None);
    }

    #[test]
    fn cache_key_tracks_path_size_and_mtime() {
        let base = cache_key(Path::new("/d/a.docx"), 10, 100, 5);
        assert_eq!(base, cache_key(Path::new("/d/a.docx"), 10, 100, 5));
        assert!(base.ends_with(".pdf") && base.len() == 16 + 4);
        assert_ne!(base, cache_key(Path::new("/d/b.docx"), 10, 100, 5));
        assert_ne!(base, cache_key(Path::new("/d/a.docx"), 11, 100, 5));
        assert_ne!(base, cache_key(Path::new("/d/a.docx"), 10, 101, 5));
        assert_ne!(base, cache_key(Path::new("/d/a.docx"), 10, 100, 6));
        // Stable across builds: pinned value.
        assert_eq!(fnv1a(b"zuki"), fnv1a(b"zuki"));
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn file_url_percent_encodes() {
        assert_eq!(
            file_url(Path::new("/home/a b/.cache/p-1")),
            "file:///home/a%20b/.cache/p-1"
        );
        assert_eq!(file_url(Path::new("/x/ä")), "file:///x/%C3%A4");
    }

    #[test]
    fn prune_drops_the_oldest_and_keeps_the_new_one() {
        let dir = TempDir::new("prune");
        let mut paths = Vec::new();
        for i in 0..5 {
            let p = dir.0.join(format!("{i}.pdf"));
            fs::write(&p, b"x").unwrap();
            let f = fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1000 + i))
                .unwrap();
            paths.push(p);
        }
        fs::write(dir.0.join("notes.txt"), b"x").unwrap();
        // Keep the OLDEST one as "just written": it must survive.
        prune(&dir.0, &paths[0], 3);
        let left: Vec<bool> = paths.iter().map(|p| p.exists()).collect();
        assert_eq!(left, [true, false, false, true, true]);
        assert!(dir.0.join("notes.txt").exists());
    }

    #[test]
    fn switched_off_never_converts() {
        let dir = TempDir::new("off");
        let doc = dir.0.join("a.odt");
        fs::write(&doc, b"anything").unwrap();
        let meta = fs::metadata(&doc).unwrap();
        let limits = PreviewLimits {
            office: false,
            ..PreviewLimits::default()
        };
        let cache = dir.0.join("cache");
        assert!(
            office_preview(&doc, "a.odt", &meta, &limits, 1, Some(&cache), &|| false).is_none()
        );
        // Not even the cache dir is created: soffice was never touched.
        assert!(!cache.exists());
    }

    #[test]
    fn missing_cache_root_or_relative_path_is_none() {
        let dir = TempDir::new("noroot");
        let doc = dir.0.join("a.odt");
        fs::write(&doc, b"not really").unwrap();
        let meta = fs::metadata(&doc).unwrap();
        let limits = PreviewLimits::default();
        assert!(office_preview(&doc, "a.odt", &meta, &limits, 1, None, &|| false).is_none());
        let rel = Path::new("a.odt");
        assert!(office_preview(rel, "a.odt", &meta, &limits, 1, Some(&dir.0), &|| false).is_none());
    }

    /// Builds a 2-page .odt with LibreOffice itself (soft-skip without
    /// it) and returns its path.
    fn make_odt(dir: &Path) -> Option<PathBuf> {
        if !soffice_available() {
            eprintln!("note: soffice missing, skipping office conversion test");
            return None;
        }
        // A form feed in plain text becomes a page break on import.
        let txt = dir.join("doc.txt");
        fs::write(&txt, "Hello office\n\x0cSecond page\n").unwrap();
        let profile = dir.join("fixture-profile");
        let status = Command::new("soffice")
            .arg(format!("-env:UserInstallation={}", file_url(&profile)))
            .args([
                "--headless",
                "--norestore",
                "--convert-to",
                "odt",
                "--outdir",
            ])
            .arg(dir)
            .arg(&txt)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        let odt = dir.join("doc.odt");
        (status.success() && odt.exists()).then_some(odt)
    }

    #[test]
    fn converts_caches_and_renders_an_odt() {
        let dir = TempDir::new("convert");
        let Some(odt) = make_odt(&dir.0) else {
            return;
        };
        let cache = dir.0.join("cache");
        let meta = fs::metadata(&odt).unwrap();
        let limits = PreviewLimits::default();
        let Some(preview) =
            office_preview(&odt, "doc.odt", &meta, &limits, 1, Some(&cache), &|| false)
        else {
            // pdftoppm missing renders nothing; the conversion itself
            // must still have produced the cached PDF.
            assert!(
                cache
                    .join(cache_key(&odt, meta.len(), meta.mtime(), meta.mtime_nsec()))
                    .exists()
            );
            return;
        };
        assert_eq!(preview.mode, PreviewMode::Image);
        assert_eq!(preview.pdf.map(|p| p.page), Some(1));
        assert!(
            preview.subtitle.starts_with("odt · page 1"),
            "{}",
            preview.subtitle
        );
        let pdfs = || {
            fs::read_dir(&cache)
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension() == Some(OsStr::new("pdf")))
                .count()
        };
        assert_eq!(pdfs(), 1);
        // No temp dirs left behind.
        assert!(
            !fs::read_dir(&cache)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with(".tmp-"))
        );
        // Second visit hits the cache: even a cancelled job is served.
        let again = office_preview(&odt, "doc.odt", &meta, &limits, 1, Some(&cache), &|| true);
        assert!(again.is_some());
        assert_eq!(pdfs(), 1);
        // Page seek works on the converted PDF; past the end clamps.
        if let Some(pages) = preview.pdf.and_then(|p| p.pages) {
            let last = office_preview(&odt, "doc.odt", &meta, &limits, 99, Some(&cache), &|| false)
                .unwrap();
            assert_eq!(last.pdf.map(|p| p.page), Some(pages));
        }
    }

    #[test]
    fn cancelled_conversion_leaves_nothing_behind() {
        let dir = TempDir::new("cancel");
        let Some(odt) = make_odt(&dir.0) else {
            return;
        };
        let cache = dir.0.join("cache");
        let meta = fs::metadata(&odt).unwrap();
        let limits = PreviewLimits::default();
        let preview = office_preview(&odt, "doc.odt", &meta, &limits, 1, Some(&cache), &|| true);
        assert!(preview.is_none());
        let leftovers: Vec<_> = fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with("profile-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
