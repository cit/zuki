# Spike Report: Preview Backends

- **Milestone:** M0
- **Date:** 2026-11-05
- **Status:** completed (with one license decision, see §7)
- **Code:** [`spikes/preview-backend/`](../spikes/preview-backend/) (throwaway code)
- **Question:** Do GtkSourceView, `GdkTexture`, Poppler, libarchive and
  GStreamer carry the preview pipeline from [PLAN §3.8](PLAN.md), and which
  load times, memory costs and license limits result?

## 1. Setup

A GTK4 harness loads exactly one preview, shows it in a window, and
logs load time, first tick and RSS. It then terminates itself
(`--hold` keeps the window open). Five backends:

| Backend | Implementation in the spike | Measured size |
|---|---|---|
| Text | `sourceview5` 0.11 (GtkSourceView 5) | `set_text` + syntax highlighting |
| Image | `GdkTexture::from_filename`, optionally `GdkPixbuf` with target size | Decode + Upload |
| PDF | `poppler-rs` 0.26 → `cairo::ImageSurface` → `MemoryTexture` | Open + page render |
| Archive | `libarchive2` 0.2 (`ReadArchive::next_entry`) | Listing without extraction |
| Video | GStreamer 0.25 (`playbin` + `videoconvert` + `appsink`) | first frame, 1080p |

Fixtures are generated reproducibly with
[`fixtures/generate.sh`](../spikes/preview-backend/fixtures/generate.sh)
(not checked in):

| Fixture | Size | Purpose |
|---|---:|---|
| `image-6000x4000.jpg` | 1.3 MiB | 24 MP photo, baseline JPEG |
| `image-8000x6000.png` | 538 KiB | 48 MP PNG, worst case for Decode/RAM |
| `document-120p.pdf` | 146 KiB | 120 pages with text and vectors |
| `archive-20000.zip` | 3.0 MiB | 20,000 entries, deflate |
| `archive-20000.tar.gz` | 498 KiB | 20,000 entries, gzip |
| `archive-2000.7z` | 6.2 KiB | 2,050 entries (incl. directories) |
| `video-1080p.mp4` | 14 MiB | 20 s H.264, 30 fps |

## 2. Measurement methodology

- **Median of three runs** per case and session.
- **Wayland:** native Sway session (`GDK_BACKEND=wayland`).
- **X11:** `xvfb-run -a env GDK_BACKEND=x11` (headless comparison).
- **`load_ms`:** time around the backend setup incl. Decode/Render, without
  window present.
- **`first_tick_ms`:** from process start until the first frame callback;
  includes GTK init, window build and present.
- **`rss_mib`:** `VmRSS` from `/proc/self/status` in the first frame.
- **Environment:** AMD Ryzen 7 PRO 7840U (16 threads), 29 GiB RAM, Linux 7.2.14,
  SwayFX 0.6, GTK 4.24.1, GtkSourceView 5.22.0, Poppler-GLib 26.10.0,
  libarchive 3.8.11, GStreamer 1.28.8, Rust 1.95.
- **Limitations:** synthetic fixtures, no GPU timing, no
  warm-cache tuning, no memory profiling beyond RSS. RSS contains the
  GTK baseline consumption (see Baseline).

## 3. Baseline (empty window)

| Session | `load_ms` | `first_tick_ms` | RSS |
|---|---:|---:|---:|
| Wayland | 0.1 | 63.5 | 86.6 MiB |
| X11 (Xvfb) | 0.1 | 76.3 | 108.1 MiB |

The baseline is the reference for all following values: the X11 stack costs
about 13 ms more start time and 21 MiB more RSS under Xvfb. The difference
is an environment artifact (Xlib/Xvfb), not a backend effect.

## 4. Results

### 4.1 Text (GtkSourceView)

