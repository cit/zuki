//! Preview-Provider ohne GTK.
//!
//! Die Funktion [`preview_path`] macht synchrones I/O und läuft deshalb in der
//! Preview-Lane des Schedulers. Sie liefert fertig gerenderten Text oder
//! RGBA-Pixel, die die UI nur noch in ein Widget setzt. PDF, Archive und Video
//! folgen in M2 (siehe ADR-0002).

use std::fs;
use std::io::Read;
use std::path::Path;

use gdk_pixbuf::prelude::*;
use yzg_fs::{EntryKind, ListingOptions, format_size, read_directory};

/// Obergrenzen aus ADR-0002. Bytes beziehen sich auf gelesene Dateiinhalte.
#[derive(Clone, Debug)]
pub struct PreviewLimits {
    pub max_text_bytes: usize,
    pub max_json_bytes: usize,
    pub max_binary_bytes: usize,
    pub max_directory_entries: usize,
    pub max_image_bytes: usize,
    /// Längste Kante des dekodierten Bildes in Pixeln.
    pub max_image_dimension: i32,
    /// Pixel-Budget des dekodierten Bildes.
    pub max_image_pixels: u64,
}

impl Default for PreviewLimits {
    fn default() -> Self {
        Self {
            max_text_bytes: 16 * 1024 * 1024,
            max_json_bytes: 8 * 1024 * 1024,
            max_binary_bytes: 4 * 1024,
            max_directory_entries: 500,
            max_image_bytes: 64 * 1024 * 1024,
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
    Binary,
    Image,
    Empty,
    Error,
}

/// Dekodiertes Bild in 8-Bit-RGB bzw. -RGBA, zeilenweise wie `rowstride`.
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
}

impl Preview {
    pub fn error(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            mode: PreviewMode::Error,
            title: title.into(),
            subtitle: "error".into(),
            body: message.into(),
            image: None,
            truncated: false,
            language: None,
        }
    }
}

/// Erzeugt eine Vorschau für `path`.
pub fn preview_path(path: &Path, show_hidden: bool, limits: &PreviewLimits) -> Preview {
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
            subtitle: "not a regular file".into(),
            body: String::new(),
            image: None,
            truncated: false,
            language: None,
        };
    }
    if metadata.len() == 0 {
        return Preview {
            mode: PreviewMode::Empty,
            title,
            subtitle: "0 B".into(),
            body: "(empty file)".into(),
            image: None,
            truncated: false,
            language: None,
        };
    }

    if let Some(preview) = image_preview(path, &title, &metadata, limits) {
        return preview;
    }
    // PDF via pdftoppm (uebernommen von yazi pdf.lua). Erste Seite wird als
    // JPEG gerendert und wie ein Inline-Bild angezeigt. MUSS VOR dem Text-/
    // Binary-Zweig kommen, weil einfache text-lastige PDFs sonst als
    // Plain-Text durchrutschen (der NULL-Byte-Check faengt nur „echte"
    // binaere PDFs). Wenn pdftoppm fehlt oder das Rendern fehlschlaegt,
    // fallen wir hinten in den Binary-/Text-Fallback zurueck.
    if let Some(preview) = pdf_preview(path, &title, &metadata, limits) {
        return preview;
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
            subtitle: format!("JSON · {}", format_size(metadata.len())),
            body: pretty,
            image: None,
            truncated,
            language: Some("json".into()),
        };
    }

    let language = language_for(path);
    Preview {
        mode: PreviewMode::Text,
        title,
        subtitle: format!(
            "{}{} · {}",
            language.as_deref().unwrap_or("text"),
            if truncated { " · truncated" } else { "" },
            format_size(metadata.len())
        ),
        body: text.into_owned(),
        image: None,
        truncated,
        language,
    }
}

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
    match read_directory(path, &options) {
        Ok(entries) => {
            let total = entries.len();
            let mut body = String::new();
            for entry in entries.iter().take(limits.max_directory_entries) {
                let marker = if entry.kind.is_dir() { "/" } else { "" };
                let detail = match entry.kind {
                    EntryKind::Directory => String::new(),
                    _ => format!("  {}", format_size(entry.size)),
                };
                body.push_str(&format!("{}{marker}{detail}\n", entry.name));
            }
            let truncated = total > limits.max_directory_entries;
            if truncated {
                body.push_str(&format!(
                    "… {} more entries\n",
                    total - limits.max_directory_entries
                ));
            }
            Preview {
                mode: PreviewMode::Directory,
                title,
                subtitle: format!("directory · {total} entries"),
                body,
                image: None,
                truncated,
                language: None,
            }
        }
        Err(error) => Preview::error(title, error.to_string()),
    }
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
        subtitle: format!("binary · {}", format_size(metadata.len())),
        body,
        image: None,
        truncated: metadata.len() > limits.max_binary_bytes as u64,
        language: None,
    }
}

