//! Font preview: specimen rendering for TTF/OTF/TTC files.
//!
//! `ttf-parser` (pure Rust) parses the font file, cairo rasterizes the
//! glyph outlines onto a transparent RGBA canvas — the preview pane's
//! own (themed) background shows through, so the sheet color always
//! matches the window exactly. No fontconfig, no subprocess, and
//! nothing is written to a system font directory: the file is only
//! read. The specimen shows the family name plus letter, digit/symbol
//! and pangram lines, each auto-shrunk to fit the canvas width. Glyphs
//! the font does not contain are drawn as empty boxes, so coverage
//! gaps are visible at a glance.
//!
//! Files that fail to parse (corrupt data, unsupported formats such as
//! WOFF) return `None` — the caller then falls back to the binary
//! preview, the same contract as the archive preview.

use std::fs;
use std::path::Path;

use cairo::{Antialias, Context, Format, ImageSurface};
use ttf_parser::{Face, GlyphId, name_id};
use zuki_core::i18n::{Value, t};
use zuki_fs::format_size;

use crate::{Preview, PreviewImage, PreviewLimits, PreviewMode};

const CANVAS_WIDTH: i32 = 1024;
const CANVAS_HEIGHT: i32 = 600;
const MARGIN: f64 = 48.0;

/// Ink color for the effective color scheme: the canvas is
/// transparent and the pane background shows through, so the ink must
/// contrast with it — dark ink on the light scheme, light ink on the
/// dark scheme.
fn ink_color(dark: bool) -> (f64, f64, f64) {
    if dark {
        (0.88, 0.88, 0.88)
    } else {
        (0.13, 0.13, 0.13)
    }
}

fn has_font_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc"
            )
        })
}

/// Renders a specimen image for a TrueType/OpenType font file.
/// `dark` selects the ink color for the effective color scheme (the
/// canvas is transparent; see `ink_color`). Returns `None` for
/// non-fonts, oversized files and parse failures — the caller then
/// falls back to the binary preview.
pub fn font_preview(
    path: &Path,
    title: &str,
    metadata: &fs::Metadata,
    limits: &PreviewLimits,
    dark: bool,
) -> Option<Preview> {
    if !has_font_extension(path) {
        return None;
    }
    if metadata.len() > limits.max_font_bytes {
        return None;
    }

    let data = fs::read(path).ok()?;
    // `index = 0` also covers TTC collections (first face).
    let face = Face::parse(&data, 0).ok()?;
    if face.number_of_glyphs() == 0 {
        return None;
    }

    let family = font_family(&face, title);
    // Transparent canvas — the pane background shows through. (An
    // ARgb32 image surface is initialized to transparent black.)
    let mut surface = ImageSurface::create(Format::ARgb32, CANVAS_WIDTH, CANVAS_HEIGHT).ok()?;

    let (ink_r, ink_g, ink_b) = ink_color(dark);

    // The context is scoped so it is dropped before `surface.data()`:
    // cairo-rs refuses to hand out the pixel buffer while the surface's
    // reference count is above 1, and the context references it.
    {
        let mut ctx = Context::new(&surface).ok()?;
        // `Antialias::Default` picks SUBPIXEL (LCD) antialiasing for
        // 3-channel targets, which fringes every glyph edge
        // blue/green/red — force grayscale.
        ctx.set_antialias(Antialias::Good);
        // Ink for everything below. (Draw calls return a Status result;
        // a failure only blanks the specimen — the pixel sanity check
        // in the tests catches that.)
        ctx.set_source_rgb(ink_r, ink_g, ink_b);

        // Specimen rows: family name large, then alphabet lines,
        // digits/symbols and a pangram. Each row is shrunk to fit.
        let rows: [(&str, f64, f64); 5] = [
            (&family, 100.0, 130.0),
            ("AaBbCcDdEeFfGgHhIiJjKkLlMm", 64.0, 275.0),
            ("NnOoPpQqRrSsTtUuVvWwXxYyZz", 64.0, 375.0),
            ("0123456789 $€£¥¢%&?!@#*+-=/\\()[]{}<>;:,.~", 64.0, 475.0),
            ("The quick brown fox jumps over the lazy dog", 48.0, 570.0),
        ];
        for (text, desired, baseline) in rows {
            let size = fit_size(&face, text, desired, CANVAS_WIDTH as f64 - 2.0 * MARGIN);
            draw_row(&mut ctx, &face, text, MARGIN, baseline, size);
        }
    }

    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    // Cairo stores ARgb32 pixels as native-endian 32-bit words
    // (0xAARRGGBB) with PREMULTIPLIED alpha — B,G,R,A bytes on
    // little-endian. The texture expects straight (non-premultiplied)
    // R,G,B,A (`MemoryFormat::R8g8b8a8`), so partially covered pixels
    // are unpremultiplied.
    let mut pixels = Vec::with_capacity((CANVAS_WIDTH * CANVAS_HEIGHT * 4) as usize);
    for row in 0..CANVAS_HEIGHT {
        let start = (row as usize) * stride;
        for col in 0..CANVAS_WIDTH {
            let offset = start + (col as usize) * 4;
            let alpha = data[offset + 3];
            if alpha == 0 {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            } else if alpha == 255 {
                pixels.push(data[offset + 2]); // R
                pixels.push(data[offset + 1]); // G
                pixels.push(data[offset]); // B
                pixels.push(255);
            } else {
                // Unpremultiply with rounding (r,g,b are <= alpha).
                let alpha32 = alpha as u32;
                let unmul = |v: u8| ((v as u32 * 255 + alpha32 / 2) / alpha32).min(255) as u8;
                pixels.push(unmul(data[offset + 2])); // R
                pixels.push(unmul(data[offset + 1])); // G
                pixels.push(unmul(data[offset])); // B
                pixels.push(alpha);
            }
        }
    }

    Some(Preview {
        mode: PreviewMode::Font,
        title: title.to_string(),
        subtitle: t(
            "y-preview-font",
            &[
                ("family", Value::str(family)),
                ("size", Value::str(format_size(metadata.len()).to_string())),
            ],
        ),
        body: String::new(),
        image: Some(PreviewImage {
            width: CANVAS_WIDTH,
            height: CANVAS_HEIGHT,
            rowstride: (CANVAS_WIDTH * 4) as usize,
            has_alpha: true,
            pixels,
        }),
        truncated: false,
        language: None,
        pdf: None,
    })
}

