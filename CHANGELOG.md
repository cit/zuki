# Changelog

All notable changes to zuki are documented in this file.

## [Unreleased]

## [0.3.3] – 2026-12-30

First release with packages for Arch Linux and Nix, plus a security
update of the JSON library.

### Added
- Packaging: a Nix flake (`nix run github:cit/zuki`) and a `PKGBUILD`
  for Arch Linux. A desktop entry, app icon and AppStream metadata put
  zuki into the app menu and let it be chosen as the default file
  manager.

### Security
- `serde_json` updated to 1.0.157 (RUSTSEC-2026-0649/-0650/-0659); the
  JSON preview parses untrusted files with it. Yanked `serde` and
  `pin-project-lite` versions updated too.

### Fixed
- Smoke key injection kept the cursor at the end of the text field
  after each character (a multi-character rename typed after a
  preselected extension). The location bar's typing emulation, which
  also runs for real keys, had the same behaviour.

### Internal
- Tests: the hand-built gzip fixture had an invalid checksum (rejected
  by the libarchive in a clean Arch container); two video tests skip
  without an H.264 decoder like the others.
- `window.rs` split, step 1: the smoke injector and report moved to
  `src/window/smoke.rs` (unchanged; 15 smoke scenarios byte-identical
  before/after).
- CI: `--locked`, a job on the declared minimum Rust version (1.92),
  `cargo audit`, zstd/zoxide for their tests, paste and rename smoke
  scenarios.

## [0.3.2] – 2026-12-13

Robustness release (second part of the code review of 2026-12-13)
plus small UI improvements.

### Added
- Mouse side buttons go back/forward in the history; a middle click on
  a folder opens it in a new tab.
- The context menu shows the key for each item, taken from your keymap
  (user remaps included).
- The status bar shows the size of the marked files and the free space
  of the current file system.

### Changed
- An error in the status bar is no longer overwritten by the reload
  that follows a failed operation; error messages name the file instead
  of its full path.

### Fixed
- Corrupt or undecodable video/audio files no longer block the preview
  for 5 seconds.
- Videos with a width that is not a multiple of 4 (e.g. 854 px) are no
  longer shown sheared.
- Binary files are only sniffed for the hex view instead of being read
  up to 16 MiB; mp4/mov/m4a are no longer first tried as images.
- After Ctrl+L, clicking into the list returns the keys to the list
  (they were typed into the hidden location bar).
- Renaming selects the name without its extension, so typing keeps
  `.txt` (works for non-ASCII names too).
- `J`/`K` right after a text preview appeared could jump to the end of
  the file instead of scrolling 5 lines.
- Clearing a filter with Esc keeps the cursor on the same file; a
  filter change no longer stretches a visual selection over other files.
- Content search no longer fails when one matching file is not UTF-8;
  name searches starting with `-` work.
- A crashed file operation no longer stays "running" in the task
  manager.
- Restoring from the trash uses the original file name.
- `zuki /some/folder` while zuki is already running opens that folder
  (it opened the first instance's folder).
- Typos and errors in `config.toml` or the keymap are shown at startup
  instead of being silently ignored.
- Closing the search dialog right after typing no longer starts a
  search in the background.
- The PDF preview no longer leaves empty temp folders in /tmp when
  `pdftoppm` is missing; PDFs with very large metadata keep their page
  count.
- The context menu opens at its full height; before, it came out a bit
  too short (more so with more sections) and had to be scrolled.

## [0.3.1] – 2026-12-13

Data-safety release: fixes from a code review, several of which could
lose files. Upgrading is recommended.

### Fixed
- `d` (move to trash) no longer deletes permanently when the trash is
  unavailable (removable drive, permissions) — the entry stays and an
  error says so.
- `P` (paste with overwrite) in the item's own folder no longer deletes
  the source; it makes a numbered copy (moving is a no-op).
- Copying or moving a folder into itself or one of its subfolders is
  refused instead of nesting endlessly.
- Overwriting is atomic: if the new copy or move fails, the old target
  is restored instead of being lost.
- A dangling symlink at the target is no longer written through;
  FIFOs, sockets and devices are refused instead of blocking the copy.
- Compressing never deletes an existing file with the archive name; the
  new archive gets a free name (`a-1.tar.gz`).
- Extracting 7z and RAR archives works (it always failed).
- Marks, filter and visual range survive a reload of the folder (e.g.
  when a file appears); visual mode no longer carries over into another
  folder.
- A tab no longer gets stuck in "Loading…" after switching tabs during
  a slow navigation.
- Messages with `&` or `<` in a file name are shown correctly.

## [0.3.0] – 2026-12-12

More previews and more mouse: office documents, page-wise PDF/office
seek, a context menu and mouse multi-selection.

### Added
- Help screen (`~`): keybinding overview of the loaded keymap —
  defaults plus the yazi import and the user's own `keymap.toml`,
  grouped by context, custom bindings marked. Scroll with
  `<C-n>`/`<C-p>` (Emacs) or `j`/`k`/`J`/`K` (Vi/shifted).
- Office document preview (odt/ods/odp/odg, doc/docx, xls/xlsx,
  ppt/pptx) via LibreOffice: rendered pages with page count and
  `J`/`K` page seek; conversions are cached under
  `~/.cache/zuki/office/` and redone when the file changes. Optional —
  without LibreOffice these files show the binary view as before. Can be
  switched off with `[preview] office = false` in `config.toml`.
- Preview seek (`J`/`K`, yazi parity — previously reported as
  "Not implemented: seek"): scrolls the text preview by 5 lines and
  turns one page of a PDF or office preview; the subtitle shows the
  current page. Other image previews ignore it, like yazi.
- Context menu (right click, `Shift+F10` / Menu key): open, open
  with, extract, copy/cut/paste, rename, compress, copy path, file
  info, trash/delete; restore in the trash view; new file or folder,
  paste and hidden-file toggle on the empty area. A right click outside
  the selection acts on that entry alone (GNOME convention).
- Mouse multi-selection: Ctrl+click toggles an entry, Shift+click marks
  the range from the cursor. Same marks as `Space`/`v`, so the context
  menu and every operation act on them; a plain click keeps the marks.
- The preview follows edits of the file under the cursor, also when it
  is overwritten in place; the PDF/office page and the text scroll
  position are kept. Changes to other files in the directory no longer
  reload the preview.
- Loading spinner in the preview pane for slow previews (shown after
  200 ms, so fast previews never flash it).

### Removed
- The `zuki-dbg-drop:` debug line that every drag-and-drop printed to
  stderr.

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
