# AGENTS.md — Agent-Relevant Project Conventions

`zuki` is a GTK4/libadwaita file manager as a port of the Rust TUI file manager
[yazi](https://github.com/sxyazi/yazi). Goal: behavior parity with yazi, but a native
GNOME look. This document collects the conventions that agents should know before
making changes.

## Build & Run

```bash
cargo build              # dev binary
cargo test --workspace   # ~362 tests are the gate
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check   # must be clean; CI enforces fmt, clippy and tests (--locked),
                             # plus a job on the MSRV (rust-version from Cargo.toml, via rustup)
                             # and `cargo audit` (fails on known vulnerabilities)
./target/debug/zuki --path /some/directory

# UI smoke test (xvfb-run; LC_ALL pins the English strings; GDK_BACKEND=x11
# is REQUIRED in a desktop session — with WAYLAND_DISPLAY set GTK ignores
# Xvfb and the run lands on the real Wayland desktop, see `backend=`):
GDK_BACKEND=x11 LC_ALL=C.UTF-8 xvfb-run ./target/debug/zuki --path /tmp/foo --smoke-ms 4000 --smoke-keys "s,h,e,l,l,o,<Enter>"  # writes zuki-smoke: … to stderr
# Screenshot under Xvfb: GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 (amdgpu-GPP blocks the default renderer)
```

**Hard dependencies (runtime):**
- `zoxide` (Yazi z)
- `fd` (search via `s`)
- `rg` (search via `S`)
- `pdftoppm` (PDF preview; yazi uses the same via `pdf.lua`)
- `libarchive` (archive preview; header-only entry listing)
- `gstreamer` (video preview: first frame + duration; audio preview:
  waveform + duration; plugins `gst-plugins-base/good/bad` provide
  playbin, isomp4, openh264)
- `soffice` (LibreOffice, **optional**) — office document preview
  (odt/ods/odp/odg, doc/docx, xls/xlsx, ppt/pptx); without it these
  files show the generic binary view; `[preview] office = false` in
  `config.toml` turns it off
- `zip`/`unzip`/`7z` (Arch: `zip`, `unzip`, `7zip`) — compress/extract
  actions (`ca`/`cx`), extraction validation (`unzip -Z1`, `7z l -slt`),
  and the zuki-fs end-to-end archive test (CI installs `zip`+`unzip` for
  it; the base image has neither)

## Architecture (short table of contents)

- **`src/main.rs`** — CLI parsing, `UiOptions`, keymap loading, app run.
- **`crates/zuki-core/`** — pure state + actions + reducer, plus `i18n` (Fluent translator). NO GTK. Unit tests can be written for it.
- **`crates/zuki-ui/`** — widgets, dialogs, controller, smoke report. GTK-dependent.
  `window.rs` holds the controller; it is being split into child modules
  under `src/window/` (they see the controller's private fields via
  `use super::*`): `smoke.rs` = key injector + `zuki-smoke:` report
  (since refactor/window-smoke). Refactor steps are verified by a smoke
  matrix whose reports must stay byte-identical (normalize volatile
  fields: `parent_entries`, `noop_reloads`, `columns`, `status_info`).
- **`crates/zuki-fs/`** — filesystem IO, ops (copy/move/trash/...), watcher hook. Async via scheduler.
- **`crates/zuki-preview/`** — text, JSON, image (pixbuf), **PDF** (pdftoppm subprocess), **archive entry listing** + **compressed text** (system libarchive via own FFI, `src/archive.rs`), **video first frame** (GStreamer playbin + appsink, `src/video.rs`), **audio waveform** (GStreamer playbin + appsink + cairo, `src/audio.rs`), **font specimen** (`ttf-parser` + cairo, `src/font.rs`), directory listing.
- **`crates/zuki-search/`** — fd/rg wrappers, callable synchronously;
  streaming stdout with a hit cap (`max`) and a shared
  `&Arc<AtomicBool>` cancel flag (see Invasive Async section).
- **`crates/zuki-scheduler/`** — async job lanes & cancellation semantics.
  Since fix/stability: the worker wraps every job in `catch_unwind`
  (a panicking job degrades to `Outcome::Cancelled` + a `Finished`
  event, the worker keeps serving — a panic in a worker thread would
  abort the process), and `Scheduler::drop` cancels all pending work
  (queued tokens immediately, running jobs at the next chunk boundary
  via the `running: HashMap<JobId, CancelToken>` registry) before
  joining the workers, so app exit is prompt. Jobs observe cancellation
  only via `token.is_cancelled()` between chunks.
- **`crates/zuki-jump/`** — cwd walk; used by the jump prompt (`z`).
- **`crates/zuki-zoxide/`** — `zoxide query` wrapper.
- **`crates/zuki-config/`** — keymap loading (`data/keymap-default.toml`), optional
  yazi keymap import (best-effort: a broken import is skipped with an error
  diagnostic, since fix/keymap-config), key parsing, `config.toml` (`AppConfig`).

## Multi-Tab Architecture (`since feat/tabs`)

`AppState { tabs: Vec<TabState>, active_tab: usize, … }` with `Deref`/`DerefMut` to the active
tab — all `state.cwd`-style accesses land in the active tab. **Global fields** such as `yank`,
`show_hidden`, `sort_by`, `sort_order`, `status` live at the top in `AppState`. Tab titles
(`TabState::title()`): custom name > **trash label** (`y-tab-trash`, while the tab's cwd is
the trash `files` dir) > cwd base name > `/`. The trash flag is `TabState.trash: bool`
(per-tab, maintained by the UI in `apply_directory_batch`); an empty commit on `t r`
resets the automatic title. The smoke report's `tab_title=` prints this computed title.

**Doc-update obligation:** anyone who moves fields between tabs/global must document it here.

## Packaging (`since feat/packaging`)

See `packaging/README.md` (files and release steps). A release also needs
a `<release>` entry in `data/io.github.cit.Zuki.metainfo.xml` and the new
`pkgver` in `packaging/aur/PKGBUILD`. A new runtime tool or system library
must be added in four places: README table, PKGBUILD, `nix/package.nix`,
CI. The flake's `fileset` lists the source folders: a new top-level folder
needed for the build or tests must be added there.

## Internationalization (`since feat/i18n`)

All user-visible strings go through `zuki_core::i18n` (Fluent): `t0("y-key")`
or `t("y-key", &[("name", Value::str(..)), ("n", Value::num(..))])`. The
catalogs are `data/i18n/{en,de}/zuki.ftl`, embedded via `include_str!`.

- **New string = new key in BOTH catalogs.** Tests in `zuki_core::i18n` fail
  if the key sets or the `$placeholders` of a message differ.
- **`en` is byte-identical to the historical strings** — unit tests and the
  smoke report assert on them. Tests never call `i18n::init`; without it the
  translator is `en`.
- **A wrong/missing argument name renders the key itself** (`y-loading`)
  instead of a text. Argument names must match the `$placeholders`.
- **fluent-rs limits (fluent-bundle 0.16):** keys use hyphens (no dots);
  select expressions must be multi-line (newline after `->`) with an
  explicit `*[default]` variant; terms with arguments do not work — inline
  the plural select into the message or use the `y-count-*` messages.
- **Locale-independent tags** are passed for selects, the catalog picks the
  wording: `$verb` = `copy|move|trash|delete`, `$mode` = `trash|delete`,
  `$by` = `name|extension|modified|size`, `$order` = `asc|desc`,
  `$kind` = `dir|file`.
- **Do not compare against translated labels with literals** (e.g. the
  file info row `Type`): look them up via `t0(..)`.
- **Locale:** `language` in `config.toml` (`system|en|de`) wins over the
  environment (first set of `LC_ALL`, `LC_MESSAGES`, `LANG`); everything
  but `de` resolves to `en`. Resolved once in `main.rs` before the window
  is built.
- **Smoke tests assert English strings:** run them with `LC_ALL=C.UTF-8`
  (a `de` environment or `config.toml` would otherwise change `status=`).
  German check: a temporary `XDG_CONFIG_HOME` with
  `zuki/config.toml` → `language = "de"`.
- Not translated on purpose: CLI help, the window title, the
  `zuki-smoke:` report, and low-level error details passed through as
  `{ $error }` (OS errors, `fd`/`rg`/`zoxide` diagnostics, keymap parser).

## UI Conventions

- **Modal dialogs MUST use `adw::Dialog` (or AlertDialog) +** `present(Some(&window))`.
  Otherwise SwayFX dims the dialog and it appears unfocused. For `adw::Dialog` the signal
  is `connect_closed`, not `connect_close_request`.
- **`<C-n>`/`<C-p>` Emacs keys** in ALL modal dialogs/overlays (zoxide, Jump, Open-with,
  Tasks, Search) and globally in the `[mgr]` context as `arrow next/prev`.
- **Drag&Drop:** `gtk::DragSource` + `gtk::DropTarget(gdk::FileList)` per ListPage,
  installed directly after controller init in `build()`. Dragging out provides
  `text/uri-list` (marks > row under the mouse press > cursor, in that
  priority) — both controllers carry an `active_page` guard, the hidden
  background view must not start drags or accept drops (tab switch
  mid-drag). Dropping in is a **copy** of the dropped files into the
  current tab's cwd — routed through `run_paste` (same FileOps task as
  yank/paste: `copy_tree` so directory drops work, the main loop never
  blocks, skips/errors surface as toast + task record).