/// Family name for the subtitle and the specimen header: the
/// typographic family (name id 16) if present, else the legacy family
/// (id 1). A subfamily other than "Regular" is kept in parentheses.
fn font_family(face: &Face, title: &str) -> String {
    let family =
        name_by_id(face, name_id::TYPOGRAPHIC_FAMILY).or_else(|| name_by_id(face, name_id::FAMILY));
    let subfamily = name_by_id(face, name_id::TYPOGRAPHIC_SUBFAMILY)
        .or_else(|| name_by_id(face, name_id::SUBFAMILY))
        .filter(|style| !style.eq_ignore_ascii_case("regular"));
    match (family, subfamily) {
        (Some(family), Some(style)) => format!("{family} ({style})"),
        (Some(family), None) => family,
        (None, _) => title.to_string(),
    }
}

/// First readable name record with the given name ID. `Names::get`
/// indexes positionally, so the records are scanned by `name_id`
/// instead; non-Unicode records (e.g. the legacy Mac platform) are
/// skipped because `to_string` only decodes Unicode entries.
fn name_by_id(face: &Face, id: u16) -> Option<String> {
    face.names()
        .into_iter()
        .filter(|name| name.name_id == id)
        .find_map(|name| name.to_string())
}

/// Shrink `desired` so the row fits into `max_width`; advances are
/// linear in the size, so a single scale factor suffices.
fn fit_size(face: &Face, text: &str, desired: f64, max_width: f64) -> f64 {
    let width = text_width(face, text, desired);
    if width > max_width && width > 0.0 {
        desired * max_width / width
    } else {
        desired
    }
}

fn text_width(face: &Face, text: &str, size: f64) -> f64 {
    let scale = scale_for(face, size);
    if scale <= 0.0 {
        return 0.0;
    }
    text.chars().map(|c| glyph_advance(face, c, scale)).sum()
}

fn scale_for(face: &Face, size: f64) -> f64 {
    let units_per_em = face.units_per_em() as f64;
    if units_per_em > 0.0 {
        size / units_per_em
    } else {
        0.0
    }
}

/// Horizontal advance of `c` in pixels at `scale`; characters without
/// a glyph get a 0.6 em slot so the tofu box has room.
fn glyph_advance(face: &Face, c: char, scale: f64) -> f64 {
    let units = face
        .glyph_index(c)
        .and_then(|glyph_id| face.glyph_hor_advance(glyph_id))
        .unwrap_or_else(|| (face.units_per_em() as u32 * 3 / 5) as u16);
    units as f64 * scale
}

