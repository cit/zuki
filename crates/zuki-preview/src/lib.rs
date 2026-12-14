//! Preview provider without GTK.
//!
//! The function [`preview_path`] does synchronous I/O and therefore runs in the
//! preview lane of the scheduler. It delivers fully rendered text or
//! RGBA pixels, which the UI only has to put into a widget. PDF, archives and
//! video follow in M2 (see ADR-0002).

use std::fs;
use std::io::Read;
use std::path::Path;

use gdk_pixbuf::prelude::*;
use zuki_core::ArchiveKind;
use zuki_core::i18n::{Value, t, t0};
use zuki_fs::{EntryKind, ListingOptions, format_size, read_directory_capped};

mod archive;
mod audio;
mod font;
mod office;
mod video;

/// Upper limits from ADR-0002. Bytes refer to read file contents.
#[derive(Clone, Debug)]
pub struct PreviewLimits {
    pub max_text_bytes: usize,
    pub max_json_bytes: usize,
    pub max_binary_bytes: usize,
    pub max_directory_entries: usize,
    /// Most archive entries shown in the listing preview.
    pub max_archive_entries: usize,
    /// Archives larger than this are not listed and fall back to the
    /// binary preview (a giant zip would force a long central-directory
    /// scan in libarchive).
    pub max_archive_bytes: u64,
    /// Videos larger than this are not probed and fall back to the
    /// binary preview. Decoding is streamed, so this is only a size
    /// sanity cap, not a memory bound.
    pub max_video_bytes: u64,
    /// Audio files larger than this are not probed and fall back to
    /// the binary preview. Decoding is streamed (only the first 5 s of
    /// the track), so this is only a size sanity cap.
    pub max_audio_bytes: u64,
    /// Fonts larger than this are not rendered and fall back to the
    /// binary preview (a giant variable font would slow the parse).
    pub max_font_bytes: u64,
    /// Compressed single-file streams (`.gz`, `.zst`, …) larger than
    /// this are not decompressed and fall back to the binary preview.
    /// Decompression is streamed and capped at `max_text_bytes`, so
    /// this is only a size sanity cap like the archive one.
    pub max_compressed_bytes: u64,
    pub max_image_bytes: usize,
    /// Office documents larger than this are not handed to LibreOffice
    /// (conversion time grows with the document).
    pub max_office_bytes: u64,
    /// Office preview switch (`[preview] office` in `config.toml`):
    /// `false` = LibreOffice is never started.
    pub office: bool,
    /// Longest edge of the decoded image in pixels.
    pub max_image_dimension: i32,
    /// Pixel budget of the decoded image.
    pub max_image_pixels: u64,
}

impl Default for PreviewLimits {
    fn default() -> Self {
        Self {
            max_text_bytes: 16 * 1024 * 1024,
            max_json_bytes: 8 * 1024 * 1024,
            max_binary_bytes: 4 * 1024,
            max_directory_entries: 500,
            max_archive_entries: 500,
            max_archive_bytes: 4 * 1024 * 1024 * 1024,
            max_video_bytes: 16 * 1024 * 1024 * 1024,
            max_audio_bytes: 16 * 1024 * 1024 * 1024,
            max_font_bytes: 32 * 1024 * 1024,
            max_compressed_bytes: 4 * 1024 * 1024 * 1024,
            max_image_bytes: 64 * 1024 * 1024,
            max_office_bytes: 256 * 1024 * 1024,
            office: true,
            max_image_dimension: 2560,
            max_image_pixels: 40_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewMode {
    Text,
    Json,
    Directory,
    Archive,
    Binary,
    Image,
    Video,
    Audio,
    Font,
    Empty,
    Error,
}

/// Decoded image in 8-bit RGB or -RGBA, row-wise like `rowstride`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewImage {
    pub width: i32,
    pub height: i32,
    pub rowstride: usize,
    pub has_alpha: bool,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub mode: PreviewMode,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub image: Option<PreviewImage>,
    pub truncated: bool,
    pub language: Option<String>,
    /// Page position of a PDF preview (`None` for everything else):
    /// the page that was actually rendered and the document's page
    /// count. The UI uses it for page seeking (yazi `J`/`K`).
    pub pdf: Option<PdfPage>,
}

/// Which page a PDF preview shows. `page` is 1-based and already
/// clamped to the document; `pages` is `None` when `pdfinfo` could not
/// tell (then only page 1 is ever rendered).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PdfPage {
    pub page: u64,
    pub pages: Option<u64>,
}

impl Preview {
    pub fn error(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            mode: PreviewMode::Error,
            title: title.into(),
            subtitle: t0("y-preview-error"),
            body: message.into(),
            image: None,
            truncated: false,
            language: None,
            pdf: None,
        }
    }
}

/// Creates a preview for `path`.
/// `dark` is the effective UI color scheme (cosmetic: it selects the
/// font specimen's sheet/ink palette).
pub fn preview_path(path: &Path, show_hidden: bool, limits: &PreviewLimits, dark: bool) -> Preview {
    preview_path_page(path, show_hidden, limits, dark, 1)
}

/// Like [`preview_path`], but renders page `page` (1-based) of a PDF
/// instead of the first one. The page is clamped to the document (see
/// [`resolve_pdf_page`]); for every other file type it is ignored.
pub fn preview_path_page(
    path: &Path,
    show_hidden: bool,
    limits: &PreviewLimits,
    dark: bool,
    page: u64,
) -> Preview {
    preview_path_with(path, show_hidden, limits, dark, page, &|| false)
}