- **Zoxide prompt (`Z`, async since fix/ui-freezes):** `zoxide query
  --list --score` runs on a worker thread (120 ms input debounce, 20 ms
  mpsc poll, one generation id per query — superseded results are
  dropped): the subprocess must never block the main loop, the initial
  whole-database query is the worst case. **Cancellable (since
  fix/stability):** `query_list` streams stdout line by line (side
  thread + 20 ms poll) and takes a `&Arc<AtomicBool>` cancel flag — the
  UI holds one flag per query generation (`zoxide_active`), set on
  superseding query and on `connect_closed`, which kills the child
  within ~20 ms. Exit status is tolerated as before (error only with a
  stderr message), cancelled = `Err("zoxide query cancelled")`.
- **External commands (`spawn`/`shell`):** keymap actions `spawn <cmd>` and
  `shell [flags] <cmd>` run detached via `sh -c`. The command is built from the
  **unquoted tokens** (`shell_command_from_args` in `zuki-core::action`: flags
  filtered, the rest joined by single spaces) — the run string's quotes are
  keymap syntax, consumed at PARSE time (yazi parity: `"nautilus ."` is ONE
  token = command `nautilus .`). The RAW run string must NOT be fed to `sh -c`:
  it would leak the quotes (`sh -c '"nautilus ."'` = a command literally named
  `nautilus .` → rc 127, silently swallowed because stderr goes to `/dev/null`
  and the child is never waited for) — that was the `N`/nautilus user bug
  (fix/shell-quoted-command). To pass literal quotes to the inner shell, quote
  the WHOLE command as one token (`shell "sh -c 'echo $PWD'"`). `map_action`
  does not receive the command (4-argument signature, 9 tests) —
  `spawn`/`shell` are handled separately in `actions_from_binding`.
  Placeholders (CWD/PWD, SELECTED, CURRENT) are provided as the `sh -c`
  child's env vars `PWD`/`CWD`/`SELECTED`/`CURRENT` (`spawn_shell_command` +
  `shell_quote`); the shell expands them unquoted, which re-parses the
  `shell_quote`d `SELECTED`. Flags `--orphan`/`--confirm`/`--block`/
  `--no-args`/`--interactive` are filtered; v1: everything detached; bare
  `shell`/`--interactive` → `$` inline prompt (`PromptKind::Shell`,
  Enter=Commit, Esc=Cancel).
- **Key input (`zuki_config::key::from_keyval`):** the single translation
  point from GDK keyvals to yazi keys, used by the main `handle_key`.
  Modifier-only keyvals (Shift/Ctrl/Alt/Super/lock/level-shift keys)
  yield `None` and are ignored: on X11 a modifier arrives as a key press
  of its own, and treating it as a key would abort running sequences
  (`,` + `Shift+M` broke until `is_modifier_keyval` was added). The F-key
  range in `from_keyval` is `F1..=F35` = `0xffbe..=0xffe0` (real GDK
  layout): the modifier keyvals start right after at `0xffe1` (Shift_L)
  and every one of them is filtered by `is_modifier_keyval` — including
  Shift_Lock (`0xffe6`), which an earlier range ending at `0xffe7`
  silently mapped to an F key.
- **Touchpad swipe = history (`since feat/touchpad-swipe-history`):**
  two-finger swipes arrive as synthesized `A-Left`/`A-Right` key events
  (compositor behavior) and are bound in `[mgr]` to `back`/`forward`
  (same actions as `H`/`L`). Plain `<Left>`/`<Right>` keep their
  leave/enter meaning — the Alt modifier is what distinguishes a swipe
  from a key. Without the binding a swipe shows "No binding for A-Left".
- **File operation safety (since fix/data-safety, code review 2026-12-13):**
  `zuki_fs::copy_tree`/`move_entry`/`rename_entry` share these rules —
  keep them when touching the ops: target = source → copy makes a
  numbered copy, move/rename are no-ops (before: the "old target" = the
  source was deleted first); a directory into itself or a subfolder →
  `OpError::IntoItself`; overwriting goes through `replace_atomically`
  (old target renamed aside to `.<name>.zuki-replaced-<pid>-<n>`,
  removed after success, restored on failure); collision checks use
  `exists_nofollow` (a dangling symlink counts as occupied — `fs::copy`
  would write through it); FIFOs/sockets/devices → `OpError::SpecialFile`
  (opening a FIFO blocks forever); directory copies take the source
  listing before the first write. Trash = `zuki_fs::move_to_trash` with
  **no** permanent-delete fallback (`y-err-trash-failed`). Compress never
  deletes: an occupied archive name gets `base-N<full ext>`
  (`a-1.tar.gz`, `free_archive_path`) and the tools get the full output
  path. Archive tools run with stdin closed (an encrypted archive must
  fail, not wait for a password) and a 10-minute backstop; 7z takes
  `-o<dir>` glued (separate `-o` failed every 7z/RAR extraction) and
  `--` before the archive. Toasts are `use_markup(false)` (titles carry
  raw file names; libadwaita parses markup by default) — task-manager
  labels DO render markup, keep `markup_escape_text` there.
  **Reload semantics (core):** `DirectoryLoaded` for the current cwd
  without a pending navigation is a reload and keeps the filter, the
  marks (remapped by path) and the visual anchor (by path, else clamped);
  a navigation clears all three. `reload_target()` = pending navigation
  target or cwd — `reload_effect()` and the UI's `RefreshActiveTab` use
  it (reloading the old cwd during a pending navigation left a tab stuck
  in "Loading…").
- **Rename (`r`):** the reducer validates the new name — empty, `/`
  separators and the literal names `.`/`..` are rejected
  (`y-invalid-name`): `.`/`..` resolve OUTSIDE the entry's parent
  directory (a force overwrite would have deleted the target directory).
  Unit-tested in `zuki_core::state` (since fix/security-review, see
  `docs/SECURITY-REVIEW.md` SR-1).
- **Compress/Extract (`ca`/`cx`):** yazi parity: **Enter on an
  archive** (`.zip`/`.tar*`/`.7z`/`.rar`/`.gz`/`.xz`/`.zst`/`.bz2` — detection
  via `zuki_core::ArchiveKind::detect`) triggers `Effect::Extract`, not `Open`
  (Open Table behavior of yazi 26.x). `cx` triggers the same action explicitly;
  `ca` opens the compress name prompt (`PromptKind::Compress`, prefix
  `C`, default = cursor file name **without** extension via
  `default_compress_name`, preselected). Compress sources = `focused_paths`
  (Marks > Visual > Cursor) → **one** archive in the cwd, format from the
  extension; without extension, `.zip` is appended (`ensure_archive_ext`).
  Pure file compression (`gz`/`xz`/`zst`/`bz2`) only with exactly one file;
  directories are rejected. Extraction per yazi-`tidy`: first into the temp
  directory `.zuki-extract-<pid>`; a single entry → rename (collision → `-1`, `-2`, …
  with extension); multiple → directory `trim_archive_ext(archivname)`,
  doubly wrapped tar compression (`a.tar.gz` → `a.tar`) recursively (max 8).
  Both run as FileOps tasks (`run_compress`/`run_extract`); reload via
  FS watcher + `ReloadDirectory`. Keymap actions: `compress` →
  `Action::CompressPrompt`, `extract` → `Action::Extract`.
  **Security hardening (`since fix/security-pass`):** the extraction
  temp dir is created exclusively (`create_dir` = atomic collision
  check for parallel FileOps tasks) and mode 0700; on failure every
  temp dir created (including the inner ones of the wrapped-tar loop)
  is cleaned up. Before any extraction `validate_entries` lists the
  archive header-only (`unzip -Z1` / `tar -tf` / `7z l -slt`, parsed
  by `parse_7z_listing`) and **rejects entries with a `..` component**
  (path traversal; leading slashes are tolerated — the tools strip
  them). Symlink entries: a full symlink-escape review (2026-11-28,
  see `docs/SECURITY-REVIEW.md`) **empirically verified** GNU tar and
  UnZip refuse extraction of a member path that goes through an
  extracted symlink member (the payload is built with Python
  tarfile/zipfile and reproduced the check in both tools); 7-Zip
  26.06 follows links on ADD (cannot create such members locally),
  extraction-side behavior for foreign archives is a documented
  residual risk (SR-4). A symlink target that merely points outside
  is legitimate (e.g. venv archives) and kept. `compress` refuses
  when the archive name equals one of its sources (it would delete
  its input and then read its own growing output — an unbounded loop
  for gzip-style formats), refuses source names starting with `-`
  (zip/7z would parse them as options; tar is additionally guarded
  with `--`), and `run_with_stdout` has a 10-minute backstop timeout
  and removes the partially written output on failure.
 - **Archive preview (`zuki-preview/src/archive.rs`, ADR-0002 §5, FR-PRV-006):**
   container archives (zip/tar incl. all compression layers/7z/rar) render an
   **entry list** instead of a hex dump, via the system libarchive with an own
   thin FFI over the stable `archive_read_*` API (`libarchive2` rejected:
   CMake bundling). Dispatch in `preview_path` sits **after PDF, before the
   text/binary branch** — archives are full of NUL bytes. Listing is
   header-only (`archive_read_next_header`, no extraction), stops after
   `max_archive_entries`+1 entries (truncation → `y-preview-archive-capped`
   note; the true total is unknown by design, so no "N more entries"), and
   any error (unknown format, corrupt file, `> max_archive_bytes`)
   returns `None` → the existing binary/text fallback, never an empty preview.
   Two empirically found libarchive traps: the **public** `ARCHIVE_EOF` is
   **1** (not -1, see `archive.h`), and `archive_read_open_fd` must use a real
   block size (`READ_BLOCK_SIZE = 10240`) — with `0` the format detection
   breaks (the 7z reader runs first). Unit-test fixtures are hand-rolled
   (ustar byte stream, stored-deflate gzip member, stored zip), no external
   tools.