/// Versucht, `path` als Bild zu dekodieren. Gibt `None` zurück, wenn die Datei
/// kein Bild ist oder nicht im Budget liegt; dann greift die Text-/Binärlogik.
/// PDF-Preview: erste Seite via `pdftoppm` (das Tool, das auch yazi's
/// `pdf.lua` nutzt) zu JPEG rendern und wie ein Inline-Bild zeigen.
///
/// Rückgabe:
/// - `Some(Preview)` mit PreviewMode::Image für erfolgreiches Rendern.
/// - `None` bei nicht-PDF (Extension/Magic-Bytes passen nicht), fehlendem
///   Tool oder Render-Fehler — Caller fällt dann in den bestehenden
///   Binary-/Text-Fallback zurück.
///
/// WICHTIG: size-Cap am Eingang (so wie image_preview) — sehr grosse PDFs
/// wuerden sonst lange Render-Zeiten verursachen. In yazi wuerde das im
/// Preloader async laufen; bei uns ist der Aufruf synchron im Preview-
/// Thread, daher Timeout + Cap.
fn pdf_preview(
    path: &Path,
    title: &str,
    metadata: &fs::Metadata,
    limits: &PreviewLimits,
) -> Option<Preview> {
    use std::process::{Command, Stdio};

    // 1) Schnelle Ausschluesse: Extension und Magic Bytes.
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
    // 2) Input-Size-Cap: PDFs groesser als image-budget rendern wir nicht,
    //    weil pdftoppm sonst spuerbar laesst. (yazi rendert trotzdem, aber
    //    dort async im Plugin-Thread — wir duerfen nicht blockieren.)
    if metadata.len() > limits.max_image_bytes as u64 {
        return None;
    }

    // 3) pdftoppm schreibt leider nur Dateien, nicht stdout (poppler-
    //    Konvention). Wir nutzen ein pro-Aufruf einzigartiges Tempfile im
    //    /tmp (atomic counter + path-hash). Cleanup nach dem Einlesen.
    use std::sync::atomic::{AtomicU64, Ordering};
    static PDF_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp_dir = std::env::temp_dir().join(format!(
        "yzg-pdfpreview-{}-{}",
        std::process::id(),
        PDF_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    if std::fs::create_dir_all(&tmp_dir).is_err() {
        return None;
    }
    let tmp_prefix = tmp_dir.join("render");
    let tmp_prefix_str = tmp_prefix.to_str()?.to_string();

    let mut child = Command::new("pdftoppm")
        .args([
            "-f",
            "1",
            "-l",
            "1",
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

    // Timeout: wir wollen nie >3 s blockieren. pdftoppm auf kleiner
    // ersten Seite ist normalerweise <100 ms.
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
                break None;
            }
        }
    };
    if !matches!(status, Some(s) if s.success()) {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return None;
    }

    // 4) JPEG einlesen, dann Tempdir sofort aufräumen (wir halten die
    //    Daten im Speicher als Preview-Image-Payload).
    let jpeg_path = tmp_prefix.with_extension("jpg");
    let jpeg_buf = std::fs::read(&jpeg_path).ok();
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let jpeg_buf = jpeg_buf?;

    if jpeg_buf.is_empty() || jpeg_buf.len() > limits.max_image_bytes {
        return None;
    }

    // 4) JPEG dekodieren — denselben pixbuf-Weg wie image_preview.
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
    Some(Preview {
        mode: PreviewMode::Image,
        title: title.to_string(),
        subtitle: format!(
            "pdf · seite 1 · {}×{} · {}",
            width,
            height,
            format_size(metadata.len())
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
    })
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
        subtitle: format!(
            "{format} · {width}×{height} · {}",
            format_size(metadata.len())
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
    })
}

/// Skaliert `width`×`height` so, dass beide Budgets eingehalten werden.
fn target_dimensions(width: i32, height: i32, max_dimension: i32, max_pixels: u64) -> (i32, i32) {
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
        || header.get(4..8) == Some(b"ftyp")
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

fn language_for(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let language = match extension.as_str() {
        "rs" => "rust",
        "toml" => "toml",
        "md" | "markdown" => "markdown",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "shell",
        "py" => "python",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" | "tsx" => "typescript",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "go" => "go",
        "html" | "htm" => "html",
        "css" => "css",
        "lua" => "lua",
        "nix" => "nix",
        _ => return None,
    };
    Some(language.to_string())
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
                "yzg-preview-{label}-{}-{stamp}",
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
        let preview = preview_path(&path, false, &PreviewLimits::default());
        assert_eq!(preview.mode, PreviewMode::Text);
        assert_eq!(preview.language.as_deref(), Some("rust"));
        assert_eq!(preview.body, "fn main() {}\n");
        assert!(!preview.truncated);
    }

    #[test]
    fn previews_json_pretty_printed() {
        let dir = TempDir::new("json");
        let path = dir.write("data.json", br#"{"a":1,"b":[true,false]}"#);
        let preview = preview_path(&path, false, &PreviewLimits::default());
        assert_eq!(preview.mode, PreviewMode::Json);
        assert!(preview.body.contains("\n  \"a\": 1"));
    }

    #[test]
    fn invalid_json_falls_back_to_text() {
        let dir = TempDir::new("badjson");
        let path = dir.write("data.json", b"{not json");
        let preview = preview_path(&path, false, &PreviewLimits::default());
        assert_eq!(preview.mode, PreviewMode::Text);
    }

    #[test]
    fn previews_binary_as_hexdump() {
        let dir = TempDir::new("binary");
        let path = dir.write("blob.bin", &[0, 1, 2, 0xff, b'A']);
        let preview = preview_path(&path, false, &PreviewLimits::default());
        assert_eq!(preview.mode, PreviewMode::Binary);
        assert!(preview.body.starts_with("00000000  00 01 02 ff 41"));
        assert!(preview.body.contains("|.....A|") || preview.body.contains("|....A|"));
    }

    /// Erzeugt eine minimal gueltige PDF-1.4, die 'Hello PDF' zeigt — ohne
    /// externe Tools wie reportlab. Die Bytes sind handgeschrieben, aber
    /// poppler rendert sie einwandfrei. Wird von den PDF-Tests benutzt.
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
        // Skip stillstandsfest, falls pdftoppm fehlt (z. B. Lynchbox ohne
        // poppler-utils). Das ist kein fehlerhaftes Crate-Verhalten.
        if std::process::Command::new("pdftoppm")
            .arg("-v")
            .output()
            .is_err()
        {
            eprintln!("pdftoppm fehlt — ueberspringe PDF-Test");
            return;
        }
        let dir = TempDir::new("pdf");
        let path = dir.write("hello.pdf", &make_minimal_pdf());
        let preview = preview_path(&path, false, &PreviewLimits::default());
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
        assert!(preview.subtitle.contains("seite 1"));
    }

    #[test]
    fn non_pdf_does_not_take_pdf_path() {
        let dir = TempDir::new("notpdf");
        let path = dir.write("plain.txt", b"just text\n");
        let preview = preview_path(&path, false, &PreviewLimits::default());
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
            eprintln!("pdftoppm fehlt — ueberspringe PDF-Broken-Test");
            return;
        }
        let dir = TempDir::new("brokenpdf");
        // Magic-Bytes stimmen, aber Rest ist Muell → pdftoppm schlaegt fehl.
        let mut bytes = b"%PDF-1.4\n".to_vec();
        bytes.extend_from_slice(&[0u8, 0xff, 0xfe, 0xfd, 0x00, 0x01, 0x02, 0x03]);
        let path = dir.write("broken.pdf", &bytes);
        let preview = preview_path(&path, false, &PreviewLimits::default());
        // Darf NICHT abstürzen oder „leer" zurückliefern — sollte in den
        // binaeren Fallback geraten, weil kaputt-PDF binäre Daten enthält.
        assert_ne!(preview.mode, PreviewMode::Image);
    }

    #[test]
    fn previews_directory_and_respects_hidden() {
        let dir = TempDir::new("dir");
        fs::create_dir(dir.0.join("sub")).unwrap();
        dir.write("file.txt", b"hello");
        dir.write(".secret", b"x");

        let preview = preview_path(&dir.0, false, &PreviewLimits::default());
        assert_eq!(preview.mode, PreviewMode::Directory);
        assert!(preview.body.contains("sub/"));
        assert!(preview.body.contains("file.txt"));
        assert!(!preview.body.contains(".secret"));

        let preview = preview_path(&dir.0, true, &PreviewLimits::default());
        assert!(preview.body.contains(".secret"));
    }

    #[test]
    fn empty_file_is_reported() {
        let dir = TempDir::new("empty");
        let path = dir.write("empty", b"");
        let preview = preview_path(&path, false, &PreviewLimits::default());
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
        let preview = preview_path(&path, false, &limits);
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
        let preview = preview_path(&path, false, &PreviewLimits::default());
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
        let preview = preview_path(&path, false, &limits);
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
        let preview = preview_path(&path, false, &PreviewLimits::default());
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
        let preview = preview_path(&path, false, &limits);
        assert_ne!(preview.mode, PreviewMode::Image);
    }
}
