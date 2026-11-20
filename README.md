# Yazi GTK (`yzg`)

A native **GTK4/libadwaita file manager** for Linux that replicates the
functional scope of [Yazi](https://yazi-rs.github.io/) — without any
terminal dependency and without painting a TUI into a GTK window.

> **Status: M1 — well advanced.** The workspace builds, ~231 tests are
> green, and the application covers most of Yazi's core scope:
> Miller-Columns layout, navigation/history, hidden files, tabs (incl.
> renaming via `t r`), Which-Key menu, Find/Filter (`/`, `?`, `f`),
> visual mode with multi-selection, file ops (yank/paste/delete/rename/
> create), trash (via GVfs, with permanent fallback; `D` = permanent
> delete), Compress/Extract (`ca`/`cx`, Enter on an archive = extract),
> file info (`i`, incl. combined info for marked entries), FS watch-based
> auto-reload, Open-With dialog, zoxide (`z`/`Z`), Jump (`z` → cwd-walk
> with `Ctrl-Space`), Task-Manager (`w`), shell search (`s` via fd, `S`
> via rg), file type icons from the icon theme, English and German UI,
> and previews for text/JSON/image/**PDF**/directory/**archive** (entry list
> for zip/tar/7z/rar)/**video** (first frame + duration)/binary.
> Still missing: bulk rename in visual mode, parent hover preview,
> sort by clicking column headers, and dropping files in from other
> applications (currently crashes).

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
  yzg-config/    Keymap parser, merge rules, XDG paths, default keymap
  yzg-scheduler/ Six reserved lanes, priorities, cooperative cancellation
  yzg-core/      GTK-free state, actions, reducer, history, tab state
  yzg-fs/        Directory listing, sorting, size formatting, ops, file info
  yzg-preview/   Text/JSON/directory/binary/image + PDF via pdftoppm + archive entries via libarchive + video first frame via GStreamer
  yzg-jump/      Recursive cwd walker with substring filter (z)
  yzg-search/    fd/rg subprocess wrappers (s / S)
  yzg-zoxide/    zoxide query wrapper (Z)
  yzg-ui/        GTK4/libadwaita window, Miller Columns, tabs, dialogs, smoke
src/main.rs      GApplication, arguments, configuration, window setup
data/            Embedded Yazi default keymap (MIT, attributed)
```

## Build and run

Prerequisites (Arch):

```sh
sudo pacman -S --needed base-devel rust gtk4 libadwaita gdk-pixbuf2 pkgconf \
                        zoxide fd ripgrep poppler libarchive \
                        gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad
# poppler provides pdftoppm; libarchive the archive preview;
# gstreamer the video preview (first frame + duration)
```

Build and start:

```sh
cargo build
cargo run -- --path ~/Documents
```

Configuration lives in `$XDG_CONFIG_HOME/yazi-gtk/` (fallback
`~/.config/yazi-gtk/`). An existing `keymap.toml` from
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
`data/i18n/<locale>/yzg.ftl`, embedded into the binary at build time.

### UI smoke test

The smoke mode exits the application after a fixed time and prints a
compact state summary to `stderr`. With `--smoke-keys` you can send key
sequences automatically (example directory: `/tmp/yzg-smoke`):

```sh
xvfb-run -a --server-args='-screen 0 1400x900x24' env GDK_BACKEND=x11 LC_ALL=C.UTF-8 \
  cargo run -- --path /tmp/yzg-smoke --smoke-keys 'j,j,y,j,j,j' --smoke-ms 2200
```

`LC_ALL=C.UTF-8` pins the English strings the examples below show;
without it the status texts follow your locale.

Example output (parent column, middle column, preview, and Which-Key status):

```
yzg-smoke: cwd=/tmp/yzg-smoke parent_entries=47 parent_cursor=yzg-smoke columns=220/560/380 entries=7 cursor=5 selected=sample.png hidden=false status="Yanked 1 item" which_key=false which_key_entries=8 preview="sample.png" (PNG · 640×360 · 3.2 KiB) page=Some("image") chars=0
```

The Which-Key menu can be checked separately; `g` shows the
continuations, `g,h` jumps to the home directory, `<Esc>` cancels:

```sh
xvfb-run -a --server-args='-screen 0 1400x900x24' env GDK_BACKEND=x11 \
  cargo run -- --path /tmp/yzg-smoke --smoke-keys 'g' --smoke-ms 800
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