- **Video preview (`zuki-preview/src/video.rs`, ADR-0002 §6, FR-PRV-007):**
  video containers (mp4/mkv/webm/avi/…, detection by extension in
  `has_video_extension`; **`.ts` deliberately excluded** — TypeScript
  collision; audio extensions out of scope) render the **first frame** as
  image plus duration/resolution in the subtitle. GStreamer `playbin`
  (LGPL, ffmpeg NOT linked) with the `video-sink` property set to an
  `appsink` whose caps force `video/x-raw,format=RGB,width=(int)[1,2560]` —
  playbin's internal converter negotiates it, so no custom sink bin is
  needed (the spike needed a ghost pad there: an unconnected sink bin pad
  hangs pad negotiation). The probe runs on a dedicated worker thread with
  its own `glib::MainContext` pushed as thread default
  (`MainContext::with_thread_default`, RAII) because GStreamer schedules
  async state changes on the thread-default context; a deadline
  `timeout_source_new` (5 s) quits the `MainLoop`, a bus watch quits on
  Error/EOS — **`bus.add_watch_local`** on the worker's thread-default
  context (since fix/preview-robustness; the former
  `bus.connect_message` never fired without `add_signal_watch()`, so
  every corrupt/undecodable file waited out the full 5 s — the corrupt
  tests now assert < 2 s), the appsink callback quits on the first *visible*
  `pull_sample()`. The probe seeks to the **middle** of the video
  (`preview_seek_time`, 50 % of the duration — a middle frame is
  (nearly) always visible content, so leading black intros, fade-ins
  and camera warmup simply do not matter; unknown duration → no
  seek) and keeps waiting for a non-black frame (sparse
  mean-luminance check in `is_mostly_black`, threshold 16) up to 3 s
  of stream time past the seek (decoder warmup); the wait is measured
  relative to the seek target, which the callback reads from an
  `AtomicU64` (default 0 → absolute 3 s from stream start). The latest
  frame is kept as a fallback for EOS/deadline exits, so a black-only
  stream still yields an image instead of a hex dump. The duration is
  queried only after a `state(500 ms)` transition wait — the query
  races the async Playing transition otherwise and returns None.
  Regression fixtures: `video-black-start.mp4` (2 s black + testsrc)
  and `video-long-intro.mp4` (4 s black + testsrc). The caller waits
  `recv_timeout(8 s)` on an mpsc channel and **joins the worker only
  when it answered** (since fix/preview-robustness): then it is done and
  the join reaps it and its GStreamer resources; a worker that missed
  the timeout is stuck (plugin deadlock) and is detached — joining it
  would block the preview lane forever. RGB frames without a `stride`
  caps field (raw caps never carry one) use `rgb_row_stride`: rows are
  padded to a multiple of 4 bytes (854 px → 2564, not 2562 — the old
  `width * 3` sheared such videos; fixture `video-854-bars.mp4`, SMPTE
  bars must stay vertical). The worker body is wrapped in
  `catch_unwind` (a panic degrades to the default probe result);
  panics inside GStreamer-called-back closures are impossible by
  construction (the callback bodies stay panic-free — an unwind
  crossing C frames would abort). Frame → `gdk_pixbuf::Pixbuf::from_mut_slice`
  (RGB) → same pixel budgets as images via `target_dimensions`
  (scale_simple). Any failure (init, missing decoder, corrupt file,
  timeout, oversized `> max_video_bytes` = 16 GiB) returns `None` → binary
  fallback. The fixture test
  (`spikes/preview-backend/fixtures/generated/video-1080p.mp4`, tracked)
  is **soft-skipped on the result**: if the probe returns `None` (no
  H.264 decoder element such as `openh264dec`/`avdec_h264` installed),
  it prints a note and accepts the fallback — factory-name checks are
  unreliable (the `openh264` plugin name is not an element factory).
  glib-0.22 API gotchas: `MainLoop` has no `iterate` (use `run` +
  `timeout_source_new(...).attach(ctx)`), the timeout closure returns
  `glib::ControlFlow`, `Structure::get()` is by-value,
  `Element::state(timeout)` (not `get_state`), `bus.connect_message(None, f)`.
  Video-caps fields (width/height/stride) are G_TYPE_INT (i32), so the
  u32 read fails — read i32 (see `caps_dimension`). The playbin URI goes
  through the plain `uri` string property, NOT `URIHandler::set_uri`:
  in the full app process the GType interface check
  `g_type_is_a(GstPlayBin, GstURIHandler)` returns false even though both
  types are registered, which would break every dynamic interface cast.
 - **Audio preview (`zuki-preview/src/audio.rs`, `since feat/audio-preview`):**
   audio containers (mp3/wav/wave/flac/ogg/oga/opus/m4a/m4b/aac/mka —
   detection by extension in `has_audio_extension`; **`.ts` deliberately
   excluded** — TypeScript collision, same rule as video; MIDI stays out
   — it carries no samples) render a **waveform** image plus duration in
   the subtitle instead of a hex dump. Same GStreamer machinery as the
   video probe: `playbin` with the `audio-sink` property set to an
   `appsink` whose caps force `audio/x-raw,format=S16LE,channels=(int)1,
   rate=(int)[1,192000]` (playbin's converter resamples/converts;
   little-endian makes the sample read endianness-independent), worker
   thread with its own `glib::MainContext` + deadline source + bus watch
   (Error/EOS quit). Only the **first 5 s of stream time** are captured
   (`WAVE_WINDOW_MS`, `sync(false)` → faster than real time). The peak
   buckets are **pre-sized to the full window BEFORE playback starts**:
   a short file is decoded during the 500 ms state-transition wait, and
   the streaming-thread callback must never see an empty vec — samples
   arriving before a later resize are dropped (flat-line race found via
   screenshot review). Inside a buffer the time must **advance sample by
   sample** (a buffer covers a span of stream time; mapping the whole
   buffer to its start pts spikes one bucket and leaves the rest silent;
   no-pts streams fall back to the running sample count). The duration is
   queried after the state wait; a track shorter than 5 s is folded back
   to its real duration in `audio_preview` (`downsample_peaks`, max over
   overlapping time ranges). `ProbeResult.received` is the
   "did we get audio" sentinel — buckets alone cannot signal it
   (pre-sized): zero samples (no decoder, bus error, no audio track,
   corrupt file) → `None` → binary fallback. Rendering: centered bar
   waveform on a transparent 1024×360 `ARgb32` cairo canvas (ink follows
   the color scheme via `dark: bool`, `Antialias::Good` grayscale, same
   unpremultiply + top-anchored Picture as the font specimen). Subtitle:
   `y-preview-audio` (`{ $format } · { $duration } · { $size }`) /
   `y-preview-audio-noduration` (both catalogs). Cap
   `max_audio_bytes` = 16 GiB.
 - **Font preview (`zuki-preview/src/font.rs`, `since feat/font-preview`):**
   TrueType/OpenType files (`.ttf`/`.otf`/`.ttc` by extension) render a
   **specimen sheet** instead of a hex dump: family name large, then
   alphabet, digit/symbol and pangram lines, each auto-shrunk to fit the
   canvas width. `ttf-parser` (pure Rust) parses the file — `Face::parse`
   with `index = 0`, which also covers TTC collections (first face) — and
   cairo rasterizes the glyph outlines onto a 1024×600 transparent
   `Format::ARgb32` `ImageSurface`; no fontconfig, no subprocess, nothing
   is written to a system font directory (the file is only read). Glyph
   outlines come from an `OutlineBuilder` implementation that emits cairo
   path commands (quadratic segments are converted to cubics:
   c1 = p0 + 2/3·(p1−p0), c2 = p2 + 2/3·(p1−p2)); advances from
   `glyph_hor_advance`, characters without a glyph get a 0.6 em slot and
   are drawn as empty boxes (missing-glyph indicator doubles as a
   coverage readout). Dispatch sits **after video, before the
   text/binary branch**; any failure (unsupported format such as WOFF,
   corrupt data, `> max_font_bytes` = 32 MiB) returns `None` → binary
   fallback, the archive-preview contract. cairo-rs gotchas: image
   surfaces store each pixel as a **32-bit word** — `ARgb32` is
   B,G,R,A on little-endian with **premultiplied** alpha (stride =
   width * 4), while the `MemoryTexture` path expects straight
   (non-premultiplied) R,G,B,A (`R8g8b8a8`) — swap byte order and
   unpremultiply partially covered pixels; and
   `ImageSurface::data(&mut self)` **refuses** with
   `BorrowError::NonExclusive` while the surface refcount is above 1, and
   `Context::new` references the surface — so the context is scoped in a
   block and dropped before reading the pixel buffer. `ttf-parser`'s
   `Names::get(index)` indexes the name records **positionally**, not by
   name ID — family/subfamily are found by scanning the records'
   `name_id` (typographic id 16 preferred over legacy id 1; subfamily
   "Regular" is suppressed). The subtitle is `y-preview-font`
   (`font · { $family } · { $size }`). The canvas is **transparent**
   (`ARgb32`, no sheet paint) so the preview pane's own themed
   background shows through and the specimen always matches the window
   color exactly; only the ink follows the effective color scheme —
   `preview_path` takes a `dark: bool` (UI state, like `show_hidden`),
   captured from `adw::StyleManager::default().is_dark()` when the
   preview job is submitted: light = dark ink, dark = light ink.
   Antialiasing is set explicitly to `Antialias::Good` (grayscale):
   cairo's `Default` may pick subpixel (LCD) rendering on 3-channel
   targets, which fringes glyph edges blue/green/red. Runs
   synchronously in the preview lane (CPU rendering only, no GL —
   worker-thread safe). Test fixture:
   `spikes/preview-backend/fixtures/generated/test-font.ttf` (tracked;
   generated by the tracked `test-font.py` via fontTools, family
   "Test", covers A–C/a–c, 0–9, space; the pangram rows exercise the
   missing-glyph boxes). The preview pane's `gtk::Picture` is
   **top-anchored** (`vexpand=false`, `valign=Start`) for ALL image
   previews (since fix/font-preview-top): the pane is tall, so a
   `ContentFit::Contain`-scaled wide/short canvas would otherwise
   float vertically centered with large empty margins (the font
   specimen was only half-readable); top-left matches the text
   preview's reading direction.
  - **Compressed text preview (`zuki-preview/src/archive.rs`, `since feat/compressed-text`):**
    compressed single-file streams (`.gz`, `.zst`/`.zstd`, `.xz`,
    `.bz2`, `.lz4`, `.lzma`, `.z` — extension gate, codec labels
    gzip/zstd/xz/bzip2/lz4/lzma/compress) render the **decompressed
    payload as highlighted text** instead of a hex dump of the
    compressed bytes. The language comes from the inner name
    (`language_for(&path.with_extension(""))`: `notes.log.gz` → `log`,
    `README.md.zst` → markdown); always `PreviewMode::Text` (no JSON
    pretty-print), dispatch after the font preview and **before** the
    JSON/text-binary branch (real containers like `.tar.gz`/`.zip`
    are caught by `archive_preview` even earlier). Decompression
    reuses the same libarchive FFI but opens via `open_raw_stream`:
    `archive_read_support_format_raw` +
    `archive_read_support_filter_all` — libarchive is a pure
    decompression pipeline, the payload comes back as one entry.
    **`archive_read_support_format_all` must NOT be used for this
    path:** it does not register RAW, and its mtree format reader
    bids on the *decompressed* stream — `detect_form` accepts any
    short, mostly-printable line-oriented text (one line + EOF is
    enough) and then FATALs on the parse ("Missing type keyword in
    mtree specification"); observed on libarchive 3.7 with one-line
    gzip payloads. Consequences: a container compressed inside these
    streams (a tar named `foo.gz`) is NOT recognized as a container
    here — the RAW reader hands back the decompressed tar bytes and
    the **NUL-byte check** in `compressed_text_preview` rejects it
    (→ hex dump); same for compressed binaries. Corrupt/unreadable
    streams and empty payloads → `None` → hex dump. Cap
    `max_compressed_bytes` (default 4 GiB); truncation is capped read
    + one probe byte (`truncated` flag →
    `y-preview-compressed-truncated`, en "truncated" / de
    "abgeschnitten"). Subtitle `y-preview-compressed`
    (`{ $lang } · { $codec } · { $size }`). The gzip filter
    transparently concatenates members, so multi-member gzip is one
    continuous stream (documented, tested). Test fixtures are
    hermetic: hand-rolled stored-deflate gzip members (`gzip_store`
    helper, header + block + CRC32 table) in both test modules; the
    zstd test soft-skips without the `zstd` CLI (same pattern as
    poppler/GStreamer). 13 tests total (6 `archive.rs`, 7 `lib.rs`).
 - **File info (`i`):** zuki's own (yazi 26.x has no fileinfo feature, only
  `mediainfo` as an Open action for media). `Effect::FileInfo { paths }` with
  `focused_paths` (Marks > Visual > Cursor, like Compress/Remove): **1 entry**
  → detail dialog (Type, MIME via gio, Mode rwx+octal incl. suid/sgid/sticky,
  Owner/group via /etc/passwd+group parsing with numeric fallback,
  Size or entry count for directories, Modified/Created, hard links >1, inode,
  path; symlink target + target type/dangling). **>1 entries** → combined
  info (yazi parity: `Entries`, `Of which` kind breakdown, `Total size` only
  regular files, `Unreadable` on errors) via `common_rows` (one
  `symlink_metadata` per path, no owner parsing with many marks).
  Facts are fetched asynchronously in the FileOps lane (`WorkerMsg::FileInfo { paths, rows }`),
  race guard on the whole path vector (dialog gone/replaced → discarded).
  Pure formatting (`format_mode`, `format_unix_time(_at)` via the `time` crate —
  `format_description!` only knows component names, no %-codes) lives in
  `zuki_core::fileinfo`.