| Case | `load_ms` | of which `set_text` | `first_tick_ms` | RSS |
|---|---:|---:|---:|---:|
| 1 MiB, without HL | 11.3 | 7.0 | 86.4 | 99.5 MiB |
| 10 MiB, without HL | 97.4 | 87.2 | 190.4 | 122.8 MiB |
| 50 MiB, without HL | 409.1 | 379.3 | 514.7 | 228.8 MiB |
| 100 MiB, without HL | 849.1 | 792.9 | 975.8 | 358.9 MiB |
| 10 MiB, with HL | 101.6 | 84.5 | 205.7 | 125.4 MiB |
| 50 MiB, with HL | 431.6 | 394.5 | 561.5 | 231.5 MiB |

- Setting the buffer costs **~8.5 ms per MiB** and runs synchronously in the
  UI thread.
- The RSS requirement grows for large files to **~2.7–2.9× the file size**
  (100 MiB text → 359 MiB RSS).
- Syntax highlighting makes 10 MiB only ~4 ms more expensive in the load;
  the GtkSourceView highlighter apparently works lazily. At 50 MiB it is ~15 ms.
- X11 shows no relevant runtime differences (10 MiB: 93.8 ms / 187.3 ms),
  but about 16 MiB more RSS (138.8 MiB) due to the Xlib/Xvfb stack.
- **Conclusion:** 1–10 MiB are not critical. For large files the
  product needs a file size limit (default 16 MiB, configurable), loading
  in chunks with idle priority and a visible "truncated" notice. A
  100 MiB buffer in the UI thread clearly violates the 8 ms frame budget.

### 4.2 Images

| Case | Decode | `load_ms` | `first_tick_ms` | RSS | Pixels |
|---|---:|---:|---:|---:|---|
| JPEG 6000×4000 | 29.9 | 30.0 | 95.7 | 156.0 MiB | 91.6 MiB decoded |
| PNG 8000×6000 | 1053.3 | 1053.4 | 1124.6 | 453.0 MiB | 183.1 MiB decoded |

Downscale via `GdkPixbuf::from_file_at_scale` (Wayland, median of 3):

| Case | Target | Decode | RSS | Result |
|---|---|---:|---:|---|
| JPEG 6000×4000 | max. 1920 | 193.9 | 98.6 MiB | 1920×1280 |
| JPEG 6000×4000 | max. 3840 | 256.8 | 120.0 MiB | 3840×2560 |
| PNG 8000×6000 | max. 1920 | 774.5 | 103.0 MiB | 1920×1440 |
| PNG 8000×6000 | max. 3840 | 903.9 | 134.6 MiB | 3840×2880 |

- The JPEG is very fast at **30 ms**; the 48 MP PNG needs **1.05 s**
  and **453 MiB RSS**. Without downscaling that is the largest memory item
  in the spike.
- Scaled loading reduces the PNG's RSS to **103 MiB** (−77 %), but still
  costs ~775 ms, because GdkPixbuf first decodes fully and then scales.
- For the JPEG, `GdkTexture::from_filename` is **faster** than the
  Pixbuf downscale path (30 ms vs. 194 ms), presumably because of
  optimized JPEG decoding in the GDK path and an additional scaling step.
- **Conclusion:** Decode fundamentally in a worker outside the
  UI thread. For display, set a pixel/byte budget limit
  (e.g. 40 MP) and downscale above it; the strategy has to be measured per format,
  not uniformly. A pixel budget of 40 MP would have reduced
  the 48 MP PNG to 3840×2880 (135 MiB RSS, 904 ms).

### 4.3 PDF (Poppler)

| Case | `load_ms` | Open | Render | `first_tick_ms` | RSS | Pixels |
|---|---:|---:|---:|---:|---:|---|
| Page 1, Scale 1.5 | 8.3 | 0.9 | 7.0 | 72.5 | 96.1 MiB | 893×1263 |
| Page 60, Scale 1.5 | 10.0 | 0.9 | 8.1 | 73.1 | 96.1 MiB | 893×1263 |
| Page 1, Scale 3.0 | 13.0 | 0.9 | 11.3 | 76.9 | 109.1 MiB | 1786×2526 |

