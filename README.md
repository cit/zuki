# Zuki

<div align="center">
  <img src="data/zuki-logo.png" width="256" alt="Zuki logo"/>
</div>

[![CI](https://github.com/cit/zuki/actions/workflows/ci.yml/badge.svg)](https://github.com/cit/zuki/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/cit/zuki)](https://github.com/cit/zuki/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A native **GTK4/libadwaita file manager** for Linux that replicates the
functional scope of [Yazi](https://yazi-rs.github.io/) — without any
terminal dependency and without painting a TUI into a GTK window.

![Zuki](docs/screenshot.png)

## Demo

Keyboard navigation, live previews for video, PDF, audio and fonts,
closing on the About dialog (`F1`):

![Zuki demo](docs/demo.gif)

<sub>[▶ Watch the full demo (MP4, 21 s)](https://github.com/cit/zuki/blob/main/docs/demo.mp4)</sub>

## Install

### Nix

```sh
nix run github:cit/zuki               # try it
nix profile install github:cit/zuki   # install it
```

(Without flakes enabled, add
`--extra-experimental-features "nix-command flakes"`.) The tools listed
below are included, except LibreOffice.

### Arch Linux

A `PKGBUILD` is in [`packaging/aur`](packaging/aur/PKGBUILD); it builds
the release it names in `pkgver`:

```sh
curl -O https://raw.githubusercontent.com/cit/zuki/main/packaging/aur/PKGBUILD
makepkg -si
```

### From source

With cargo (zuki is not published on crates.io):

```sh
cargo install --git https://github.com/cit/zuki zuki
```

or manually: `git clone` the repository and run `cargo install --path .`
inside it. The binary lands in `~/.cargo/bin`.

**Runtime dependencies** — system packages (names as on Arch):

| Package | Provides |
|---|---|
| `shared-mime-info`, `adwaita-icon-theme` | file types and their icons (part of every GNOME desktop) |
| `zoxide` | directory jump (`z` / `Z`) |
| `fd` | name search (`s`) |
| `ripgrep` | content search (`S`) |
| `poppler` | PDF preview (`pdftoppm`) |
| `libreoffice-fresh` (optional) | office document preview (odt/docx/xlsx/pptx …, converted once and cached; off switch: see [Configuration](#office-preview)) |
| `libarchive` | archive entry lists, compressed text preview |
| `gstreamer` + `gst-plugins-base`/`-good`/`-bad` | video first frame + duration, audio waveform + duration |
| `zip`, `unzip`, `7zip` | compress/extract (`ca` / `cx`) |

The core (listing, navigation, file operations) works without them; each
tool is only needed for its feature — a missing preview backend falls back
to the generic binary view, and missing `fd`/`rg`/`zoxide` report an error
for the corresponding key.

## Features

**Navigation**

- Miller-Columns layout (parent / current / preview) with navigation and history
- Tabs (multiple views, rename via `t r`)
- Editable location bar (`<C-l>`)
- zoxide integration (`z` / `Z`) and jump prompt (cwd walk, `Ctrl-Space`)
- Two-finger touchpad swipes and the mouse side buttons for history;
  middle click opens a folder in a new tab
- Jump to newest entry (`g n`), find / filter (`/`, `?`, `f`), hidden files
- Which-Key menu for key hints
- Help screen with the full keybinding overview, including your own
  keymap additions (`~`; scroll with `j`/`k` or `<C-n>`/`<C-p>`)

**File operations**

- Visual mode with multi-selection; with the mouse: Ctrl+click toggles,
  Shift+click selects a range
- Yank / paste (copy & move; paste selects the pasted entries), rename, create, delete
- Trash bin view (`g t`), empty trash (`E`), permanent delete (`D`)
- Compress & extract (`ca` / `cx`; Enter on an archive extracts it)
- File info (`i`), incl. combined info for marked entries
- Clipboard copy (`c c`: path, URL, filename variants)
- Shell search by name (`s` via fd) and by content (`S` via ripgrep)
- Open-With dialog
- Drag & drop (dropping files in copies them into the current directory)
- Context menu: right click on an entry or the empty area, or
  `Shift+F10` / the Menu key on the cursor entry; it shows the matching
  key of your keymap next to each item
- Status bar: size of the marked files and free space

**Previews & display**

- Text (syntax-highlighted via GtkSourceView), JSON, image, directory, binary
- PDF pages, video first frame + duration, audio waveform + duration
- Office documents (odt/ods/odp, docx/xlsx/pptx, doc/xls/ppt) as rendered
  pages via LibreOffice — converted once, then served from a cache
- Font specimen sheets, archive entry lists (zip/tar/7z/rar), compressed text files
- `J` / `K` scroll the text preview or turn the page of a PDF or office
  document; slow previews show a loading spinner
- File type icons from the icon theme
- Auto-reload on filesystem changes — the preview follows edits of the
  file under the cursor (keeps the page and scroll position); task manager (`w`)

**Platform**

- Native GTK4 / libadwaita (GNOME look, light & dark)
- English and German UI
- About dialog (`F1` / header menu)
- CI on every push (fmt, clippy, 434 unit tests)

*Still missing: bulk rename in visual mode, parent hover preview, and sort by clicking column headers.*

## Previews

| PDF page (`pdftoppm`, `J`/`K` turn pages) | Office document (LibreOffice, cached) | First video frame + duration (GStreamer) |
|---|---|---|
| ![PDF preview](docs/screenshot-pdf.png) | ![Office preview](docs/screenshot-office.png) | ![Video preview](docs/screenshot-video.png) |
| Audio waveform + duration (GStreamer) | Font specimen sheet (`ttf-parser` + cairo) | Archive entry list (libarchive) |
| ![Audio preview](docs/screenshot-audio.png) | ![Font preview](docs/screenshot-font.png) | ![Archive preview](docs/screenshot-archive.png) |
| Help screen (`~`, your own bindings marked) | About dialog (`F1` / header menu) | |
| ![Help screen](docs/screenshot-help.png) | ![About dialog](docs/screenshot-about.png) | |

## Documentation

| Document | Content |
|---|---|
| [`docs/PLAN.md`](docs/PLAN.md) | Architecture, technology stack, milestones M0–M4, risks, decisions |
| [`docs/REQUIREMENTS.md`](docs/REQUIREMENTS.md) | Prioritized requirements (must/should/could), parity matrix, acceptance criteria |
| [`docs/WIREFRAMES.md`](docs/WIREFRAMES.md) | Wireframes, states, dialogs, UX flows, accessibility |
| [`docs/adr/0001-fundamental-decisions.md`](docs/adr/0001-fundamental-decisions.md) | Confirmed fundamental decisions (stack, config, plugins, license, …) |
| [`docs/adr/0002-preview-backends.md`](docs/adr/0002-preview-backends.md) | Preview backends, budgets, and license boundaries (Poppler/GPL, pdfium, libarchive) |
| [`docs/adr/0003-yazi-crates.md`](docs/adr/0003-yazi-crates.md) | Clean-room ports instead of embedding the Yazi crates |
| [`docs/adr/0004-scheduler-cancellation.md`](docs/adr/0004-scheduler-cancellation.md) | Reserved lanes, priorities, and cooperative cancellation |
| [`docs/adr/0005-i18n-fluent.md`](docs/adr/0005-i18n-fluent.md) | Fluent catalogs, embedded translations, locale selection |
| [`docs/adr/0006-naming-zuki.md`](docs/adr/0006-naming-zuki.md) | Project name, crate names, configuration directory |
| [`docs/BACKLOG.md`](docs/BACKLOG.md) | Open ideas and planned work, with what is already known about them |
| [`docs/SECURITY-REVIEW.md`](docs/SECURITY-REVIEW.md) | Threat model, verified protections (shell, archive extraction, previews, file operations), findings |
| [`docs/SPIKE-REPORT-listview.md`](docs/SPIKE-REPORT-listview.md) | M0 benchmark: `GtkListView` with 10k/100k/500k entries |
| [`docs/SPIKE-REPORT-keymap.md`](docs/SPIKE-REPORT-keymap.md) | M0 report: Yazi keymap parser, merge rules, Which-Key, GDK keyvals |
| [`docs/SPIKE-REPORT-preview.md`](docs/SPIKE-REPORT-preview.md) | M0 benchmark: text, image, PDF, archive, video under Wayland and X11 |
| [`docs/SPIKE-REPORT-scheduler.md`](docs/SPIKE-REPORT-scheduler.md) | M0 benchmark: lanes, priorities, cancellation latency, preview storms |
| [`data/NOTICE.md`](data/NOTICE.md) | Origin and license of adopted Yazi data |

## Overview

- **Stack:** Rust (Edition 2024), gtk4-rs 0.11, libadwaita 0.9,
  `time`, no external runtime dependencies beyond the system libraries
- **Target platform:** Linux (Wayland/X11), GTK 4.12+, libadwaita 1.6+,
  Rust 1.92+ (MSRV)
- **Parity:** measurable across levels P0 (core) to P2 (ecosystem);
  terminal internals such as Kitty/Sixel, OSC 52, or CSI u are
  deliberately not replicated — native GTK equivalents exist for those.

## Workspace

```
crates/
  zuki-config/    Keymap parser, merge rules, XDG paths, default keymap
  zuki-scheduler/ Six reserved lanes, priorities, cooperative cancellation
  zuki-core/      GTK-free state, actions, reducer, history, tab state
  zuki-fs/        Directory listing, sorting, size formatting, ops, file info
  zuki-preview/   Text/JSON/directory/binary/image, PDF pages via pdftoppm, office documents via LibreOffice,
                  archive entries via libarchive, video frame + audio waveform via GStreamer, font specimens
  zuki-jump/      Recursive cwd walker with substring filter (z)
  zuki-search/    fd/rg subprocess wrappers (s / S)
  zuki-zoxide/    zoxide query wrapper (Z)
  zuki-ui/        GTK4/libadwaita window, Miller Columns, tabs, dialogs, smoke
src/main.rs      GApplication, arguments, configuration, window setup
data/            Embedded Yazi default keymap (MIT, attributed)
```

## Build and run

Prerequisites (Arch):

```sh
sudo pacman -S --needed base-devel rust gtk4 libadwaita gdk-pixbuf2 pkgconf \
                        zoxide fd ripgrep poppler libarchive zip unzip 7zip \
                        gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad
# poppler provides pdftoppm; libarchive the archive preview;
# gstreamer the video preview (first frame + duration);
# zip/unzip/7zip the compress/extract actions (ca/cx)

# optional: office document preview (odt/docx/xlsx/pptx …)
sudo pacman -S --needed libreoffice-fresh
```

Build and start:

```sh
cargo build
cargo run -- --path ~/Documents
```

Configuration lives in `$XDG_CONFIG_HOME/zuki/` (fallback
`~/.config/zuki/`). An existing `keymap.toml` from
`$XDG_CONFIG_HOME/yazi/` is imported; your own keymap wins.

### Language

The UI is available in English and German. By default it follows the
system locale (the first one set among `LC_ALL`, `LC_MESSAGES`, `LANG`);
any other language falls back to English. To override it, create
`config.toml` in the configuration folder:

```toml
language = "de"   # "system" (default) | "en" | "de"
```

The translations are [Fluent](https://projectfluent.org) catalogs in
`data/i18n/<locale>/zuki.ftl`, embedded into the binary at build time.

### Office preview

With LibreOffice installed, office documents are converted to PDF for
the preview as soon as the cursor rests on them — LibreOffice parses
the file without any further action. To switch that off (LibreOffice is
then never started and these files show the binary view), add to
`config.toml`:

```toml
[preview]
office = false   # default: true
```

Unknown keys (e.g. a typo like `[previw]`) and keymap problems are
reported in a message when zuki starts.

### UI smoke test

The smoke mode exits the application after a fixed time and prints a
compact state summary to `stderr`. With `--smoke-keys` you can send key
sequences automatically (example directory: `/tmp/zuki-smoke`):

```sh
xvfb-run -a --server-args='-screen 0 1400x900x24' env GDK_BACKEND=x11 LC_ALL=C.UTF-8 \
  cargo run -- --path /tmp/zuki-smoke --smoke-keys 'j,j,y,j,j,j' --smoke-ms 2200
```

`LC_ALL=C.UTF-8` pins the English strings the examples below show;
without it the status texts follow your locale.

Example output (parent column, middle column, preview, and Which-Key status):

```
zuki-smoke: cwd=/tmp/zuki-smoke parent_entries=47 parent_cursor=zuki-smoke columns=220/560/380 entries=7 cursor=5 selected=sample.png hidden=false status="Yanked 1 item" which_key=false which_key_entries=8 preview="sample.png" (PNG · 640×360 · 3.2 KiB) page=Some("image") chars=0
```

The Which-Key menu can be checked separately; `g` shows the
continuations, `g,h` jumps to the home directory, `<Esc>` cancels:

```sh
xvfb-run -a --server-args='-screen 0 1400x900x24' env GDK_BACKEND=x11 \
  cargo run -- --path /tmp/zuki-smoke --smoke-keys 'g' --smoke-ms 800
# expected: status="… …" which_key=true which_key_entries=8
```

## Quality assurance

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The CI (`.github/workflows/ci.yml`) runs the same steps in an Arch
container and additionally starts the Xvfb smoke test.

## License

**MIT** (decided, see [ADR-0001](docs/adr/0001-fundamental-decisions.md)).
The license text is in [`LICENSE`](LICENSE). Adopted Yazi data
(default keymap, theme, icon, and opener rules) is attributed with
copyright/license notice in [`data/NOTICE.md`](data/NOTICE.md).