- **Trash bin (`g t`, `E` — v1):** flat, non-navigable view of the freesktop
  trash `files` dir (`zuki_fs::trash`: root read from `XDG_DATA_HOME` (absolute
  only) / `HOME` **at call time** → smoke overrides work via env; the `*_in`
  variants take an explicit root and carry the testable logic).
  `Action::TrashBin` (keymap `plugin trash`) → the UI resolves the path
  (core stays filesystem-independent), creates the dir if missing (an empty
  trash is browsable), and loads it like any other directory. While
  `state.trash` is set, `run_action` intercepts `Action::Enter`/`Open` →
  `Action::Restore` (focused paths; empty focus → `y-nothing-to-restore`
  status), and `RemoveRequest` is forced `permanently` (trashing a trashed
  entry is nonsense). `E` = `empty_trash` → `Action::EmptyTrashRequest` →
  confirmation dialog (count freshly from the trash dir — never
  `state.entries`; empty → `y-trash-empty` status, no dialog) →
  `Action::EmptyTrash`. Both run as FileOps tasks (`run_restore`/
  `run_empty_trash`): toast + `ReloadDirectory` of the trash view.
  `.trashinfo` rules: percent-encoded `Path=` (relative → against HOME;
  invalid sequences kept verbatim), `DeletionDate=` ignored; the original
  parent dir is used only when it exists, is a directory, and is **not
  inside** the trash root / not the files dir itself (otherwise fallback =
  home). Values containing `..` components are rejected as a whole
  (crafted `.trashinfo` with percent-encoded `../` chains would let a
  restore write outside the original location — `parse_trashinfo`
  returns None → fallback dir; unit-tested). Same-kind name
  collision → `-1`, `-2`, … via `unique_path_with_kind`
  (`pub(crate)` in `archive.rs`). Restore = `std::fs::rename`
  (cross-device → io error, no copy fallback in v1) + best-effort
  `.trashinfo` delete. Window title, path label and tab title show
  `y-tab-trash` instead of the raw path.
- **Jump to newest (`g n`):** `Action::JumpNewest` moves the cursor to the
  visible entry with the newest `modified` time (mtime); the active sort
  order is deliberately ignored. Ties keep the first entry in list order
  (strict `>`); entries without an mtime are skipped. If no visible entry
  has an mtime, the status `y-jump-newest-none` is shown (empty listing →
  no-op like `g g`). No I/O, no effect — pure reducer logic; the keymap
  action is `jump newest`.
- **Paste focus (`since feat/paste-focus`):** after a paste task
  (`p`/`P`, and drop-in which routes through `run_paste`) finishes, the
  pasted entries become the selection and the cursor moves to the first
  one in visible order — Nautilus/Explorer semantics (deliberate
  extension beyond yazi, which keeps the cursor in place). The FileOps
  task collects the ACTUAL destination paths returned by `copy_tree` /
  `move_entry` (collision `stem_N.ext` renames, `force` overwrites) and
  sends `WorkerMsg::PasteFocus { path, targets }` right before the
  `ReloadDirectory`. The controller holds it in `pending_paste_focus`
  and `apply_directory_batch` consumes it when the reload batch for
  that directory lands, guarded on `path == dst == state.cwd` (user
  navigated away → dropped). The mapping is the pure, unit-tested
  `zuki_core::state::paste_focus` (entry-space `selected`
  BTreeSet + visible-space cursor). Failed sources are not focused; an
  all-failed paste leaves the selection untouched (`paste_focus`
  returns `None`).