- Opening a document: **< 1 ms**; rendering an A4 page: **7–11 ms**. That
  is far below the 500 ms budget.
- The memory requirement matches the target surface (Scale 3 → 4× pixels →
  +13 MiB).
- **However:** Poppler is **GPL** and therefore unsuitable as a link target
  for an MIT app (see §7). The measurement only proves the feasibility of
  the Cairo→`MemoryTexture` path, not the library choice.

### 4.4 Archives (libarchive)

| Case | Entries | Listing | `load_ms` | `first_tick_ms` | RSS |
|---|---:|---:|---:|---:|---:|
| ZIP, 20,000 | 20,000 | 83.1 | 88.9 | 155.7 | 90.8 MiB |
| TAR.GZ, 20,000 | 20,000 | 23.4 | 29.8 | 97.6 | 90.9 MiB |
| 7z, 2,050 | 2,050 | 1.6 | 4.4 | 71.1 | 89.1 MiB |

- 20,000 ZIP entries cost **83 ms**; that is acceptable for a complete
  listing, but too long for "immediately visible". The product must stream
  the first entries and load the rest afterwards.
- TAR.GZ is faster than ZIP (23 ms) despite decompression, because the
  ZIP central directory is additionally read.
- 7z is read by libarchive; 2,050 entries incl. 50 directories in
  1.6 ms.
- **Linker problem:** `libarchive2` 0.2.1 bundles libarchive 3.8.1 via CMake and
  references `blake2sp_init/update/final` without linking `libb2`. The spike
  solves this with `cargo:rustc-link-lib=b2` in `build.rs`. That is a
  spike workaround, not a product solution: the crate has no option for
  system libarchive and is therefore fragile for distributions/Flatpak.

### 4.5 Video (GStreamer)

| Case | Decode first frame | `load_ms` | `first_tick_ms` | RSS |
|---|---:|---:|---:|---:|
| H.264 1080p | 57.5 | 79.0 | 141.3 | 108.7 MiB |

- `playbin` + `videoconvert` + `appsink` delivers the first frame in **58 ms**;
  79 ms including pipeline setup.
- The sink bin needs a ghost pad, otherwise the pipeline hangs without
  negotiation (fixed in the spike).
- For stills/thumbnails the `appsink` path is sufficient. For real
  playback in M2, `gtk4paintablesink` or `GtkVideo` should be used,
  instead of copying frames manually into textures.

## 5. Evaluation against the budgets from PLAN §6

| Budget | Goal | Result | Status |
|---|---|---|---|
| Text preview, small file | < 50 ms | 1 MiB: 11 ms backend load time | met |
| Image preview, Decode | < 250 ms (typical photos) | JPEG: 30 ms | met |
| Image preview, extreme case | – | PNG 48 MP: 1053 ms / 453 MiB | risk |
| PDF page | < 500 ms | 8–13 ms | met |
| Archive listing | – | 20k ZIP: 83 ms | partial |
| Video first frame | – | 58 ms | met |
| Idle memory | < 150 MB | 86.6 MiB (Wayland) | met |
| Main-thread work/frame | < 8 ms | Text/Decode synchronous up to 1 s | **not met** |

The last two rows are the central architecture statements: the
GTK baseline consumption is not critical, but **every Decode has to go
into the Preview worker**. The spike deliberately measured synchronously
in order to isolate the pure backend costs.

## 6. Backend decisions

