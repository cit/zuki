# Changelog

All notable changes to zuki are documented in this file.

## [Unreleased]

### Added
- Help screen (`~`): keybinding overview of the loaded keymap —
  defaults plus the yazi import and the user's own `keymap.toml`,
  grouped by context, custom bindings marked. Scroll with
  `<C-n>`/`<C-p>` (Emacs) or `j`/`k`/`J`/`K` (Vi/shifted).
- Preview seek (`J`/`K`): scroll the text preview by 5 lines (yazi
  parity) — previously reported as "Not implemented: seek". The image
  preview is a silent no-op, like yazi.
- Office document preview (odt/ods/odp/odg, doc/docx, xls/xlsx,
  ppt/pptx) via LibreOffice: rendered pages with page count and
  `J`/`K` page seek; conversions are cached under
  `~/.cache/zuki/office/`. Optional — without LibreOffice these files
  show the archive entry list as before.
- Loading spinner in the preview pane for slow previews (shown after
  200 ms, so fast previews never flash it).
- PDF page seek: on a PDF preview `J`/`K` turn one page forward/back;
  the subtitle shows the current page.

## [0.2.0] – 2026-12-05

First public release.

### Highlights
- Miller-column layout (parent / current / preview) with tabs, history
  and zoxide integration
- The full yazi keyboard workflow: navigation, visual multi-select,
  yank/paste (the pasted entries become the selection), rename, create,
  delete, trash bin with restore and empty-trash
- Live previews: syntax-highlighted text and JSON, images, PDF pages,
  video first frame + duration, audio waveform + duration, font specimen
  sheets, archive entry lists, compressed text files
- Compress/extract (`ca` / `cx`) with traversal-safe extraction
- File info dialog (`i`), clipboard copy (`c …`), open-with dialog,
  drag & drop, editable location bar (`<C-l>`)
- English and German UI, light/dark theme, CI and Xvfb smoke tested