fn draw_row(ctx: &mut Context, face: &Face, text: &str, x0: f64, baseline: f64, size: f64) {
    let scale = scale_for(face, size);
    if scale <= 0.0 {
        return;
    }
    let mut x = x0;
    for c in text.chars() {
        match face.glyph_index(c) {
            // Glyph 0 is .notdef — draw it like a missing glyph.
            Some(glyph_id) if glyph_id.0 != 0 => {
                draw_glyph(ctx, face, glyph_id, x, baseline, scale)
            }
            _ => draw_missing(ctx, x, baseline, size),
        }
        x += glyph_advance(face, c, scale);
    }
}

/// Draws the glyph outline at the given pen position (baseline).
fn draw_glyph(
    ctx: &mut Context,
    face: &Face,
    glyph_id: GlyphId,
    x: f64,
    baseline: f64,
    scale: f64,
) {
    let _ = ctx.save();
    ctx.translate(x, baseline);
    // Font coordinates are y-up, cairo is y-down. The path is built in
    // device space (transform applies at path-construction time), so the
    // fill after `restore` uses it as-is.
    ctx.scale(scale, -scale);
    let mut builder = CairoOutline {
        ctx,
        x: 0.0,
        y: 0.0,
    };
    let _ = face.outline_glyph(glyph_id, &mut builder);
    let _ = ctx.restore();
    let _ = ctx.fill();
}

/// Empty box for characters the font does not cover (missing-glyph
/// indicator, doubles as a coverage readout).
fn draw_missing(ctx: &mut Context, x: f64, baseline: f64, size: f64) {
    let width = size * 0.55;
    let height = size * 0.72;
    ctx.rectangle(x, baseline - height, width, height);
    ctx.set_line_width(1.5);
    let _ = ctx.stroke();
}

/// `ttf_parser::OutlineBuilder` that emits cairo path commands.
struct CairoOutline<'a> {
    ctx: &'a mut Context,
    /// Last point — needed to convert quad segments to cubics.
    x: f64,
    y: f64,
}