- **Clipboard copy (`c c`, `c C`, `c d`, `c D`, `c f`, `c n` — since
  feat/copy-clipboard):** yazi `copy <type>` parity. The reducer builds the
  text **purely** in `zuki_core::clip::clip_text` from `focused_paths`
  (Marks > Visual > Cursor) — one line per entry, `\n`-separated, no
  trailing newline. Types: `path` (absolute path), `url` (percent-encoded
  `file://` URL — own encoder, same rule as the video preview),
  `dirpath`/`dirname` + `dirurl` = the directory **containing** each entry
  (yazi semantics — for a directory entry that is its parent); entries
  without a parent (the root) are skipped and if nothing is left the cwd
  is copied (yazi fallback for an empty selection); `filename` (name),
  `name_without_ext` (`file_stem` — dotfiles keep their full name).
  `Effect::CopyText` → the UI writes `gdk::Clipboard` (X11/Wayland
  transparently) and reads the text back **asynchronously** into
  `clipboard_text` (clipboard reads are async on both systems, so the
  smoke report's `clipboard=` is populated one event after the `c …`
  key; newlines are escaped in the report to keep it single-line).
  Status `y-copied` (n = lines actually copied), `y-nothing-to-copy`
  when empty. **Wayland gotcha:** wlroots rejects
  `wl_data_device.set_selection` whose serial was never given to the
  client — GDK sends the serial of the last *real* input event, and
  smoke-key injection is in-process, so a synthetic `c c` under
  Wayland writes nothing to the compositor's clipboard while the
  `clipboard=` read-back (served by GDK from its local content
  provider) still shows the text and lies. Verify Wayland delivery
  externally: `wl-paste` while the instance is alive, with real keys
  (e.g. `ydotool key -d 300 46:1 46:0 46:1 46:0` for `c c`). The
  report's `backend=` field (normalized to `x11`/`wayland` — GDK
  reports the X display string `:0` on X11) tells which clipboard
  world the write went to; X11 (XWayland) and Wayland clipboards are
  separate, the usual cause of "status says copied, paste is empty" —
  check the launcher terminal's `WAYLAND_DISPLAY`.
- **Syntax highlighting in the preview (`since feat/syntax-highlighting`):**
  the preview pane is a `sourceview::View` + `sourceview::Buffer`
  (GtkSourceView 5, system package `gtksourceview5` — CI installs it;
  the look is unchanged: monospace, non-editable, no wrap).
  `show_preview` resolves `Preview.language` — a **GtkSourceView
  language id** straight from `zuki-preview::language_for` (extension
  map covering ~60 extensions + special file names like Dockerfile,
  Makefile, CMakeLists.txt, .bashrc, .env — the ids are validated
  against the installed GtkSourceView database, and unit-tested) —
  via `LanguageManager::default().language(id)`. Unknown ids or
  `None` pass `None` and the buffer stays plain — the call is made on
  every preview, so a language from a previous preview is always
  reset. The resolved id (or `none`) goes into the smoke report as
  `highlight=`. The subtitle shows the same id.
  **Style scheme:** the buffer's background and token colors come from
  the GtkSourceView *style scheme*, and the default scheme is light —
  on a dark theme the preview pane would be a white box.
  `apply_preview_style` therefore always applies the scheme matching
  the effective libadwaita color scheme (`StyleManager::is_dark()`):
  `Adwaita-dark`/`Adwaita` preferred, `classic-dark`/`classic` as
  fallback (`preferred_scheme_id`, pure + unit-tested). It runs for
  every preview and on live theme switches via
  `StyleManager::connect_dark_notify` (weak + `try_borrow_mut`).
  The applied scheme id is in the smoke report as `highlight_scheme=`.
  Highlighting runs on the UI thread over the already display-truncated
  text (≤ 512 KiB) — keep it that way; SourceView's regex highlighting
  is fast enough for that size.
- **Preview seek (`J`/`K`, yazi parity — since feat/preview-seek):**
  the yazi `seek N` action was a keymap placeholder that reported
  "Not implemented" — now `J`/`K` (`seek ±5`) scroll the TEXT preview
  by N lines. `Action::Seek` → `Effect::Seek` (the preview widget is
  UI-owned, so the core only forwards the amount — no state change).
  The scroll step is N × one text line from the view's font metrics
  (`preview_line_height`: Pango metrics height rounded to whole pixels
  like the layout's rows, plus the view's line spacing). Not from
  `line_yrange` (the former way): right after new text is set the
  layout is not validated yet and line 0 measured ~640 px — a `J` then
  jumped to the end of the file (found through the auto-refresh smoke,
  ~1 run in 5 on main).
  Other IMAGE previews are a silent no-op (nothing to seek, like yazi).
  **PDF pages (since feat/pdf-seek):** on a PDF preview `J`/`K` turn
  ONE page per key press (yazi parity: its pdf previewer clamps the
  seek units to ±1), clamped to the document. `Preview.pdf`
  (`PdfPage { page, pages }`) carries the page actually rendered;
  `preview_path_page(.., page)` renders a given page (`preview_path` =
  page 1) and clamps it via `resolve_pdf_page` — without a page count
  (`pdfinfo` failed) only page 1 is rendered, because pdftoppm fails
  past the end and would drop to the hex dump. The UI keeps the
  position in `preview_pdf`, advanced optimistically in `seek_preview`
  (pure target: `pdf_seek_target`) so quick repeated presses keep
  counting, and re-requests via `request_preview_page(Some(page))`,
  which leaves the current page on screen until the new one arrives
  (no loading flicker). A regular `request_preview` (cursor move,
  real reload) resets to page 1. The subtitle keys
  `y-preview-pdf`/`y-preview-pdf-paged` take a `$page` argument.
  Smoke report: `preview_scroll=` (text-preview vadjustment value,
  `<none>` on the image page) and `pdf_page=` (`page/pages`, `<none>`
  when the preview is not a PDF). The help dialog also scrolls on shifted
  `J`/`K` (see its bullet) so the yazi seek keys don't leak through
  there.
- **Context menu (right click, `Shift+F10`/Menu key — since feat/context-menu):**
  the pure part lives in `zuki_core::context_menu`: `context_menu(state,
  target)` yields the sections (`MenuTarget::Item` / `Background`),
  `command_action` maps a `MenuCommand` to the core `Action` (`None` for
  `Rename`/`NewEntry`, whose prompts live in the UI:
  `open_rename_prompt`/`open_create_prompt`, shared with `r`/`a`), and
  `prepare_item_target` applies the Nautilus selection rule (right
  click inside the marks/visual range keeps them, elsewhere drops them
  and moves the cursor; status reset to "Selection cleared"). Item
  menu: Open / Open With… / Extract Here (single cursor entry; no Open
  With for directories, Extract only for archives), Copy / Cut / Paste
  (Paste only with a yank), Rename… (single) / Compress…, Copy Path /
  File Info, Move to Trash… / Delete Permanently…; trash view: Restore,
  Copy Path / File Info, Delete Permanently…. Background menu: New File
  or Folder… (+ Paste), Show/Hide Hidden Files; trash view: Empty
  Trash…. UI: a `GestureClick` (button 3) per ListPage (active-page
  guard) finds the row via `row_position_at` (pick + walk up to the
  `ROW_POS_KEY` qdata); `gtk::PopoverMenu` from a `gio::Menu` whose
  items target `win.ctx-run(id)`, which calls `run_context_command` →
  `run_action` (= the key-binding path: confirm dialogs and trash-view
  interception included). The popover is parented to `list_stack`
  (point translated from list-view coordinates) and unparented in an
  idle after `closed`. Smoke: `<S-F10>` opens the item menu; report
  fields `context_menu=item|background|<none>` and `context_items=`
  (sections `|`, ids `,`); the injector closes on Esc and activates the
  n-th item on a digit 1–9 through the real `win.ctx-run` (smoke-only).
  **Must run with `GDK_BACKEND=x11`:** on Wayland the compositor
  dismisses a popup that was not triggered by a real input event, so a
  smoke-injected `<S-F10>` closes again within ~0.7 s. **Deferred
  popup (since feat/ui-polish):** `popover.popup()` runs from a
  default-idle source, not right away. GtkMenuSectionBox shows the
  separators between sections from its own idle (priority DEFAULT,
  `gtkmenusectionbox.c`) after the model is bound; popping up at once
  measured the menu without them, and GTK never grows an open popup
  (`gtkpopover.c` presents at the natural size and only expects the
  compositor to shrink it) — every menu came out ~13 px per separator
  too short and scrolled (the "302 px cap" once blamed on Xvfb was
  exactly this, and the user saw it on SwayFX too). The idle checks
  that the popover is still `context_menu`'s (else it unparents it).
- **Mouse multi-selection (since feat/mouse-multiselect):** Ctrl+click
  toggles a row's mark, Shift+click marks cursor..=row; both move the
  cursor there. Pure part: `zuki_core::mouse::apply_click` (commits an
  active visual range first; returns the entries indices whose mark
  changed, `None` off the list). Deliberate GNOME difference: a plain
  click keeps the marks and Shift+click ADDS the range — marks are the
  same persistent set `Space`/`v` fill and a stray click must not wipe
  them (`Esc` clears). UI: the existing row `GestureClick` (button 1)
  reads `current_event_state()` on press (n_press 1) and calls
  `mouse_select` (patches only the changed rows via
  `patch_row_selection`); the press is NOT claimed, so the list's own
  release-time selection (same row) and drag-out keep working. Not
  smoke-injectable (mouse); verified with `xdotool` clicks under
  Xvfb (`GDK_BACKEND=x11`, `keydown ctrl` / `click 1`).