/// Like [`preview_path_page`], with a cancellation probe for the slow
/// providers (the office conversion polls it and kills LibreOffice when
/// the preview job is superseded).
pub fn preview_path_with(
    path: &Path,
    show_hidden: bool,
    limits: &PreviewLimits,
    dark: bool,
    page: u64,
    is_cancelled: &dyn Fn() -> bool,
) -> Preview {
    let title = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => return Preview::error(title, error.to_string()),
    };

    if metadata.is_dir() {
        return directory_preview(path, title, show_hidden, limits);
    }
    if !metadata.is_file() {
        return Preview {
            mode: PreviewMode::Empty,
            title,
            subtitle: t0("y-preview-not-regular"),
            body: String::new(),
            image: None,
            truncated: false,
            language: None,
            pdf: None,
        };
    }
    if metadata.len() == 0 {
        return Preview {
            mode: PreviewMode::Empty,
            title,
            subtitle: "0 B".into(),
            body: t0("y-preview-empty-file"),
            image: None,
            truncated: false,
            language: None,
            pdf: None,
        };
    }

    if let Some(preview) = image_preview(path, &title, &metadata, limits) {
        return preview;
    }
    // PDF via pdftoppm (taken over from yazi pdf.lua). First page is rendered as
    // JPEG and displayed like an inline image. MUST COME BEFORE the text/
    // binary branch, because simple text-heavy PDFs would otherwise
    // slip through as plain text (the NULL byte check only catches "real"
    // binary PDFs). If pdftoppm is missing or rendering fails,
    // we fall back at the end to the binary/text fallback.
    if let Some(preview) = pdf_preview(path, &title, &metadata, limits, page) {
        return preview;
    }
    // Office documents (odt/docx/xlsx/pptx/…) via a cached LibreOffice
    // PDF conversion, rendered like a PDF (page seek included). MUST
    // come before the text/binary branch. No soffice, switched off
    // (`[preview] office = false`) or a failed conversion → the
    // binary view (the archive listing is extension-gated and does not
    // take odt/docx).
    if let Some(preview) = office::office_preview(
        path,
        &title,
        &metadata,
        limits,
        page,
        office::cache_root().as_deref(),
        is_cancelled,
    ) {
        return preview;
    }
    // Archive contents (zip/tar/7z/rar, with or without compression) via
    // the system libarchive. MUST COME BEFORE the text/binary branch,
    // because archives are full of NUL bytes and would otherwise end up
    // as a hex dump. On any listing error the existing binary/text
    // fallback kicks in, so a misnamed or corrupt file never shows an
    // empty preview.
    if let Some(preview) = archive_preview(path, &title, &metadata, limits) {
        return preview;
    }
    // Video first frame (GStreamer playbin + appsink, ADR-0002 §6). Must
    // come before the text/binary branch, because container bytes would
    // otherwise just be an opaque hex dump. Any probe failure (missing
    // decoder, timeout, corrupt file) falls back to the binary preview.
    if let Some(preview) = video::video_preview(path, &title, &metadata, limits) {
        return preview;
    }
    // Audio waveform (GStreamer playbin + appsink, same probe machinery
    // as video). Must come before the text/binary branch — compressed
    // audio is binary and would otherwise be a hex dump. Any probe
    // failure (missing decoder, corrupt file, no audio track) falls
    // back to the binary preview.
    if let Some(preview) = audio::audio_preview(path, &title, &metadata, limits, dark) {
        return preview;
    }
    // Font specimen (ttf/otf/ttc): glyph outlines rendered with cairo.
    // Must come before the text/binary branch, because font files are
    // binary and would otherwise just be a hex dump. Any parse failure
    // falls back to the binary preview.
    if let Some(preview) = font::font_preview(path, &title, &metadata, limits, dark) {
        return preview;
    }
    // Compressed text (.log.gz, README.md.zst, …): single-entry
    // compressed streams are decompressed via libarchive and
    // highlighted like plain text. Containers (.tar.gz, zip, …) were
    // already taken by the archive listing above; any decode failure
    // or binary payload falls through to the text/binary branch
    // (NUL check → hex dump).
    if let Some(preview) = compressed_text_preview(path, &title, &metadata, limits) {
        return preview;
    }

    // Sniff the head first: a binary file (NUL byte early on) only
    // needs the few KiB the hex view shows. Before, ISOs, VM images and
    // every unknown binary were read up to the full text limit (16 MiB)
    // on each cursor move just to show 4 KiB of hex.
    let head = match read_prefix(path, BINARY_SNIFF_BYTES) {
        Ok(bytes) => bytes,
        Err(error) => return Preview::error(title, error.to_string()),
    };
    if head[..head.len().min(BINARY_SNIFF_BYTES)].contains(&0) {
        return binary_preview(title, &metadata, &head, limits);
    }

    let use_json = looks_like_json(path);
    let limit = if use_json {
        limits.max_json_bytes.min(limits.max_text_bytes)
    } else {
        limits.max_text_bytes
    };
    let bytes = match read_prefix(path, limit) {
        Ok(bytes) => bytes,
        Err(error) => return Preview::error(title, error.to_string()),
    };
    let truncated = bytes.len() > limit;
    let bytes = &bytes[..bytes.len().min(limit)];

    if bytes.contains(&0) {
        return binary_preview(title, &metadata, bytes, limits);
    }

    let text = String::from_utf8_lossy(bytes);
    if use_json && let Some(pretty) = pretty_json(&text) {
        return Preview {
            mode: PreviewMode::Json,
            title,
            subtitle: t(
                "y-preview-json",
                &[("size", Value::str(format_size(metadata.len()).to_string()))],
            ),
            body: pretty,
            image: None,
            truncated,
            language: Some("json".into()),
            pdf: None,
        };
    }

    let language = language_for(path);
    Preview {
        mode: PreviewMode::Text,
        title,
        subtitle: {
            let lang = language.as_deref().unwrap_or("text").to_string();
            let size = format_size(metadata.len()).to_string();
            if truncated {
                t(
                    "y-preview-text-truncated",
                    &[("lang", Value::str(lang)), ("size", Value::str(size))],
                )
            } else {
                t(
                    "y-preview-text",
                    &[("lang", Value::str(lang)), ("size", Value::str(size))],
                )
            }
        },
        body: text.into_owned(),
        image: None,
        truncated,
        language,
        pdf: None,
    }
}

/// How much of a file is read to decide "binary" (NUL byte) before the
/// full text read. Larger than the hex view (`max_binary_bytes`).
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

fn read_prefix(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(limit.min(64 * 1024) + 1);
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn directory_preview(
    path: &Path,
    title: String,
    show_hidden: bool,
    limits: &PreviewLimits,
) -> Preview {
    let options = ListingOptions {
        show_hidden,
        ..Default::default()
    };
    // Capped read: a directory with hundreds of thousands of entries
    // must not cost a `metadata()` syscall per entry just to preview
    // the first names. When truncated, the total is unknown, so the
    // subtitle shows `cap+` instead of the exact count.
    match read_directory_capped(path, &options, limits.max_directory_entries) {
        Ok((entries, truncated)) => {
            let total = entries.len();
            let mut body = String::new();
            for entry in &entries {
                let marker = if entry.kind.is_dir() { "/" } else { "" };
                let detail = match entry.kind {
                    EntryKind::Directory => String::new(),
                    _ => format!("  {}", format_size(entry.size)),
                };
                body.push_str(&format!("{}{marker}{detail}\n", entry.name));
            }
            if truncated {
                body.push_str(&t(
                    "y-preview-archive-capped",
                    &[("n", Value::num(limits.max_directory_entries as i64))],
                ));
                body.push('\n');
            }
            let subtitle = if truncated {
                t(
                    "y-preview-directory-capped",
                    &[("n", Value::num(total as i64))],
                )
            } else {
                t("y-preview-directory", &[("n", Value::num(total as i64))])
            };
            Preview {
                mode: PreviewMode::Directory,
                title,
                subtitle,
                body,
                image: None,
                truncated,
                language: None,
                pdf: None,
            }
        }
        Err(error) => Preview::error(title, error.to_string()),
    }
}

/// Lists the entries of an archive (FR-PRV-006), like the directory
/// preview but via the system libarchive. Returns `None` when the file
/// is not a recognizable archive container (a plain `.gz` is compressed
/// single-file data, not a collection) or when the listing fails — the
/// caller then falls back to the text/binary preview.
fn archive_preview(
    path: &Path,
    title: &str,
    metadata: &fs::Metadata,
    limits: &PreviewLimits,
) -> Option<Preview> {
    // Only formats that contain a collection of files.
    let kind = ArchiveKind::detect(title);
    if !matches!(
        kind,
        ArchiveKind::Zip
            | ArchiveKind::Tar
            | ArchiveKind::TarGz
            | ArchiveKind::TarXz
            | ArchiveKind::TarZst
            | ArchiveKind::TarBz2
            | ArchiveKind::SevenZip
            | ArchiveKind::Rar
    ) {
        return None;
    }
    if metadata.len() > limits.max_archive_bytes {
        return None;
    }

    let entries = archive::list_archive(path, limits.max_archive_entries).ok()?;
    let total = entries.len();
    let truncated = total > limits.max_archive_entries;
    let shown = entries.iter().take(limits.max_archive_entries);

    // Same row format as the directory preview: `name/` for folders,
    // `name  size` for files. Archive paths are nested, so the full
    // relative path is shown (a trailing slash of the entry name itself
    // would double up with the marker).
    let mut body = String::new();
    for entry in shown {
        let name = entry.name.strip_suffix('/').unwrap_or(&entry.name);
        if entry.is_dir {
            body.push_str(name);
            body.push_str("/\n");
        } else {
            body.push_str(&format!("{name}  {}\n", format_size(entry.size)));
        }
    }
    if truncated {
        // The true total is unknown by design (the header scan stops at the
        // cap), so the note says the listing was capped, not how many more
        // entries the archive holds.
        body.push_str(&t(
            "y-preview-archive-capped",
            &[("n", Value::num(limits.max_archive_entries as i64))],
        ));
        body.push('\n');
    }

    Some(Preview {
        mode: PreviewMode::Archive,
        title: title.to_string(),
        subtitle: t(
            "y-preview-archive",
            &[(
                "n",
                Value::num(total.min(limits.max_archive_entries) as i64),
            )],
        ),
        body,
        image: None,
        truncated,
        language: None,
        pdf: None,
    })
}

/// Compressed text (`.log.gz`, `README.md.zst`, …): decompresses a
/// compressed single-file stream via libarchive (ADR-0002 §5) and
/// previews the payload as highlighted text. The language comes from
/// the name with the compression extension stripped
/// (`notes.log.gz` → `log`, `README.md.zst` → markdown). Returns
/// `None` — falling through to the text/binary branch — when the
/// extension is not a known compression one, the file exceeds the
/// size cap, libarchive cannot decode the stream (corrupt data) or
/// the payload contains NUL bytes (a compressed binary or container,
/// for which the hex dump is the honest preview).
fn compressed_text_preview(
    path: &Path,
    title: &str,
    metadata: &fs::Metadata,
    limits: &PreviewLimits,
) -> Option<Preview> {
    // Extension gate: only well-known single-file compression
    // extensions pay for the libarchive open.
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let codec = match ext.as_str() {
        "gz" => "gzip",
        "zst" | "zstd" => "zstd",
        "xz" => "xz",
        "bz2" => "bzip2",
        "lz4" => "lz4",
        "lzma" => "lzma",
        "z" => "compress",
        _ => return None,
    };
    if metadata.len() > limits.max_compressed_bytes {
        return None;
    }
    let entry = archive::read_single_compressed(path, limits.max_text_bytes)?;
    // A compressed binary (image, pdf, …) or container (tar/zip
    // inside a `.gz`) would render as U+FFFD garbage or raw bytes —
    // the hex dump is more honest.
    if entry.data.contains(&0) {
        return None;
    }
    let language = language_for(&path.with_extension(""));
    let lang = language.as_deref().unwrap_or("text").to_string();
    let size = format_size(metadata.len()).to_string();
    Some(Preview {
        mode: PreviewMode::Text,
        title: title.to_string(),
        subtitle: if entry.truncated {
            t(
                "y-preview-compressed-truncated",
                &[
                    ("lang", Value::str(lang)),
                    ("codec", Value::str(codec.to_string())),
                    ("size", Value::str(size)),
                ],
            )
        } else {
            t(
                "y-preview-compressed",
                &[
                    ("lang", Value::str(lang)),
                    ("codec", Value::str(codec.to_string())),
                    ("size", Value::str(size)),
                ],
            )
        },
        body: String::from_utf8_lossy(&entry.data).into_owned(),
        image: None,
        truncated: entry.truncated,
        language,
        pdf: None,
    })
}

fn binary_preview(
    title: String,
    metadata: &fs::Metadata,
    bytes: &[u8],
    limits: &PreviewLimits,
) -> Preview {
    let bytes = &bytes[..bytes.len().min(limits.max_binary_bytes)];
    let mut body = String::new();
    for (index, chunk) in bytes.chunks(16).enumerate() {
        body.push_str(&format!("{:08x}  ", index * 16));
        for i in 0..16 {
            match chunk.get(i) {
                Some(byte) => body.push_str(&format!("{byte:02x} ")),
                None => body.push_str("   "),
            }
            if i == 7 {
                body.push(' ');
            }
        }
        body.push_str(" |");
        for byte in chunk {
            body.push(if byte.is_ascii_graphic() || *byte == b' ' {
                *byte as char
            } else {
                '.'
            });
        }
        body.push_str("|\n");
    }
    Preview {
        mode: PreviewMode::Binary,
        title,
        subtitle: t(
            "y-preview-binary",
            &[("size", Value::str(format_size(metadata.len()).to_string()))],
        ),
        body,
        image: None,
        truncated: metadata.len() > limits.max_binary_bytes as u64,
        language: None,
        pdf: None,
    }
}

/// Parses the `Pages:` line of `pdfinfo` output (poppler convention:
/// `key:  value`). Anything missing or unparseable is `None` — the
/// page count is a subtitle bonus, never a failure condition.
fn parse_pdfinfo_pages(output: &str) -> Option<u64> {
    for line in output.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("Pages:") {
            return rest.trim().parse::<u64>().ok();
        }
    }
    None
}