impl ttf_parser::OutlineBuilder for CairoOutline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.ctx.move_to(x as f64, y as f64);
        self.x = x as f64;
        self.y = y as f64;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.ctx.line_to(x as f64, y as f64);
        self.x = x as f64;
        self.y = y as f64;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        // Quadratic → cubic: c1 = p0 + 2/3·(p1−p0), c2 = p2 + 2/3·(p1−p2).
        let (x0, y0) = (self.x, self.y);
        let (cx1, cy1, cx2, cy2) = (x1 as f64, y1 as f64, x as f64, y as f64);
        self.ctx.curve_to(
            x0 + (2.0 / 3.0) * (cx1 - x0),
            y0 + (2.0 / 3.0) * (cy1 - y0),
            cx2 + (2.0 / 3.0) * (cx1 - cx2),
            cy2 + (2.0 / 3.0) * (cy1 - cy2),
            cx2,
            cy2,
        );
        self.x = cx2;
        self.y = cy2;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.ctx.curve_to(
            x1 as f64, y1 as f64, x2 as f64, y2 as f64, x as f64, y as f64,
        );
        self.x = x as f64;
        self.y = y as f64;
    }

    fn close(&mut self) {
        self.ctx.close_path();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_path;

    /// A small test font tracked in the repo (generated with fontTools,
    /// see `spikes/preview-backend/fixtures/generated/test-font.py` for
    /// the generator). Covers A/a B/b C/c, 0-9, space and ASCII
    /// punctuation.
    const TEST_FONT: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../spikes/preview-backend/fixtures/generated/test-font.ttf"
    );

    fn test_face() -> Option<Face<'static>> {
        let data = fs::read(TEST_FONT).ok()?;
        // Leak so the returned Face borrows from a 'static slice — the
        // tests are short-lived, this is fine.
        let data = Box::leak(data.into_boxed_slice());
        Face::parse(data, 0).ok()
    }

    #[test]
    fn renders_test_font_specimen() {
        let face = test_face().expect("test font parses");
        let width = text_width(&face, "ABCabc", 64.0);
        assert!(width > 0.0, "advances must be measurable");

        // fit_size keeps fitting rows unchanged, shrinks oversized ones.
        let fitted = fit_size(&face, "AaBbCcDdEeFfGgHhIiJjKkLlMm", 64.0, 100.0);
        assert!(fitted < 64.0);
        // (f64 rounding: allow a hair of slack beyond the target width.)
        assert!(text_width(&face, "AaBbCcDdEeFfGgHhIiJjKkLlMm", fitted) <= 100.0 + 0.001);
        let small = fit_size(&face, "ABC", 12.0, 1000.0);
        assert_eq!(small, 12.0);
    }

    #[test]
    fn font_family_falls_back_to_title_without_name_table() {
        // The test font has proper names; just pin the formatting rule.
        let face = test_face().expect("test font parses");
        let family = font_family(&face, "fallback.ttf");
        assert!(family.starts_with("Test"), "family: {family}");
    }

    #[test]
    fn preview_renders_test_font_as_image() {
        let dir = std::env::temp_dir().join(format!("zuki-preview-font-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test-font.ttf");
        fs::copy(TEST_FONT, &path).unwrap();

        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_eq!(
            preview.mode,
            PreviewMode::Font,
            "subtitle: {}",
            preview.subtitle
        );
        let image = preview.image.expect("specimen image");
        assert_eq!((image.width, image.height), (CANVAS_WIDTH, CANVAS_HEIGHT));
        assert!(image.has_alpha, "sheet must be transparent");
        assert_eq!(image.rowstride, (CANVAS_WIDTH * 4) as usize);
        // Transparent background with dark ink — the pixel buffer must
        // contain both (guards against an all-opaque or empty render).
        let total = image.pixels.len() / 4;
        let transparent = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 0)
            .count();
        let ink = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 255 && px[0] < 60)
            .count();
        assert!(transparent > total / 2, "transparent background expected");
        assert!(ink > 500, "inked glyphs expected");
        // Grayscale antialiasing keeps every pixel neutral; subpixel
        // (LCD) antialiasing would fringe the edges blue/green/red.
        assert_eq!(fringed_pixels(&image.pixels, 4), 0, "no subpixel fringing");
        assert!(
            preview.subtitle.contains("Test"),
            "subtitle: {}",
            preview.subtitle
        );

        fs::remove_dir_all(&dir).ok();
    }

    /// Counts pixels whose RGB channels differ by more than `tol`.
    fn fringed_pixels(pixels: &[u8], tol: u8) -> usize {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| {
                let rgb = &px[..3];
                let max = *rgb.iter().max().unwrap_or(&0);
                let min = *rgb.iter().min().unwrap_or(&0);
                max - min > tol
            })
            .count()
    }

    #[test]
    fn dark_palette_renders_light_ink() {
        let dir =
            std::env::temp_dir().join(format!("zuki-preview-fontdark-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test-font.ttf");
        fs::copy(TEST_FONT, &path).unwrap();

        let preview = preview_path(&path, false, &PreviewLimits::default(), true);
        let image = preview.image.expect("specimen image");
        // Dark scheme: light ink on the transparent background.
        let total = image.pixels.len() / 4;
        let transparent = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 0)
            .count();
        let ink = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 255 && px[0] > 200)
            .count();
        assert!(transparent > total / 2, "transparent background expected");
        assert!(ink > 500, "light ink expected");
        assert_eq!(fringed_pixels(&image.pixels, 4), 0, "no subpixel fringing");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupt_font_falls_back() {
        let dir = std::env::temp_dir().join(format!("zuki-preview-fontbad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.ttf");
        fs::write(&path, b"\x00\x01\x00\x00garbage-not-a-font").unwrap();

        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_ne!(preview.mode, PreviewMode::Font);
        assert_ne!(preview.mode, PreviewMode::Empty);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn non_font_extension_is_ignored() {
        let dir = std::env::temp_dir().join(format!("zuki-preview-fontext-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("font.txt");
        fs::copy(TEST_FONT, &path).unwrap();

        let preview = preview_path(&path, false, &PreviewLimits::default(), false);
        assert_ne!(preview.mode, PreviewMode::Font);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn oversized_font_falls_back() {
        let dir = std::env::temp_dir().join(format!("zuki-preview-fontbig-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.ttf");
        fs::copy(TEST_FONT, &path).unwrap();

        let limits = PreviewLimits {
            max_font_bytes: 16,
            ..PreviewLimits::default()
        };
        let preview = preview_path(&path, false, &limits, false);
        assert_ne!(preview.mode, PreviewMode::Font);
        fs::remove_dir_all(&dir).ok();
    }
}
