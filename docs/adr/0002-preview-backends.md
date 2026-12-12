# ADR-0002: Preview Backends and License Boundaries

- **Status:** Accepted
- **Date:** 2026-11-05
- **Context:** M0 preview spike ([SPIKE-REPORT-preview.md](../SPIKE-REPORT-preview.md))
- **Affected documents:** [`PLAN.md`](../PLAN.md), [`ADR-0001`](0001-fundamental-decisions.md)

## Context

The preview spike measured five backends under Wayland and X11. Two
results change the planning: Poppler is incompatible with the MIT license
as a link target, and the measured memory spikes for large images and
text files demand hard budgets. Furthermore, it turned out that the
`libarchive2` crate is unsuitable for distributions.

## Decisions

### 1. Preview work always runs in the worker

No backend decodes in the UI thread. The UI thread receives finished
`GdkTexture`/`GtkSourceBuffer`/model snapshots. This also applies to small
files, so that there is no second code path.

**Rationale:** 10 MiB of text take 87 ms, a 48-MP PNG 1053 ms in the UI thread.
Both violate the 8-ms frame budget from PLAN §6.

### 2. Text: GtkSourceView with file size limit

GtkSourceView 5 remains the text backend. Default limit: 16 MiB; above it is
loaded truncated and visibly marked. Loading in chunks with idle priority,
`max_undo_levels = 0`, highlighting only within the limit.

**Rationale:** ~8,5 ms/MiB load time and ~2,7–2,9× file size RSS. Small
files (< 1 MiB) lie at 11 ms well below the budget.

### 3. Images: pixel budget and format-dependent decoding

`GdkTexture` for normal sizes, `GdkPixbuf` with a target size above the
budget. Default budget: 40 MP, afterwards downscale to viewport × device
scale. The downscale strategy is measured per format.

**Rationale:** JPEG 6000×4000: 30 ms. PNG 8000×6000: 1053 ms and 453 MiB
RSS; scaled 775 ms and 103 MiB. A blanket Pixbuf path is for JPEG
even slower (194 ms).

### 4. PDF: Poppler is excluded

The `PdfRenderer` port is implemented with **pdfium** (BSD-3, `pdfium-render` +
`pdfium-bundled`). The fallback for environments without pdfium is an
external `pdftoppm` process. Poppler and MuPDF are not linked.

**Rationale:** Poppler is GPL-2.0/GPL-3.0 (with parts under LGPL/MIT), MuPDF
is AGPL-3.0. An MIT app may not embed either. pdfium is BSD-3 and
therefore the license-compatible in-process alternative; render quality and
bundle size will be verified before M2.

**Open:** The bundle size, ARM64, and Flatpak integration of pdfium will be
checked before M2. The port remains independent of the specific library.

**Status (0.2):** only the `pdftoppm` subprocess path is implemented
(first page by default, any page via `J`/`K` seek, page count via
`pdfinfo`); pdfium is not integrated yet. Running poppler as a separate
process keeps it outside the MIT binary.

### 5. Archive: system libarchive with own streaming FFI

Archive listings run through a thin own FFI layer on
system libarchive (`archive_read_*`). Entries are streamed: the first ~200
immediately, the rest incrementally; hard cap at 100k entries. `libarchive2`
is not used.

**Rationale:** libarchive is BSD-2 and present on all target distributions.
`libarchive2` bundles libarchive via CMake, does not link without `libb2`
and offers no system build. `compress-tools` provides no
streaming API.

### 6. Video: GStreamer, playback via `gtk4paintablesink`

Still frames/thumbnails via `playbin` + `appsink` (58 ms for 1080p). For
playback in M2 `gtk4paintablesink` or `GtkVideo` instead of manual
frame copying.

**Rationale:** GStreamer is LGPL-2.1-or-later, GTK-adjacent and controllable
in Flatpak. ffmpeg is not linked.

### 7. Office documents: LibreOffice as an optional subprocess

Office formats (odt/ods/odp/odg, doc/docx, xls/xlsx, ppt/pptx) are
converted to PDF by `soffice --headless --convert-to pdf` and rendered
through the PDF path (§4), so page count and page seek come for free.
The PDF is cached under `$XDG_CACHE_HOME/zuki/office/`, keyed by path,
size and mtime; conversions run with a private per-process LibreOffice
profile, are serialized, time out after 15 s and are killed (whole
process group) when the preview is superseded. Without LibreOffice (or
with `[preview] office = false` in `config.toml`) the files fall back to
the generic binary view — the archive listing is extension-gated and
does not take `.odt`/`.docx`.

**Rationale:** no Rust or C library renders office layouts faithfully;
LibreOffice does, and as a separate process (MPL-2.0) it adds no
license surface to the binary. A first conversion takes ~1 s, so the
cache is what makes browsing usable; text extraction from
`content.xml`/`document.xml` was considered and rejected as the primary
path (no layout, useless for spreadsheets and slides).

## Alternatives

| Topic | Rejected | Reason |
|---|---|---|
| PDF | Linking in Poppler | GPL, incompatible with MIT |
| PDF | MuPDF | AGPL-3.0 |
| PDF | `pdftoppm` only | process overhead; remains fallback |
| Archive | `libarchive2` | CMake bundling, linker errors, no system choice |
| Archive | `compress-tools` | no streaming/cancellation API |
| Image | `GdkTexture` only | 453 MiB spike at 48 MP |
| Video | Linking in ffmpeg/libav | additional ABI/license surface, GStreamer suffices |
| Office | Text extraction from the ODF/OOXML XML | no layout; spreadsheets and slides unreadable |
| Office | Embedded `Thumbnails/thumbnail.png` | missing in many files, ~256 px only |

## Consequences

- `zuki-preview` gets the ports `PdfRenderer`, `ArchiveReader` and
  `ImageDecoder`; the backends are swappable and individually testable.
- CI checks the preview budgets (text limit, pixel budget, archive cap)
  as regression tests.
- The license check becomes part of the release checklist: no GPL/AGPL links,
  LGPL only dynamically.
- The measurement harness from `spikes/preview-backend/` moves into the
  workspace as a benchmark harness, not the spike code itself.

## Remaining detail decisions

- pdfium bundle vs. `pdftoppm` fallback as default,
- exact pixel/byte budgets per file type,
- GStreamer plugin set for Flatpak,
- password dialog and timeouts for encrypted archives.