/// The page a PDF preview actually renders for a requested `page`
/// (1-based): clamped into `1..=pages`. Without a known page count
/// (`pdfinfo` missing or failed) only page 1 is safe — pdftoppm fails
/// on a page past the end, which would turn the preview into a hex
/// dump.
fn resolve_pdf_page(requested: u64, pages: Option<u64>) -> u64 {
    match pages {
        Some(pages) => requested.clamp(1, pages.max(1)),
        None => 1,
    }
}

/// Page count via `pdfinfo` (poppler-utils — the same package that
/// provides pdftoppm). The output is tiny (a few dozen lines), so it is
/// read after the process exits; a 2 s timeout backstops pathological
/// PDFs. Returns `None` on any failure (missing tool, error,
/// unparseable output) — the caller keeps the plain subtitle.
fn pdf_page_count(path: &Path) -> Option<u64> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut child = Command::new("pdfinfo")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Drain stdout while waiting: a PDF with huge metadata fills the
    // pipe, and pdfinfo would block until the timeout on every preview.
    // Lossy text, so odd bytes in the metadata cannot lose the page count.
    let mut pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(2);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    // The child is gone, so the pipe is closed and the reader ends.
    let stdout = reader.join().unwrap_or_default();
    if !matches!(status, Some(s) if s.success()) {
        return None;
    }
    parse_pdfinfo_pages(&stdout)
}

/// Attempts to decode `path` as an image. Returns `None` if the file
/// is not an image or not within the budget; then the text/binary logic kicks in.
/// PDF preview: render one page (`page`, 1-based, clamped to the
/// document — the first page by default) via `pdftoppm` (the tool that yazi's
/// `pdf.lua` also uses) to JPEG and show it like an inline image.
///
/// Return value:
/// - `Some(Preview)` with PreviewMode::Image for successful rendering.
/// - `None` for non-PDF (extension/magic bytes don't match), missing
///   tool or render error — the caller then falls back to the existing
///   binary/text fallback.
///
/// IMPORTANT: size cap at the entry (like image_preview) — very large PDFs
/// would otherwise cause long render times. In yazi that would run
/// async in the preloader; here the call is synchronous in the preview
/// thread, hence timeout + cap.
fn pdf_preview(
    path: &Path,
    title: &str,
    metadata: &fs::Metadata,
    limits: &PreviewLimits,
    page: u64,
) -> Option<Preview> {
    // 1) Quick exclusions: extension and magic bytes.
    let by_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false);
    let header = read_prefix(path, 5).ok()?;
    let by_magic = header.starts_with(b"%PDF-");
    if !by_ext && !by_magic {
        return None;
    }
    // 2) Input size cap: we do not render PDFs larger than the image budget,
    //    because pdftoppm would otherwise be noticeably slow. (yazi renders anyway, but
    //    there async in the plugin thread — we must not block.)
    if metadata.len() > limits.max_image_bytes as u64 {
        return None;
    }

    let (image, pdf) = render_pdf_page(path, limits, page)?;

    let width = image.width;
    let height = image.height;
    let PdfPage { page, pages } = pdf;
    Some(Preview {
        mode: PreviewMode::Image,
        title: title.to_string(),
        subtitle: match pages {
            Some(pages) => t(
                "y-preview-pdf-paged",
                &[
                    ("page", Value::num(page as i64)),
                    ("pages", Value::num(pages as i64)),
                    ("width", Value::num(width as i64)),
                    ("height", Value::num(height as i64)),
                    ("size", Value::str(format_size(metadata.len()).to_string())),
                ],
            ),
            None => t(
                "y-preview-pdf",
                &[
                    ("page", Value::num(page as i64)),
                    ("width", Value::num(width as i64)),
                    ("height", Value::num(height as i64)),
                    ("size", Value::str(format_size(metadata.len()).to_string())),
                ],
            ),
        },
        body: String::new(),
        image: Some(image),
        truncated: false,
        language: None,
        pdf: Some(pdf),
    })
}