- **UI polish (since feat/ui-polish):**
  - **Sticky errors:** a reload (core `DirectoryLoaded` without a pending
    navigation; UI `is_reload` in `apply_directory_batch`, same
    definition — NOT the watch-only `in_place` flag, a task's
    `ReloadDirectory` is not in place) keeps an `Status::Error`; a
    navigation or a status-setting action replaces it. Before, the
    failing task's reload overwrote its own error right away.
  - **Error lists in toasts** name files by `display_name` (file name),
    not the full path, which pushed the actual error out of the line.
  - **Mouse:** side buttons 8/9 = `Back`/`Forward` (window-level
    capture `GestureClick`, button 0; every other button is DENIED so
    it never competes with normal clicks; skipped while a dialog is
    open). Middle click on a folder = `Action::TabOpen(path)` (new tab
    at that folder, activated); on a file nothing. Verified with
    `xdotool click 2/8/9` under Xvfb (not smoke-injectable).
  - **Context menu shows keys:** `menu_accel` finds the single-key
    `[mgr]` binding that runs the command (`context_menu::binding_runs`
    — same mapping as dispatch via `actions_from_binding`; Rename/New
    by action name) in the LOADED keymap, skipping shadowed bindings,
    and sets the `accel` attribute. Upper-case letters are rendered
    `Shift+<lower>` (GTK draws every letter upper-case, `o`/`O` looked
    identical). Key sequences (`c a`, `c c`) cannot be accelerators and
    are omitted.
  - **Status bar facts** (`info_label`, left of the version): marked
    file size (folders counted, not walked: `(+ N folders)`) and the
    free space of the cwd's file system (`query_filesystem_info_async`
    on every applied listing, dropped if the cwd changed meanwhile).
    Pure text: `status_info_text` (unit-tested). Smoke: `status_info=`.
- **Preview robustness (since fix/preview-robustness):** the text/binary
  branch reads `BINARY_SNIFF_BYTES` (8 KiB) first and returns the hex
  view when it holds a NUL — binaries are no longer read up to the
  16 MiB text limit per cursor move. `sniff_image` accepts an ISO-BMFF
  `ftyp` box only with an image major brand (`is_image_brand`: avif,
  heic, mif1, …) — mp4/mov/m4a were read whole into the pixbuf loader
  first. `render_pdf_page`'s temp dir is a `RemoveOnDrop` guard (an
  early return — pdftoppm missing — left `zuki-pdfpreview-*` in /tmp;
  test `tests/pdf_tool_missing.rs`, own binary because it changes
  `PATH`). `pdf_page_count` drains pdfinfo's stdout on a thread (huge
  metadata filled the pipe → timeout) and every subprocess error path
  reaps the child. libarchive: `ARCHIVE_WARN` counts as success
  (`succeeded()`), `ARCHIVE_RETRY` is retried — per archive.h; not
  reproduced as a user-visible bug (a non-ASCII zip name does not warn
  on libarchive 3.7). Not done yet: a time/decompressed-bytes budget
  for listing big compressed tars, a decompression-bomb guard for PNG.
- **UI robustness (since fix/ui-robustness):** an `EventControllerFocus`
  on the location entry clears `location_active` on `leave` (focus moves
  anywhere else) and reverts the text — before, a mouse click after
  Ctrl+L left the flag set and every key was typed into the hidden
  entry (xdotool: `jj` landed in the bar, cursor stuck). "In place" is
  tied to one listing run: `load_directory` moves
  `pending_reload_in_place` into `in_place_generation` (and resets
  `drag_press_pos`); `apply_directory_batch` treats the batch as in
  place only if its generation matches — a failed or superseded reload
  no longer leaks into the next navigation. The 8 ms worker poll uses
  `try_borrow_mut` (busy → next tick). Closing the search dialog removes
  a still-pending debounce source and the zoxide close bumps the query
  counter, so no fd/rg/zoxide is spawned after the close (fake `fd`
  logging its start: 1 call before, 0 after). Not changed on purpose:
  the strong `Rc` clones in widget signal closures (reviewed as a
  "cycle"): they are the controller's only owners besides `build()`'s
  local, and GObject destroys signal handlers on dispose, so the cycle
  breaks when the window goes away — making them weak would drop the
  controller right after `build()`.
- **Core/infra robustness (since fix/core-robustness):**
  - `set_filter` keeps the cursor ENTRY (by name); when it is filtered
    out the cursor goes to the nearest visible entry BEFORE it (a clamped
    position landed on an unrelated file). Esc-clearing a filter goes
    through `set_filter` (it only clamped). The visual anchor follows
    its entry across filter changes; filtered out → visual mode ends.
  - zuki-search / zuki-zoxide read child stdout as byte lines + lossy
    UTF-8 (`lines()` stopped at the first non-UTF-8 line → child killed
    → whole search "failed"); at EOF the child may exit on its own
    (`finish_child`, ≤ 2 s) so its real status is reported instead of
    the SIGKILL of the old kill-first. `fd -- <query>` and `zoxide
    query … -- <keywords>` (a leading `-` was an option: `-H` searched
    everything). Non-UTF-8 FILE NAMES still come back lossy (shown, but
    may not open).
  - File tasks hold a `TaskFinishGuard` (sends `TaskFinished` on drop,
    also during a panic's unwind) instead of a send at the end of the
    body — a panicking job left its task "running" forever.
  - Trash restore uses the ORIGINAL name from the `.trashinfo`
    (`a.txt.2` came back as `a.txt.2`).
  - The app is always `NON_UNIQUE` (id `io.github.cit.Zuki`): as a
    unique GApplication a second `zuki /dir` only forwarded "activate"
    and opened a window at the FIRST instance's start path.
  - `config.toml`: `AppConfig::load_checked`/`unknown_keys` report keys
    zuki does not use (`[previw]`); config and keymap problems are
    collected in `main.rs` (`UiOptions.startup_problems`) and shown as an
    error toast + sticky status at startup (`y-config-problems`) — a
    desktop launch never shows stderr. Smoke: `config_problems=`.
- **Preview loading spinner (since feat/preview-spinner):** the preview
  stack has a third page `loading` (centered `adw::Spinner`, 32 px,
  `dim-label`; honors reduced motion). A FRESH preview request sets
  `preview_waiting` and arms a `PREVIEW_SPINNER_DELAY` (200 ms)
  one-shot timeout that switches to `loading` only if the request is
  still waiting and its generation still current — fast previews
  (text, images) never flash it; `show_preview` clears the flag. Page
  seeks don't arm it (the current page stays on screen). Smoke:
  `page=Some("loading")`; deterministic check with a fake slow
  `soffice` (`exec sleep 10`) first in `PATH`.
- **Office preview (`zuki-preview/src/office.rs`, since feat/office-preview):**
  odt/ods/odp/odg, doc/docx, xls/xlsx, ppt/pptx (extension gate —
  the OLE formats have no cheap magic) are converted to PDF by
  `soffice --headless --convert-to pdf` and rendered through the
  shared `render_pdf_page` (the pdftoppm path of the PDF preview), so
  the page subtitle (`y-preview-office`/`-paged`, `{ $format } · page
  …`) and `J`/`K` page seek work unchanged (`Preview.pdf` is set).
  Dispatch sits after PDF, before the text/binary branch; any failure
  returns `None` → the generic binary view (the archive listing is
  extension-gated and never took odt/docx — earlier notes claiming an
  archive-listing fallback were wrong). **Switch:** `[preview] office =
  false` in `config.toml` (`zuki_config::PreviewConfig` →
  `UiOptions.office_preview` → `PreviewLimits::office`, held by the
  controller as `preview_limits` and handed to every preview job):
  LibreOffice is never started, not even the cache dir is created.
  Smoke: `office_preview=on|off`.
  **Cache:** `$XDG_CACHE_HOME/zuki/office/` (absolute only, else
  `$HOME/.cache/…`, read at call time), file name = FNV-1a over path +
  size + mtime (s, ns) — stable across builds, unlike `DefaultHasher`;
  pruned to 200 PDFs (oldest mtime first). Conversion ~0.9 s warm,
  revisits/page turns are only the pdftoppm step. **Own LibreOffice
  profile per zuki process** (`profile-<pid>` in the cache dir): a
  shared profile would hand the job to a running LibreOffice or hit
  its lock; a fresh profile per call costs ~1 s. Dead processes'
  profiles are removed once per process (`/proc/<pid>` check).
  Conversions are **serialized** (static mutex, one profile = one
  soffice) and **cancellable**: `preview_path_with(.., is_cancelled)`
  threads the preview job's token down; the lock waiter and the child
  poll it every 20 ms. The child runs in its own **process group**
  (`process_group(0)`) and is killed via `kill -KILL -- -<pgid>`,
  because the `soffice` launcher forks `soffice.bin` (killing only the
  launcher orphans it). Timeout 15 s, size cap `max_office_bytes`
  (256 MiB). The output lands in an exclusive 0700 temp dir INSIDE the
  cache dir and is renamed into place (atomic, same filesystem — no
  half-written PDF is ever served). Tests build their fixture with
  soffice itself (plain text with a form feed → 2-page odt) and
  soft-skip without it; they pass a temp cache root and never touch
  `~/.cache`.
- **Location bar (`<C-l>`, `g <Space>` — since feat/location-bar):** the
  header's cwd display is an editable `gtk::Entry` (GNOME/Nautilus
  convention), not a label. Ctrl+L (or `cd --interactive` =
  `Action::CwdPrompt`, intercepted in `run_action`; the reducer arm is a
  no-op) focuses it; select-all on every focus via `notify::is-focus`.
  While focused, `handle_key` routes keys through `handle_location_key`,
  which emulates typing/BackSpace there (that is what makes the bar
  smoke-injectable without a real Gdk focus system); unemulated keys
  (arrows, C-w, …) fall through to the entry natively. Enter commits via
  `expand_path` + `Action::Jump` (empty text reverts; unfocus happens
  first so `sync_ui` may rewrite the text on success/failure), Esc
  reverts + refocuses the listing. `sync_ui` never overwrites the entry
  text while it has focus; in the trash view it shows `y-tab-trash`
  there too. Smoke report: `location=` (text) + `location_focus=`.