| Type | Decision | Rationale |
|---|---|---|
| Text | GtkSourceView 5, `max_undo_levels = 0`, highlighting optional | Syntax colors, good performance up to ~10 MiB |
| Image | `GdkTexture` for normal sizes; above that `GdkPixbuf` with target size in the worker | 30 ms for 24 MP; pixel budget protects RAM |
| PDF | **not Poppler**; port `PdfRenderer` with pdfium (BSD-3), fallback `pdftoppm` | Poppler is GPL |
| Archive | System libarchive via a thin, own FFI layer (streaming) | BSD-2, streaming, no CMake bundling |
| Video | GStreamer (LGPL) | already close to GTK, uniform codec/Flatpak integration |
| SVG | `resvg` (pure Rust) | no additional C lib, to be measured in M1 |
| JSON/binary/directory | pure Rust providers | no backend risk |

## 7. License check (critical finding)

| Library | License (system) | Use in MIT app |
|---|---|---|
| GTK 4 / GdkPixbuf / GtkSourceView | LGPL-2.0/2.1-or-later | **ok** (dynamic) |
| GStreamer | LGPL-2.1-or-later | **ok** (dynamic) |
| libarchive | BSD-2-Clause (+ BSD-4-Clause-UC, Apache/CC0/OpenSSL) | **ok** |
| Poppler / Poppler-GLib | GPL-2.0-only, GPL-3.0-or-later, partly LGPL/MIT | **not ok** |
| pdfium | BSD-3-Clause | **ok** |
| MuPDF | AGPL-3.0 | **not ok** |

**Consequence:** `poppler-rs` was only a feasibility proof. For the
product, Poppler is excluded. Options for M2:

1. **pdfium** in-process via `pdfium-render` + `pdfium-bundled` (BSD-3,
   precompiled binaries). Preferred because it is fast, thread-safe and
   needs no external process; bundle size and quality will be verified before M2.
2. **External `pdftoppm` process** (poppler-utils). License-clean,
   because it is a separate program, but a runtime dependency and process overhead.
3. **MuPDF** is ruled out because of AGPL.

The decision between 1 and 2 will be made in M1/M2 based on
Flatpak size, cross-distro availability and render quality. The
`PdfRenderer` port stays the same in both cases.

## 8. Risks and open items

1. **PDF license** – blocks the use of Poppler; pdfium has to be
   evaluated before M2 (bundle size, Flatpak, ARM64).
2. **libarchive bundling** – `libarchive2` does not link without `libb2` and offers
   no system build. For the product, an own, small FFI layer or a
   maintained system binding; streaming and cancellation must be part of the API.
3. **Memory spikes for images** – without a pixel budget, 453 MiB for a
   single PNG is possible. Budget, downscaling and hard limits are mandatory.
4. **UI thread** – synchronous Decodes violate the frame budget. The
   Preview worker from PLAN §3.8 is not optional.
5. **GStreamer codecs** – H.264 worked with the installed plugins;
   for Flatpak the required plugin set (good/bad/libav) has to be
   shipped and licensed.
6. **Archive encryption** – password-protected ZIP/7z were not
   tested; libarchive can read them, the UI needs a password dialog.
7. **Color management/HDR** – not investigated; sufficient for M1, to be
   made up in M3 (professional image preview).
8. **SVG** – not in the spike; `resvg` is pure Rust and not critical, but
   render time for complex SVGs remains to be measured.

## 9. Recommendation

1. Cut the preview providers as owners of **Worker + Budget + Cache**; the
   GTK widgets only receive finished `Texture`/`Buffer`/model snapshots.
2. Text: design for a **16 MiB default limit** and chunked loading;
   display everything above truncated.
3. Limit images via a **pixel budget** (default 40 MP) and downscale in the worker
   to Viewport × Device-Scale.
4. Abstract PDF via the `PdfRenderer` port and evaluate **pdfium** as the
   default candidate; do not link Poppler.
5. Stream the archive listing (first ~200 entries immediately, load the rest afterwards) and
   cut off at 100k entries.
6. Video in M2 via `gtk4paintablesink` instead of manual frame copying.
7. Keep the fixtures and the measurement harness as a regression test, but
   before M1 extend them with real photos/PDFs.