/// Renders page `page` (1-based, clamped via [`resolve_pdf_page`]) of
/// the PDF at `path` with pdftoppm and decodes it into a preview
/// image. Shared by the PDF preview and the office preview (which
/// renders the PDF LibreOffice converted the document to). `None` on
/// any failure (missing tool, timeout, decode error, over budget).
/// A temp directory that is removed when the guard goes out of scope.
struct RemoveOnDrop(std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn render_pdf_page(
    path: &Path,
    limits: &PreviewLimits,
    page: u64,
) -> Option<(PreviewImage, PdfPage)> {
    use std::process::{Command, Stdio};

    // Page count (pdfinfo, same poppler package as pdftoppm): for the
    // subtitle and to clamp the requested page. A failure must never
    // break the preview — then page 1 and the plain subtitle are used.
    let pages = pdf_page_count(path);
    let page = resolve_pdf_page(page, pages);
    let page_arg = page.to_string();

    // 3) pdftoppm unfortunately only writes files, not stdout (poppler
    //    convention). We use a per-call unique temp dir in
    //    /tmp (atomic counter + pid). The dir is created EXCLUSIVELY
    //    (create_dir): a pre-existing dir or a symlink to a dir would
    //    be attacker-controlled, and pdftoppm's output would then be
    //    written wherever it points. Mode 0700 while in flight.
    //    Cleanup after reading in.
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static PDF_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let mut tmp_dir = None;
    for _ in 0..100 {
        let candidate = std::env::temp_dir().join(format!(
            "zuki-pdfpreview-{}-{}",
            std::process::id(),
            PDF_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                let _ =
                    std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o700));
                tmp_dir = Some(candidate);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    // Removed on EVERY return path (the early `?` returns — e.g.
    // pdftoppm not installed — used to leave the directory behind).
    let tmp_dir = RemoveOnDrop(tmp_dir?);
    let tmp_prefix = tmp_dir.0.join("render");
    let tmp_prefix_str = tmp_prefix.to_str()?.to_string();

    let mut child = Command::new("pdftoppm")
        .args([
            "-f",
            &page_arg,
            "-l",
            &page_arg,
            "-singlefile",
            "-jpeg",
            "-jpegopt",
            "quality=75",
            "-scale-to",
            "1024",
        ])
        .arg(path)
        .arg(&tmp_prefix_str)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    // Timeout: we never want to block for more than 3 s. pdftoppm on a small
    // first page is normally under 100 ms.
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(3);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    if !matches!(status, Some(s) if s.success()) {
        return None;
    }

    // 4) Read in the JPEG, then clean up the tempdir immediately (we keep the
    //    data in memory as the preview image payload).
    let jpeg_path = tmp_prefix.with_extension("jpg");
    let jpeg_buf = std::fs::read(&jpeg_path).ok();
    drop(tmp_dir);
    let jpeg_buf = jpeg_buf?;

    if jpeg_buf.is_empty() || jpeg_buf.len() > limits.max_image_bytes {
        return None;
    }

    // 4) Decode the JPEG — the same pixbuf path as image_preview.
    let loader = gdk_pixbuf::PixbufLoader::new();
    let max_dimension = limits.max_image_dimension;
    let max_pixels = limits.max_image_pixels;
    loader.connect_size_prepared(move |loader, width, height| {
        let (target_width, target_height) =
            target_dimensions(width, height, max_dimension, max_pixels);
        if target_width < width || target_height < height {
            loader.set_size(target_width, target_height);
        }
    });
    loader.write(&jpeg_buf).ok()?;
    loader.close().ok()?;
    let pixbuf = loader.pixbuf()?;
    let width = pixbuf.width();
    let height = pixbuf.height();
    if width <= 0 || height <= 0 {
        return None;
    }
    if width as u64 * height as u64 > limits.max_image_pixels {
        return None;
    }

    let has_alpha = pixbuf.has_alpha();
    let rowstride = pixbuf.rowstride() as usize;
    let pixels = pixbuf.read_pixel_bytes().as_ref().to_vec();

    Some((
        PreviewImage {
            width,
            height,
            rowstride,
            has_alpha,
            pixels,
        },
        PdfPage { page, pages },
    ))
}

fn image_preview(
    path: &Path,
    title: &str,
    metadata: &fs::Metadata,
    limits: &PreviewLimits,
) -> Option<Preview> {
    if metadata.len() > limits.max_image_bytes as u64 {
        return None;
    }

    let header = read_prefix(path, 16).ok()?;
    if !has_image_extension(path) && !sniff_image(&header) {
        return None;
    }

    let bytes = fs::read(path).ok()?;
    let loader = gdk_pixbuf::PixbufLoader::new();
    let max_dimension = limits.max_image_dimension;
    let max_pixels = limits.max_image_pixels;
    loader.connect_size_prepared(move |loader, width, height| {
        let (target_width, target_height) =
            target_dimensions(width, height, max_dimension, max_pixels);
        if target_width < width || target_height < height {
            loader.set_size(target_width, target_height);
        }
    });
    loader.write(&bytes).ok()?;
    loader.close().ok()?;
    let pixbuf = loader.pixbuf()?;

    let width = pixbuf.width();
    let height = pixbuf.height();
    if width <= 0 || height <= 0 {
        return None;
    }
    if width as u64 * height as u64 > limits.max_image_pixels {
        return None;
    }

    let has_alpha = pixbuf.has_alpha();
    let rowstride = pixbuf.rowstride() as usize;
    let pixels = pixbuf.read_pixel_bytes().as_ref().to_vec();
    let format = image_format_name(path);
    Some(Preview {
        mode: PreviewMode::Image,
        title: title.to_string(),
        subtitle: t(
            "y-preview-image",
            &[
                ("format", Value::str(format)),
                ("width", Value::num(width as i64)),
                ("height", Value::num(height as i64)),
                ("size", Value::str(format_size(metadata.len()).to_string())),
            ],
        ),
        body: String::new(),
        image: Some(PreviewImage {
            width,
            height,
            rowstride,
            has_alpha,
            pixels,
        }),
        truncated: false,
        language: None,
        pdf: None,
    })
}

/// Scales `width`×`height` so that both budgets are respected.
pub(crate) fn target_dimensions(
    width: i32,
    height: i32,
    max_dimension: i32,
    max_pixels: u64,
) -> (i32, i32) {
    if width <= 0 || height <= 0 {
        return (width.max(1), height.max(1));
    }
    let mut scaled_width = width as f64;
    let mut scaled_height = height as f64;

    let max_dimension = max_dimension.max(1) as f64;
    let dimension_scale = (max_dimension / scaled_width)
        .min(max_dimension / scaled_height)
        .min(1.0);
    scaled_width *= dimension_scale;
    scaled_height *= dimension_scale;

    let pixels = scaled_width * scaled_height;
    if pixels > max_pixels as f64 {
        let pixel_scale = (max_pixels as f64 / pixels).sqrt();
        scaled_width *= pixel_scale;
        scaled_height *= pixel_scale;
    }

    (
        (scaled_width.round() as i32).max(1),
        (scaled_height.round() as i32).max(1),
    )
}

fn has_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "jpe"
                    | "gif"
                    | "webp"
                    | "bmp"
                    | "tif"
                    | "tiff"
                    | "ico"
                    | "svg"
                    | "svgz"
                    | "avif"
                    | "heic"
                    | "heif"
                    | "jxl"
                    | "qoi"
            )
        })
}