- **FS auto-reload:** `gio::FileMonitor::monitor_directory` on the active cwd,
  installed in `load_directory` (RAII: the old monitor drops on tab/navigation change).
  Events → `WorkerMsg::WatchEvent` → 150ms debounce via `watch_generation`
  (event-storm guard against tar extraction, etc.; `schedule_watch_reload`). Filtered on
  Create/Delete/Move/Renamed, not AttributeChanged (otherwise chmod every frame).
  **Preview follows edits (since feat/preview-auto-refresh):** `ChangesDoneHint` (a file
  finished being written — in-place save, `>` redirection) is reported as
  `WorkerMsg::WatchFileChanged { path, file }` and only acted on when `file` is the
  cursor entry (a log growing next door must not rebuild the list). After every
  in-place reload `zuki_core::preview_refresh(cursor_before, cursor_after, in_place)`
  decides: `Keep` (same file, unchanged size/mtime/kind/target — no flicker when OTHER
  files change; before, every non-noop reload re-requested the preview through the
  loading state), `InPlace` (`refresh_preview_in_place`: no loading state, same PDF/office
  page via `request_preview_page(Some(page))`, text scroll restored to the same top LINE
  via a `zuki-keep-line` buffer mark + `scroll_to_mark` — GtkTextView defers it until
  layout; a plain adjustment value got clamped against the half-built layout) or `Fresh`
  (navigation, other cursor entry). Office files reconvert by themselves (new mtime = new
  cache key). Smoke: `preview_refreshes=` counts in-place refreshes. The stale guard ignores watch events
  from other paths — races on fast tab/navigation changes.
  **Tab switch = in-place reload (`since fix/stale-tab-reload`):** `TabSwitch` /
  `TabSwitchRelative` / `TabSwap` emit `Effect::RefreshActiveTab` → the UI sets
  `pending_reload_in_place` + `load_directory(active cwd)`. Without it the monitor
  kept watching the PREVIOUS tab's directory after a switch (it is only reinstalled
  by `load_directory`) and changes that happened while a tab sat in the background
  never surfaced (inotify is not retroactive) — downloads to the tab you were
  looking at simply didn't appear until a manual reload. `TabNew`/`TabClose`
  already emitted `LoadDirectory` and are unchanged; the no-op skip in
  `apply_directory_batch` makes the "nothing changed" switch free
  (`noop_reloads=`).
  **No-op skip (`since fix/watch-noop-reload`):** the final batch of a watch-triggered
  IN-PLACE reload is compared with `state.entries` via `zuki_core::entries_unchanged`
  (name/kind/size/mtime/symlink target per position; the `selected` UI flag is NOT
  compared — it is set at store-build time). If identical AND `path == cwd`, the whole
  batch is skipped (no store rebuild, no scroll restore, no preview re-request, no
  status overwrite) and counted in `noop_reloads=` (smoke report). This makes external
  file churn (daemons creating/deleting temp files, builds, downloads) invisible:
  found via a real-world jitter report — a `libinput-gestures`/`ydotool` daemon churning
  `/tmp/kdotool-*` sockets while the app browsed `/tmp` kept the main thread at ~40 % CPU
  rebuilding the identical list. Navigation batches are never skipped (for them `path`
  is the target, not the current cwd); a real content change still rebuilds as before.
- **Incremental listing + stale-load guard (`since fix/stale-listing`):**
  `zuki_fs::read_directory_incremental` sends **delta batches** (only the growth
  since the previous batch, every `LISTING_BATCH` = 300 entries) and one final
  fully sorted batch. The send callback returns `false` to stop the read
  (cooperative cancellation, checked between chunks). The UI
  (`load_directory` + `on_worker_message`) accumulates the growth in
  `pending_batches` (status counter only, no store rebuild per batch) and
  applies state + store **only** on the final batch — the 50k case is O(n),
  not O(n²). `WorkerMsg::DirectoryBatch`/`DirectoryFailed` carry a
  `listing_generation` (bumped in `load_directory` and in `Effect::RefreshList`,
  which cancels without replacing the job): the check in `on_worker_message`
  is the real staleness guard, because job cancellation is cooperative —
  a superseded run that already sent its messages is dropped there.
  Defense in depth: `apply_event` (core) ignores `DirectoryLoaded` /
  `DirectoryFailed` whose path is neither the pending navigation target nor
  (without pending) the current cwd — a stale result must not replace
  cwd/entries, eat `pending`, or clear `loading`/flash an error.
- **Symlink target in the listing (`since feat/symlink-target`):**
  `FsEntry.symlink_target` (raw `fs::read_link` result, `Some` only for
  symlinks — valid *and* dangling, relative or absolute as stored on
  disk) flows into `FileEntry.symlink_target` and is displayed in the
  main listing as `name -> target` (yazi parity, e.g.
  `makefile -> ../Makefile`) via `FileEntry::display_name()`. The
  parent/breadcrumb column and the preview title keep the plain name.
  `kind` is unchanged: a valid link keeps the target's type, only
  dangling links are `EntryKind::Symlink`. The smoke report prints the
  cursor entry's raw target as `cursor_target=`.
- **Row position without introspection:** no `widget.property("item")` on `GtkListItemWidget` —
  the item property is internal in GTK4 up to 4.20 (see crash history 18f4f96/0216006). Instead:
  in `factory.connect_bind` we anchor the position via qdata using
  `unsafe { row.set_data(KEY, position) }`, and click/gesture handlers read it via
  `unsafe { row.data::<u32>(KEY) }`. For the active-vs-background page, an additional
  qdata tag store is set on the `gtk::ListView` (PAGE_TAG_KEY "0"/"1").
- **File type icons (`crates/zuki-ui/src/icons.rs`):** FR-CFG-008 "GTK symbolic" mode, used by
  the list and the parent column. The type is guessed from the **file name only** via
  GIO/shared-mime-info (no I/O in `connect_bind`); GIO's `-symbolic` names are kept in order and
  `text-x-generic-symbolic` is appended, so file icons stay monochrome and never show the
  "missing image" placeholder. Which icon is drawn depends on the icon theme (Adwaita has ~20
  type icons: image, audio, video, package, office documents, font, executable, …). Directories
  always use the theme's full-color `folder` icon (the one deliberate non-symbolic exception —
  `folder-symbolic` reads like a file at list size; the colored folder is the Nautilus look).
  The themed icons for Documents/Pictures/Music are not used for directories because they look
  like file icons. Only dangling links are `EntryKind::Symlink`; other links take the icon of their name.
  The smoke report prints the preference list of the cursor entry as `icon=`.
- **Version in the status bar (`since feat/version-status`):** static,
  dimmed `v{CARGO_PKG_VERSION}` label at the RIGHT end of the status bar
  (the status label gets `hexpand` to push it right). Locale-independent
  (no i18n key — same rule as the window title). Also in the smoke
  report as `version=`.
- **About dialog (header menu, `since feat/about-dialog`):** hamburger
  `gtk::MenuButton` (rightmost header widget, GNOME convention) with a
  single "About Zuki" item (i18n `y-about-menu`) that fires the
  `win.about` window action — a `gio::SimpleAction` registered on the
  window once the controller exists, dispatching `Action::About`
  through the controller like a keypress. **Key binding: `F1` in all
  seven keymap contexts** (yazi parity note: yazi uses F1 for its help
  screen in every context; zuki keeps help on `~`, which is also bound
  in every context). Smoke testable directly with
  `--smoke-keys "<F1>"` (default keymap, `dialogs_open=1`). The UI
  presents a CUSTOM `adw::Dialog` via `present(Some(&window))` with
  `connect_closed` cleanup — the GNOME-standard about widgets
  (`adw::AboutWindow`, `adw::AboutDialog`) only accept an icon *name*
  from the icon theme, no custom image (neither class has a `logo`
  property; verified via `nm -D` against the installed libadwaita
  1.10, which is why the logo had to be drawn ourselves). The dialog
  is tracked in `about_dialog` (no double dialogs) and counted in
  `open_dialogs` (keyboard guard + `dialogs_open=` in the smoke
  report). Layout: logo `gtk::Picture` (128 px, contain), name
  (`title-1`), `v{version}` (dim), wrapped centered comments (dim),
  license label (dim, i18n `y-about-license`). The bundled logo
  `data/zuki-logo.png` (512 px, `include_bytes!`) is decoded via
  `gdk_pixbuf::Pixbuf::from_stream` → `gdk::Texture::for_pixbuf`.