fn sniff_image(header: &[u8]) -> bool {
    header.starts_with(b"\x89PNG\r\n\x1a\n")
        || header.starts_with(&[0xff, 0xd8, 0xff])
        || header.starts_with(b"GIF87a")
        || header.starts_with(b"GIF89a")
        || (header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WEBP"))
        || header.starts_with(b"BM")
        || header.starts_with(b"II*\0")
        || header.starts_with(b"MM\0*")
        || (header.get(4..8) == Some(b"ftyp") && is_image_brand(header.get(8..12)))
}

/// ISO-BMFF major brands of image formats (AVIF, HEIF/HEIC). The `ftyp`
/// box alone also starts every mp4/mov/m4a/3gp — those used to be read
/// whole (up to 64 MiB) into the pixbuf loader before the video/audio
/// preview even ran.
fn is_image_brand(brand: Option<&[u8]>) -> bool {
    matches!(
        brand,
        Some(b"avif" | b"avis" | b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1")
    )
}

fn image_format_name(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_uppercase())
        .unwrap_or_else(|| "image".into())
}

fn looks_like_json(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
}

fn pretty_json(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

/// Language detection for the preview subtitle AND the GtkSourceView
/// buffer — the returned id is a GtkSourceView language id (the single
/// source of truth, so the buffer can apply it directly). Extension
/// based; a few special file names are handled first.
fn language_for(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;

    // Special file names without a (useful) extension.
    let special = match name {
        "Dockerfile" => Some("docker"),
        "Makefile" | "GNUmakefile" | "makefile" => Some("makefile"),
        "CMakeLists.txt" => Some("cmake"),
        "meson.build" => Some("meson"),
        "Podfile" | "Rakefile" | "Gemfile" | "Vagrantfile" => Some("ruby"),
        ".bashrc" | ".bash_profile" | ".bash_login" | ".profile" | ".zshrc" | ".zprofile"
        | ".zshenv" => Some("sh"),
        ".env" | ".editorconfig" => Some("ini"),
        _ => None,
    };
    if let Some(language) = special {
        return Some(language.to_string());
    }

    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let language = match extension.as_str() {
        "rs" => "rust",
        "toml" => "toml",
        "md" | "markdown" => "markdown",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "ksh" | "zsh" => "sh",
        "fish" => "fish",
        "py" | "pyw" => "python",
        "js" | "mjs" | "cjs" => "js",
        "jsx" => "jsx",
        "ts" | "tsx" => "typescript",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" => "cpp",
        "cs" => "c-sharp",
        "java" => "java",
        "go" => "go",
        "kt" | "kts" => "kotlin",
        "scala" => "scala",
        "swift" => "swift",
        "dart" => "dart",
        "groovy" | "gradle" => "groovy",
        "php" | "phtml" => "php",
        "rb" | "rake" | "gemspec" => "ruby",
        "pl" | "pm" => "perl",
        "lua" => "lua",
        "nix" => "nix",
        "html" | "htm" => "html",
        "erb" => "erb",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "xml" => "xml",
        "xsl" => "xslt",
        "dtd" => "dtd",
        "sql" => "sql",
        "ini" | "cfg" | "config" => "ini",
        "desktop" => "desktop",
        "cmake" => "cmake",
        "tex" | "sty" => "latex",
        "texi" | "texinfo" => "texinfo",
        "rst" => "rst",
        "adoc" | "asciidoc" => "asciidoc",
        "wiki" => "mediawiki",
        "po" => "gettext-translation",
        "bib" => "bibtex",
        "awk" => "awk",
        "pas" => "pascal",
        "erl" | "hrl" => "erlang",
        "ex" | "exs" => "elixir",
        "hs" => "haskell",
        "lhs" => "haskell-literate",
        "ml" | "mli" => "ocaml",
        "fs" | "fsi" | "fsx" => "fsharp",
        "v" => "verilog",
        "sv" | "svh" => "systemverilog",
        "vhd" | "vhdl" => "vhdl",
        "vala" | "vapi" => "vala",
        "zig" => "zig",
        "jl" => "julia",
        "r" => "r",
        "bat" | "cmd" => "dosbatch",
        "ps1" | "psm1" | "psd1" => "powershell",
        "vb" => "vbnet",
        "tf" | "tfvars" => "terraform",
        "gd" => "gdscript",
        "cu" | "cuh" => "cuda",
        "twig" => "twig",
        "pp" => "puppet",
        "proto" => "proto",
        "y" => "yacc",
        "l" => "lex",
        "m4" => "m4",
        "dot" => "dot",
        "csv" => "csv",
        "diff" | "patch" => "diff",
        "yar" => "yara",
        "spec" => "rpmspec",
        "oct" => "octave",
        "cl" => "opencl",
        "glsl" => "glsl",
        "d" => "d",
        "as" => "actionscript",
        "ada" => "ada",
        "sol" => "solidity",
        "re" | "rei" => "reasonml",
        "sparql" | "rq" => "sparql",
        "m" => "matlab",
        "asp" => "asp",
        _ => return None,
    };
    Some(language.to_string())
}

#[cfg(test)]
mod json_depth_tests {
    use super::*;

    #[test]
    fn deeply_nested_json_does_not_crash_the_preview() {
        // A hostile .json of nested arrays: the preview parses JSON for
        // pretty-printing and must degrade to plain text, never overflow
        // the worker's stack. serde_json's recursion limit catches this
        // shape (also before the 1.0.157 update for RUSTSEC-2026-0650,
        // which concerns other paths) — kept as a regression guard.
        let dir = std::env::temp_dir().join(format!("zuki-json-depth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("deep.json");
        let depth = 200_000;
        let mut text = "[".repeat(depth);
        text.push_str(&"]".repeat(depth));
        std::fs::write(&path, text).unwrap();
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(
            preview.mode,
            PreviewMode::Text | PreviewMode::Json
        ));
    }
}

#[cfg(test)]
mod sniff_tests {
    use super::*;

    #[test]
    fn ftyp_counts_as_image_only_for_image_brands() {
        let ftyp = |brand: &[u8; 4]| {
            let mut header = vec![0, 0, 0, 0x18];
            header.extend_from_slice(b"ftyp");
            header.extend_from_slice(brand);
            header
        };
        assert!(sniff_image(&ftyp(b"avif")));
        assert!(sniff_image(&ftyp(b"heic")));
        assert!(sniff_image(&ftyp(b"mif1")));
        // Video/audio containers share the ftyp box.
        assert!(!sniff_image(&ftyp(b"isom")));
        assert!(!sniff_image(&ftyp(b"mp42")));
        assert!(!sniff_image(&ftyp(b"qt  ")));
        assert!(!sniff_image(&ftyp(b"M4A ")));
        assert!(!sniff_image(b"\0\0\0\x18ftyp"));
    }

    #[test]
    fn a_large_binary_shows_the_hex_view() {
        // 2 MiB of zeros named like nothing in particular: the preview
        // must be the hex view, built from the first KiB only.
        let dir = std::env::temp_dir().join(format!("zuki-sniff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("blob.dat");
        std::fs::write(&path, vec![0u8; 2 * 1024 * 1024]).unwrap();
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(preview.mode, PreviewMode::Binary);
        assert!(preview.truncated);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "zuki-preview-{label}-{}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
            let path = self.0.join(name);
            let mut file = File::create(&path).unwrap();
            file.write_all(bytes).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn previews_text_with_language() {
        let dir = TempDir::new("text");
        let path = dir.write("main.rs", b"fn main() {}\n");
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Text);
        assert_eq!(preview.language.as_deref(), Some("rust"));
        assert_eq!(preview.body, "fn main() {}\n");
        assert!(!preview.truncated);
    }

    /// `language_for` returns GtkSourceView language ids (the buffer
    /// applies them directly), including many common extensions.
    #[test]
    fn language_for_maps_extensions_to_sourceview_ids() {
        for (name, want) in [
            ("a.rs", "rust"),
            ("a.toml", "toml"),
            ("a.md", "markdown"),
            ("a.json", "json"),
            ("a.yaml", "yaml"),
            ("a.yml", "yaml"),
            ("a.sh", "sh"),
            ("a.zsh", "sh"),
            ("a.fish", "fish"),
            ("a.py", "python"),
            ("a.js", "js"),
            ("a.jsx", "jsx"),
            ("a.ts", "typescript"),
            ("a.tsx", "typescript"),
            ("a.c", "c"),
            ("a.h", "c"),
            ("a.cpp", "cpp"),
            ("a.cs", "c-sharp"),
            ("a.java", "java"),
            ("a.go", "go"),
            ("a.kt", "kotlin"),
            ("a.scala", "scala"),
            ("a.swift", "swift"),
            ("a.php", "php"),
            ("a.rb", "ruby"),
            ("a.pl", "perl"),
            ("a.lua", "lua"),
            ("a.nix", "nix"),
            ("a.html", "html"),
            ("a.css", "css"),
            ("a.scss", "scss"),
            ("a.xml", "xml"),
            ("a.sql", "sql"),
            ("a.ini", "ini"),
            ("a.tex", "latex"),
            ("a.rst", "rst"),
            ("a.adoc", "asciidoc"),
            ("a.hs", "haskell"),
            ("a.ml", "ocaml"),
            ("a.ex", "elixir"),
            ("a.erl", "erlang"),
            ("a.ps1", "powershell"),
            ("a.vb", "vbnet"),
            ("a.tf", "terraform"),
            ("a.csv", "csv"),
            ("a.zig", "zig"),
            ("a.jl", "julia"),
            ("a.r", "r"),
        ] {
            assert_eq!(
                language_for(Path::new(name)).as_deref(),
                Some(want),
                "{name}"
            );
        }
    }

    #[test]
    fn language_for_special_filenames() {
        for (name, want) in [
            ("Dockerfile", "docker"),
            ("Makefile", "makefile"),
            ("CMakeLists.txt", "cmake"),
            ("meson.build", "meson"),
            ("Podfile", "ruby"),
            (".bashrc", "sh"),
            (".zshrc", "sh"),
            (".env", "ini"),
            (".editorconfig", "ini"),
        ] {
            assert_eq!(
                language_for(Path::new(name)).as_deref(),
                Some(want),
                "{name}"
            );
        }
    }

    #[test]
    fn language_for_unknown_stays_none() {
        assert_eq!(language_for(Path::new("a.txt")), None);
        assert_eq!(language_for(Path::new("README")), None);
        assert_eq!(language_for(Path::new("noext.bin2")), None);
    }

    #[test]
    fn previews_json_pretty_printed() {
        let dir = TempDir::new("json");
        let path = dir.write("data.json", br#"{"a":1,"b":[true,false]}"#);
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Json);
        assert!(preview.body.contains("\n  \"a\": 1"));
    }

    #[test]
    fn invalid_json_falls_back_to_text() {
        let dir = TempDir::new("badjson");
        let path = dir.write("data.json", b"{not json");
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Text);
    }

    #[test]
    fn previews_binary_as_hexdump() {
        let dir = TempDir::new("binary");
        let path = dir.write("blob.bin", &[0, 1, 2, 0xff, b'A']);
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Binary);
        assert!(preview.body.starts_with("00000000  00 01 02 ff 41"));
        assert!(preview.body.contains("|.....A|") || preview.body.contains("|....A|"));
    }

    /// Creates a minimal valid PDF-1.4 that displays 'Hello PDF' — without
    /// external tools like reportlab. The bytes are handwritten, but
    /// poppler renders them flawlessly. Used by the PDF tests.
    fn make_minimal_pdf() -> Vec<u8> {
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
            {
                let content = b"BT /F1 24 Tf 100 700 Td (Hello PDF) Tj ET";
                let mut o = b"<< /Length ".to_vec();
                o.extend_from_slice(content.len().to_string().as_bytes());
                o.extend_from_slice(b" >>\nstream\n");
                o.extend_from_slice(content);
                o.extend_from_slice(b"\nendstream");
                o
            },
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        ];
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");
        let mut offsets = vec![];
        for (i, obj) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(obj);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_pos = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets {
            out.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
                objs.len() + 1,
                xref_pos
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn previews_pdf_first_page_as_image() {
        // Skip deterministically if pdftoppm is missing (e.g. Lynxbox without
        // poppler-utils). This is not faulty crate behavior.
        if std::process::Command::new("pdftoppm")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("pdftoppm missing — skipping PDF test");
            return;
        }
        let dir = TempDir::new("pdf");
        let path = dir.write("hello.pdf", &make_minimal_pdf());
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Image,
            "subtitle: {}",
            preview.subtitle
        );
        let image = preview.image.expect("image payload");
        assert!(image.width > 0 && image.height > 0);
        assert!(!image.pixels.is_empty());
        assert!(preview.subtitle.contains("pdf"));
        assert!(preview.subtitle.contains("page 1"));
        // pdfinfo ships with pdftoppm (poppler-utils); when present the
        // subtitle carries the page count — the minimal PDF has 1 page.
        if std::process::Command::new("pdfinfo")
            .arg("-v")
            .output()
            .is_ok()
        {
            assert!(
                preview.subtitle.contains("page 1 of 1"),
                "subtitle: {}",
                preview.subtitle
            );
        }
    }

    #[test]
    fn pdfinfo_output_parses_pages() {
        // The stable poppler format, embedded among other lines.
        let out = "Title:\t\t\tuntitled\nPage size:\t\t595.276 x 841.89 pts (A4)\nPages:\t\t\t120\nProducer:\t\tReportLab\n";
        assert_eq!(parse_pdfinfo_pages(out), Some(120));
        // No Pages line (unparseable document).
        assert_eq!(parse_pdfinfo_pages("Title:\t\t\tnone\n"), None);
        // Unparseable value.
        assert_eq!(parse_pdfinfo_pages("Pages:\t\t\tlots\n"), None);
        // Empty output.
        assert_eq!(parse_pdfinfo_pages(""), None);
        // Zero is a parseable value (degenerate document).
        assert_eq!(parse_pdfinfo_pages("Pages:\t\t\t0\n"), Some(0));
    }

    #[test]
    fn previews_pdf_with_page_count_from_fixture() {
        // Both poppler tools are needed (pdftoppm renders, pdfinfo
        // counts) — soft-skip when the package is missing.
        if std::process::Command::new("pdftoppm")
            .arg("-v")
            .output()
            .is_err()
            || std::process::Command::new("pdfinfo")
                .arg("-v")
                .output()
                .is_err()
        {
            eprintln!("poppler-utils missing — skipping PDF page-count test");
            return;
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../spikes/preview-backend/fixtures/generated/document-120p.pdf");
        if !path.exists() {
            eprintln!("fixture missing — skipping PDF page-count test");
            return;
        }
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Image,
            "subtitle: {}",
            preview.subtitle
        );
        assert!(
            preview.subtitle.contains("page 1 of 120"),
            "subtitle: {}",
            preview.subtitle
        );
        assert_eq!(
            preview.pdf,
            Some(PdfPage {
                page: 1,
                pages: Some(120)
            })
        );

        // Page seek: a later page renders and reports its position …
        let limits = PreviewLimits::default();
        let seventh = preview_path_page(&path, false, &limits, false, 7);
        assert_eq!(seventh.mode, PreviewMode::Image);
        assert!(
            seventh.subtitle.contains("page 7 of 120"),
            "subtitle: {}",
            seventh.subtitle
        );
        assert_eq!(seventh.pdf.map(|p| p.page), Some(7));
        // … and a page past the end is clamped to the last one
        // instead of failing into the binary fallback.
        let past = preview_path_page(&path, false, &limits, false, 999);
        assert_eq!(past.mode, PreviewMode::Image);
        assert_eq!(past.pdf.map(|p| p.page), Some(120));
        // Page 0 is not a page: clamped to the first.
        let zero = preview_path_page(&path, false, &limits, false, 0);
        assert_eq!(zero.pdf.map(|p| p.page), Some(1));
    }

    #[test]
    fn pdf_page_is_clamped_to_the_document() {
        assert_eq!(resolve_pdf_page(1, Some(120)), 1);
        assert_eq!(resolve_pdf_page(7, Some(120)), 7);
        assert_eq!(resolve_pdf_page(121, Some(120)), 120);
        assert_eq!(resolve_pdf_page(0, Some(120)), 1);
        // A zero-page report still renders "page 1" (pdftoppm decides).
        assert_eq!(resolve_pdf_page(3, Some(0)), 1);
        // Unknown page count: only the first page is safe.
        assert_eq!(resolve_pdf_page(5, None), 1);
    }

    #[test]
    fn non_pdf_does_not_take_pdf_path() {
        let dir = TempDir::new("notpdf");
        let path = dir.write("plain.txt", b"just text\n");
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Text);
        assert!(preview.body.contains("just text"));
    }

    #[test]
    fn corrupted_pdf_falls_back_to_binary() {
        if std::process::Command::new("pdftoppm")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("pdftoppm missing — skipping PDF broken test");
            return;
        }
        let dir = TempDir::new("brokenpdf");
        // Magic bytes match, but the rest is garbage → pdftoppm fails.
        let mut bytes = b"%PDF-1.4\n".to_vec();
        bytes.extend_from_slice(&[0u8, 0xff, 0xfe, 0xfd, 0x00, 0x01, 0x02, 0x03]);
        let path = dir.write("broken.pdf", &bytes);
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        // Must NOT crash or return "empty" — should end up in the
        // binary fallback, because a broken PDF contains binary data.
        assert_ne!(preview.mode, PreviewMode::Image);
    }

    /// CRC-32 (IEEE) as required by the gzip and zip containers.
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in data {
            crc ^= byte as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }

    /// A gzip member holding `data` as a single (chunked) stored deflate
    /// block — hand-rolled so the tests need no external tools.
    fn gzip_compress(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0x03];
        for chunk in data.chunks(0xffff) {
            out.push(0x01); // BFINAL=1, BTYPE=00 (stored)
            let len = chunk.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(len ^ 0xffff).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        out.extend_from_slice(&adler32(data).to_le_bytes());
        out.extend_from_slice(&crc32(data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }

    /// A zip archive with all entries stored (uncompressed).
    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let u16 = |value: u16| value.to_le_bytes();
        let u32 = |value: u32| value.to_le_bytes();
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let crc = crc32(data);
            let offset = out.len() as u32;
            let size = data.len() as u32;
            // Local file header.
            out.extend_from_slice(&u32(0x04034b50));
            out.extend_from_slice(&u16(20)); // version needed
            out.extend_from_slice(&u16(0)); // flags
            out.extend_from_slice(&u16(0)); // method: stored
            out.extend_from_slice(&u16(0)); // mod time
            out.extend_from_slice(&u16(0)); // mod date
            out.extend_from_slice(&u32(crc));
            out.extend_from_slice(&u32(size));
            out.extend_from_slice(&u32(size));
            out.extend_from_slice(&u16(name.len() as u16));
            out.extend_from_slice(&u16(0)); // extra length
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            // Central directory header.
            central.extend_from_slice(&u32(0x02014b50));
            central.extend_from_slice(&u16(20)); // version made by
            central.extend_from_slice(&u16(20)); // version needed
            central.extend_from_slice(&u16(0)); // flags
            central.extend_from_slice(&u16(0)); // method
            central.extend_from_slice(&u16(0)); // mod time
            central.extend_from_slice(&u16(0)); // mod date
            central.extend_from_slice(&u32(crc));
            central.extend_from_slice(&u32(size));
            central.extend_from_slice(&u32(size));
            central.extend_from_slice(&u16(name.len() as u16));
            central.extend_from_slice(&u16(0)); // extra length
            central.extend_from_slice(&u16(0)); // comment length
            central.extend_from_slice(&u16(0)); // disk number start
            central.extend_from_slice(&u16(0)); // internal attributes
            central.extend_from_slice(&u32(0)); // external attributes
            central.extend_from_slice(&u32(offset));
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        out.extend_from_slice(&central);
        // End of central directory.
        out.extend_from_slice(&u32(0x06054b50));
        out.extend_from_slice(&u16(0)); // disk number
        out.extend_from_slice(&u16(0)); // disk with central directory
        out.extend_from_slice(&u16(entries.len() as u16));
        out.extend_from_slice(&u16(entries.len() as u16));
        out.extend_from_slice(&u32(central.len() as u32));
        out.extend_from_slice(&u32(cd_offset));
        out.extend_from_slice(&u16(0)); // comment length
        out
    }

    #[test]
    fn previews_zip_as_entry_list() {
        let dir = TempDir::new("zip");
        let path = dir.write(
            "stuff.zip",
            &make_zip(&[("a.txt", b"hello"), ("sub/", b"")]),
        );
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Archive,
            "subtitle: {}",
            preview.subtitle
        );
        assert!(!preview.truncated);
        assert!(preview.body.contains("a.txt"), "body: {}", preview.body);
        assert!(preview.body.contains("sub/"), "body: {}", preview.body);
        assert!(
            preview.subtitle.contains("2 entries"),
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn zip_with_a_non_ascii_name_still_lists() {
        // No UTF-8 flag + a non-ASCII name (common for Windows zips) must
        // still list. (Suspected to raise ARCHIVE_WARN in a C locale; it
        // does not on libarchive 3.7 — kept as a regression guard.)
        let dir = TempDir::new("zipwarn");
        let path = dir.write(
            "umlaut.zip",
            &make_zip(&[("Ärger.txt", b"x"), ("plain.txt", b"y")]),
        );
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Archive,
            "subtitle: {}",
            preview.subtitle
        );
        assert!(preview.body.contains("plain.txt"), "body: {}", preview.body);
        assert!(
            preview.subtitle.contains("2 entries"),
            "{}",
            preview.subtitle
        );
    }

    /// A tar wrapped in a hand-rolled gzip member.
    fn make_tar(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        fn octal(dst: &mut [u8], value: u64) {
            let digits = format!("{:07o}", value);
            for (i, ch) in digits.bytes().enumerate() {
                dst[i] = ch;
            }
            dst[7] = 0;
        }
        let mut out = Vec::new();
        for (name, content, is_dir) in entries {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            octal(&mut header[100..108], if *is_dir { 0o755 } else { 0o644 });
            octal(
                &mut header[124..136],
                if *is_dir { 0 } else { content.len() as u64 },
            );
            header[156] = if *is_dir { b'5' } else { b'0' };
            header[257..263].copy_from_slice(b"ustar\0");
            header[263..265].copy_from_slice(b"00");
            header[148..156].fill(b' ');
            let sum = header.iter().fold(0u32, |acc, b| acc + *b as u32);
            header[148..156].copy_from_slice(format!("{:06o}\0 ", sum).as_bytes());
            out.extend_from_slice(&header);
            if !is_dir {
                out.extend_from_slice(content);
                out.extend(std::iter::repeat_n(
                    0u8,
                    (512 - (content.len() % 512)) % 512,
                ));
            }
        }
        out.extend_from_slice(&[0u8; 1024]);
        out
    }

    #[test]
    fn previews_compressed_tar_as_entry_list() {
        let dir = TempDir::new("targz");
        let tar = make_tar(&[("notes.md", b"# hi", false)]);
        let path = dir.write("backup.tar.gz", &gzip_compress(&tar));
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Archive,
            "subtitle: {}",
            preview.subtitle
        );
        assert!(preview.body.contains("notes.md"), "body: {}", preview.body);
    }

    #[test]
    fn archive_entry_limit_truncates() {
        let dir = TempDir::new("archivelimit");
        let tar = make_tar(&[
            ("one", b"x", false),
            ("two", b"y", false),
            ("three", b"z", false),
        ]);
        let path = dir.write("many.tar", &tar);
        let limits = PreviewLimits {
            max_archive_entries: 2,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert_eq!(preview.mode, PreviewMode::Archive);
        assert!(preview.truncated);
        assert!(preview.body.contains("one"));
        assert!(preview.body.contains("two"));
        assert!(!preview.body.contains("three"));
        // Look the cap note up via the translator (with the real limit)
        // instead of comparing against a literal; `t0` would render the key
        // itself.
        assert!(
            preview
                .body
                .contains(t("y-preview-archive-capped", &[("n", Value::num(2))]).as_str())
        );
    }

    #[test]
    fn corrupt_archive_falls_back_to_binary() {
        let dir = TempDir::new("badarchive");
        let path = dir.write("broken.zip", b"PK\x03\x04garbage-not-really-zip");
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        // Misnamed or broken archives must not show an empty preview;
        // the existing hex fallback applies.
        assert_ne!(preview.mode, PreviewMode::Archive);
        assert_ne!(preview.mode, PreviewMode::Empty);
    }

    #[test]
    fn plain_compression_is_not_a_collection() {
        // A bare .gz wraps a single file, not a set of entries.
        let dir = TempDir::new("gz");
        let path = dir.write("notes.txt.gz", &gzip_compress(b"just a file\n"));
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_ne!(preview.mode, PreviewMode::Archive);
    }

    #[test]
    fn oversized_archive_falls_back_to_binary() {
        let dir = TempDir::new("archivebig");
        let path = dir.write("big.zip", &make_zip(&[("a", b"b")]));
        let limits = PreviewLimits {
            max_archive_bytes: 4,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert_ne!(preview.mode, PreviewMode::Archive);
    }

    #[test]
    fn previews_directory_and_respects_hidden() {
        let dir = TempDir::new("dir");
        fs::create_dir(dir.0.join("sub")).unwrap();
        dir.write("file.txt", b"hello");
        dir.write(".secret", b"x");

        let preview = preview_path(&dir.0, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Directory);
        assert!(preview.body.contains("sub/"));
        assert!(preview.body.contains("file.txt"));
        assert!(!preview.body.contains(".secret"));

        let preview = preview_path(&dir.0, true, &PreviewLimits::default(), false);
        assert!(preview.body.contains(".secret"));
    }

    #[test]
    fn directory_preview_capped_read_flags_truncation() {
        let dir = TempDir::new("dircap");
        for i in 0..10 {
            dir.write(&format!("f{i:02}.txt"), b"x");
        }
        let limits = PreviewLimits {
            max_directory_entries: 3,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&dir.0, false, &limits, false);
        assert_eq!(preview.mode, PreviewMode::Directory);
        assert!(preview.truncated);
        // After the capped read the exact total is unknown: the
        // subtitle shows `cap+`, and the body gets the capped note.
        assert_eq!(
            preview.subtitle,
            t("y-preview-directory-capped", &[("n", Value::num(3))])
        );
        let lines: Vec<&str> = preview.body.lines().collect();
        assert_eq!(lines.len(), 4); // 3 entries + capped note
        assert!(lines[3].contains("capped"));
    }

    #[test]
    fn directory_preview_below_cap_keeps_exact_count() {
        let dir = TempDir::new("dirsmall");
        dir.write("a.txt", b"x");
        dir.write("b.txt", b"x");

        let preview = preview_path(&dir.0, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Directory);
        assert!(!preview.truncated);
        assert_eq!(
            preview.subtitle,
            t("y-preview-directory", &[("n", Value::num(2))])
        );
    }

    #[test]
    fn empty_file_is_reported() {
        let dir = TempDir::new("empty");
        let path = dir.write("empty", b"");
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Empty);
        assert_eq!(preview.body, "(empty file)");
    }

    #[test]
    fn text_limit_truncates() {
        let dir = TempDir::new("limit");
        let path = dir.write("big.txt", b"0123456789");
        let limits = PreviewLimits {
            max_text_bytes: 4,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert!(preview.truncated);
        assert_eq!(preview.body, "0123");
        assert!(preview.subtitle.contains("truncated"));
    }

    fn write_png(dir: &TempDir, name: &str, width: i32, height: i32) -> std::path::PathBuf {
        let mut data = vec![0x7fu8; (width * height * 4) as usize];
        for (index, byte) in data.iter_mut().enumerate() {
            if index % 4 == 3 {
                *byte = 0xff;
            }
        }
        let pixbuf = gdk_pixbuf::Pixbuf::from_mut_slice(
            data,
            gdk_pixbuf::Colorspace::Rgb,
            true,
            8,
            width,
            height,
            width * 4,
        );
        let path = dir.0.join(name);
        pixbuf.savev(&path, "png", &[]).expect("write png fixture");
        path
    }

    #[test]
    fn previews_png_as_image() {
        let dir = TempDir::new("image");
        let path = write_png(&dir, "pixel.png", 4, 3);
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Image);
        let image = preview.image.expect("image payload");
        assert_eq!((image.width, image.height), (4, 3));
        assert!(image.has_alpha);
        assert!(image.pixels.len() >= 4 * 3 * 4);
        assert!(preview.subtitle.contains("4×3"));
        assert!(preview.body.is_empty());
    }

    #[test]
    fn image_is_downscaled_to_dimension_budget() {
        let dir = TempDir::new("imagescale");
        let path = write_png(&dir, "wide.png", 100, 50);
        let limits = PreviewLimits {
            max_image_dimension: 20,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert_eq!(preview.mode, PreviewMode::Image);
        let image = preview.image.expect("image payload");
        assert!(image.width <= 20, "width = {}", image.width);
        assert!(image.height <= 20, "height = {}", image.height);
        assert!(image.width > 0 && image.height > 0);
    }

    #[test]
    fn invalid_image_falls_back_to_text() {
        let dir = TempDir::new("badimage");
        let path = dir.write("not-really.png", b"plain text\n");
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(preview.mode, PreviewMode::Text);
        assert_eq!(preview.body, "plain text\n");
    }

    #[test]
    fn image_size_limit_falls_back_to_binary_or_text() {
        let dir = TempDir::new("imagelimit");
        let path = write_png(&dir, "large.png", 8, 8);
        let limits = PreviewLimits {
            max_image_bytes: 8,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert_ne!(preview.mode, PreviewMode::Image);
    }

    /// Hermetic gzip stream (stored deflate block) — the same
    /// construction the `gzip_store` helper in `archive.rs` uses,
    /// verified against `gzip -t`/`gzip -dc`.
    fn gzip_store(data: &[u8]) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut table = [0u32; 256];
            for (i, slot) in table.iter_mut().enumerate() {
                let mut c = i as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xEDB8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
                *slot = c;
            }
            let mut c = u32::MAX;
            for &byte in data {
                c = table[((c ^ byte as u32) & 0xFF) as usize] ^ (c >> 8);
            }
            c ^ u32::MAX
        }
        let mut out = vec![0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0x03];
        out.push(1); // BFINAL=1, BTYPE=00 (stored)
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(data.len() as u16)).to_le_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(&crc32(data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }

    #[test]
    fn previews_gzipped_text_as_text() {
        let dir = TempDir::new("gztext");
        let path = dir.write("notes.log.gz", &gzip_store(b"2026-11-28 ERROR boom\n"));
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Text,
            "subtitle: {}",
            preview.subtitle
        );
        assert!(preview.body.contains("2026-11-28 ERROR boom"));
        // `log` has no language mapping, like the plain text branch:
        // language stays None, the subtitle says "text".
        assert!(preview.language.is_none());
        assert!(!preview.truncated);
        assert!(
            preview.subtitle.contains("text") && preview.subtitle.contains("gzip"),
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn previews_gzipped_markdown_with_inner_language() {
        let dir = TempDir::new("gzmd");
        let path = dir.write("README.md.gz", &gzip_store(b"# Title\n\ntext\n"));
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Text,
            "subtitle: {}",
            preview.subtitle
        );
        assert_eq!(
            preview.language.as_deref(),
            Some("markdown"),
            "language: {:?}",
            preview.language
        );
    }

    #[test]
    fn previews_gzipped_truncated_payload() {
        let dir = TempDir::new("gztrunc");
        let path = dir.write("big.log.gz", &gzip_store(&[b'a'; 500]));
        let limits = PreviewLimits {
            max_text_bytes: 100,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert_eq!(
            preview.mode,
            PreviewMode::Text,
            "subtitle: {}",
            preview.subtitle
        );
        assert!(preview.truncated);
        assert_eq!(preview.body.len(), 100);
        assert!(
            preview.subtitle.contains("truncated"),
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn gzipped_binary_falls_back_to_hexdump() {
        let dir = TempDir::new("gzbinary");
        let path = dir.write("blob.bin.gz", &gzip_store(&[0, 1, 2, 0xff, b'A']));
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Binary,
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn corrupt_gzip_falls_back_to_hexdump() {
        let dir = TempDir::new("gzcorrupt");
        let path = dir.write(
            "broken.gz",
            &[0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0x03, 0xff, 0, 0, 0],
        );
        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Binary,
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn oversized_compressed_file_falls_back_to_binary() {
        let dir = TempDir::new("gzcapped");
        let path = dir.write("big.gz", &gzip_store(b"whatever\n"));
        let limits = PreviewLimits {
            max_compressed_bytes: 5, // smaller than the compressed file
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert_eq!(
            preview.mode,
            PreviewMode::Binary,
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn previews_zst_text_when_tool_present() {
        // The zstd fixture needs the CLI (no hermetic zstd frame is
        // maintained here), so the test soft-skips when the tool is
        // missing — same pattern as poppler and GStreamer.
        if std::process::Command::new("zstd")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("zstd CLI missing — skipping zstd preview test");
            return;
        }
        let dir = TempDir::new("zst");
        let raw = dir.write("notes.log", b"zstd line one\nzstd line two\n");
        let packed = raw.with_extension("log.zst");
        let status = std::process::Command::new("zstd")
            .arg("-q")
            .arg("-f")
            .arg("-o")
            .arg(&packed)
            .arg(&raw)
            .status()
            .expect("zstd failed to start");
        assert!(status.success(), "zstd CLI failed");
        let preview = preview_path(&packed, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Text,
            "subtitle: {}",
            preview.subtitle
        );
        assert!(preview.body.contains("zstd line one"));
        assert!(
            preview.subtitle.contains("zst"),
            "subtitle: {}",
            preview.subtitle
        );
    }
}