- **Help screen (`~`, `since feat/help-screen`):** the `run = "help"`
  bindings that sat in all seven keymap contexts without a core action
  now work: `Action::Help` → `Effect::Help` → `open_help()`. The dialog
  is a plain `adw::Dialog` (title i18n `y-help-title`) with a
  `ScrolledWindow` (max 480 px, margins 16/8/12) over a `ListBox`:
  every binding of the LOADED keymap — defaults plus the yazi import
  and the user's own `~/.config/zuki/keymap.toml` — grouped by context
  (section header = friendly i18n label, e.g. `y-help-ctx-mgr` =
  "Keybindings"; the raw context keys like `mgr` are config-file terms
  and not UI text). All rows are non-selectable (reference list; a
  selectable first row would carry the selection highlight). Rows: monospace chord (`chord_string()`),
  dim `desc` (or `–`), and a dim `y-help-custom` tag when the binding's
  `source` is not `BindingSource::Preset` — so the user's own keys stand
  out. `noop` bindings (yazi unbinds) are skipped. Tracked in
  `help_dialog` (no double dialogs) and counted in `open_dialogs`
  (keyboard guard + `dialogs_open=`). Esc closes (adw::Dialog default;
  under smoke the injector routes Esc explicitly via idle, because the
  dialog's built-in Esc handler never sees injected keys — same pattern
  as the file-info dialog). **Scrolling:** `<C-n>`/`<C-p>` (Emacs
  convention, project standard for modal dialogs), `j`/`k` (Vi) and the
  shifted `J`/`K` (yazi's preview-seek keys — without the explicit
  match they would leak to the main keymap and report "seek" as not
  implemented) all adjust the list vadjustment by `HELP_SCROLL_STEP`
  (52 px ≈ 2 rows) via a capture-phase `EventControllerKey` on the
  dialog; the smoke injector routes the same keys (scrolling must NOT
  close the dialog — that bug was real: the first version's merged
  branch closed on every key). Smoke report: `help_bindings=` / `help_custom=` (loaded
  keymap counts, noop excluded) and `help_scroll=` (vadjustment
  value, `<none>` while closed) — so a user keymap change and the
  scrolling are both smoke visible. Keymap merge gotcha: a plain
  `keymap` section in a user file REPLACES the context's base bindings
  (yazi parity, SPIKE-REPORT-keymap.md) — additions belong in
  `append_keymap`/`prepend_keymap`.
- **Smoke report**: `zuki-smoke: cwd=…` at the end of the run on stderr. All keys that
  change UI behavior should show up in the report — otherwise they cannot be
  smoke tested. It shows, among others, `status=`, `tasks=`/`tasks_running=`, and for inline
  prompts `prompt=` (kind) + `prompt_text=` (content).
- **Smoke injector layout** (`src/window/smoke.rs`): if a dialog needs modal input, the injector
  must route the key directly to the dialog handles (`active_search`, `active_remove` …). The
  combined `dialog_open && keyval==Enter` pattern only works cleanly for the remove-confirmation
  dialog; for the others, `is_active_remove` etc. must be ruled out first. The remove and
  empty-trash confirm dialogs are confirmed by Enter via
  `confirm_active_take_and_choose_default` (active_remove first, then
  active_empty_trash → `Action::EmptyTrash`). Known artifact: that path
  calls `dialog.close()` while holding `borrow_mut()`, so the `connect_closed`
  callback's `try_borrow_mut()` fails and `dialogs_open=` stays 1 in the
  report (pre-existing, identical for the remove dialog) — functional
  behavior is unaffected. The zoxide prompt (`zoxide_dialog`) gets the
  same treatment (since fix/stability): Esc closes (via idle, so the
  `connect_closed` cleanup can `try_borrow_mut`), characters type into
  `zoxide_entry`, Enter jumps to the selected/first row
  (`Action::ZoxideJump`, dispatched AFTER close) — and it is excluded
  from the `dialog_open + Enter` alert rule above. The path prompt
  (rename `r` / create `a`) is injectable the same way (since
  fix/security-review): `PathPromptHandles` stores dialog, entry **and
  the prompt's confirm closure** — Enter calls that closure directly
  (with the entry text) after `dialog.close()`, because
  `entry.activate()` is unreliable in smoke (focus/context dependency,
  same workaround as the inline prompt's Enter path). Note: after
  `grab_focus` the prompt selects the prefill's STEM (name without the
  last extension, `stem_char_len`, character offsets — since
  fix/ui-robustness; GNOME convention), so the first typed character
  replaces the name and keeps `.ext` (`Ärger.txt` + `x` → `x.txt`;
  before, the whole name incl. extension was replaced).

## Borrow Discipline (important!)

The controller is `Rc<RefCell<Controller>>`. Dialogs/async callbacks get only
`Weak` references (`self.myself_weak()`) and `try_borrow_mut()` — **never `borrow_mut()`**.
Otherwise there is risk of a RefCell panic.

**No-Go:** calling `handles.dialog.close()` synchronously while already holding `borrow_mut()` —
otherwise the `connect_closed` callback would fail `try_borrow_mut()` and leave state stuck
(e.g. `open_dialogs -= 1` never executed). Workaround: `glib::idle_add_local_once(move
|| dialog.close())`.

## Invasive Async Deletion Pattern (Subprocess → UI)

- The subprocess runs in `std::thread::spawn`; the result via `sync_channel`/`mpsc`.
  Since fix/stability the worker bodies are wrapped in `catch_unwind`
  (a panic in a thread-root closure aborts the process): search reports
  `SearchError::Panic`, zoxide a plain error string, the jump walker
  simply stops (`finished` is set).
- Poll via `glib::timeout_add_local(20ms)` (no closures in the subprocess thread on GTK widgets).
- **Generation counter (`Rc<Cell<u64>>`)** as race guard against late responses after
  query changes (see `open_search_prompt`).
- **Cancel flag (`Arc<AtomicBool>`, since fix/stability):** one per query generation,
  held in an `Rc<RefCell<Option<…>>>` slot; a superseding query or the
  dialog's `connect_closed` sets the old flag. Subprocess wrappers
  (`zuki_search`, `zuki_zoxide`) stream stdout on a side thread polled
  with 20 ms timeouts — so the flag is observed even when the child is
  silent — then `child.kill()` + `child.wait()` (no zombies). `max`
  works the same way: the reader stops after `max` hits and kills the
  child (fd also gets `--max-results`; rg has no global cap). A
  `Cancelled` result is NOT toasted in the UI (user-caused).
- **Debounce via `timeout_add_local_once`**: note, this automatically removes the source after
  firing. Calling `SourceId::remove()` on a fired source ID **panics**. Pattern:
  a shared flag (`Rc<Cell<bool>>` `debounce_fired`) that the closure itself sets; only call
  `src.remove()` if it has not fired yet.

## Performance (since fix/perf-polish)

- **Sorting (`zuki-fs`):** `name_cmp`/`ext_cmp` compare case-insensitively
  WITHOUT allocating lowercased copies — `cmp_ignore_case` walks both
  lowercased char sequences in lockstep (`char::to_lowercase` is
  allocation-free per char). Sorting compares O(N log N) pairs; two
  `to_lowercase` allocations per pair was the old hot path.
- **Filter/find (`zuki-core`):** `matches` uses `contains_ignore_case` —
  a sliding lowercase window over the haystack, only the short needle
  is materialized. The filter re-runs for every entry on every
  keystroke, so the old `haystack.to_lowercase()` copy per entry
  added up. Semantics are identical to the old
  `to_lowercase().contains(...)` (char-by-char expansion, incl.
  multi-char folds like `İ` → `i` + U+0307).
- **Directory preview (`zuki-preview`):** `read_directory_capped`
  (zuki-fs) reads at most `max_directory_entries` entries (readdir
  order, sorted among themselves) instead of stat-ing every entry of a
  100k-entry directory to show the first names. When truncated the
  true total is unknown by design: subtitle switches to
  `y-preview-directory-capped` (`… N+ entries`) and the body gets the
  existing capped note. The capped set is a sorted SAMPLE, not the
  top-N of the fully sorted listing (that would need the full read).
- **Tab strip:** `sync_ui` runs on every keystroke; the strip is
  rebuilt by `sync_tab_bar` only when the signature
  (tab titles + active index) changed.
- **Task history:** finished tasks are capped at 100
  (`prune_finished_tasks`, oldest finished first; running tasks always
  stay).
- **Jump prompt (`z`):** display labels are cached once per entry when
  the walker delivers it (`jump_labels`, (display, lower) pairs
  parallel to `all_entries`) — the filter re-runs on every keystroke
  AND every walker tick and no longer recomputes
  `display_label` + `to_lowercase` per entry. The dialog is
  smoke-injectable via the controller fields `jump_dialog`/`jump_entry`/
  `jump_list` (set on open, cleared on close) — the injector routes
  Esc/Enter/chars like the zoxide prompt (Enter via `row.activate()`,
  i.e. the prompt's real row-activated path).

## Backlog

Open ideas and planned work live in `docs/BACKLOG.md` (each with what
is already known). When an item is done, move it to the CHANGELOG and
remove it from the backlog.

## Git Conventions

- One branch per feature (`feat/<slug>`); merge into `main` **with `--no-ff`** and only after
  explicit user approval. Delete the branch afterwards.
- Commits with the identity flag: `git -c user.name="zuki-dev" -c user.email="dev@localhost" commit …`
  (the real identity comes later).
- No `git push`, `git reset --hard`, `git rebase` without an explicit user request.
- Commit messages in English, format: `type: short summary\n\nBody`.

## Tests

Every change WITH unit tests. UI behavior is **always** additionally verified by a smoke test
on stderr (the `zuki-smoke:` line). Smoke tests only under `xvfb-run`; do not kill the user's
unrelated zuki processes.

**Smoke flakes under `xvfb-run` (pre-existing, environment-level):** a small fraction of
runs misbehaves without any code change: no report line at all, a silently dropped
injected key (e.g. `help_scroll=0` after an injected scroll step — a transient
`try_borrow` conflict in the injector swallows the key; real GTK key events are not
affected), or a broken widget state (`help_scroll=<none>` while `dialogs_open=1`,
`visible=0`). Longer `--smoke-ms` and spacing runs apart reduces the rate. Re-run a
flaky scenario once or twice before suspecting the code; an x11grab screenshot settles
disputes about the actual rendered state.

Test suite gate: `cargo test --workspace` must be passing at ~140+ **before merge** (currently 434).
