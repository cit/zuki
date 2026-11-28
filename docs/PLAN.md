# Zuki – Architecture and Implementation Plan

**Status as of:** 2026-11-05  
**Name:** Zuki (repository `zuki`)  
**Reference:** Yazi 26.9.1 (terminal file manager, MIT license)  
**Status:** M1 – first vertical slice implemented (workspace, core crates, GTK window); rest of M1 in progress.

---

## 0. Summary

The goal is a **native GTK4/libadwaita file manager** that mirrors the functional
scope of Yazi – without terminal dependencies and without painting the
TUI into a GTK window.

**Technology stack (decided)**

| Component | Decision |
|---|---|
| Language | Rust (Edition 2024) |
| UI | GTK 4 (gtk4-rs 0.11) + libadwaita |
| Async/IO | Tokio, `async-channel`, `glib::MainContext` |
| Configuration | `serde` + `toml` + `toml_edit` (comment-preserving) |
| Plugins | `mlua` (Lua 5.5, as in Yazi) |
| Search | `fd`, `rg`, `rga` as subprocesses, internal fallback |
| Preview | GtkSourceView 5, `GdkTexture`/`GdkPixbuf`, `resvg`, pdfium, GStreamer, libarchive |
| CLI | `clap` |
| Logging | `tracing` |
| Packaging | Arch PKGBUILD, Flatpak, `.deb` (later) |

**Fundamental decisions**

1. **New codebase instead of a TUI fork.** Yazi core, the plugin system and config
   are tightly coupled to Ratatui, `yazi-tui` and `yazi-widgets`. A fork would
   drag terminal-UI state and global TUI initialization into the GTK app.
   Individual Yazi crates (`yazi-fs`, `yazi-vfs`, `yazi-dds`) will be examined in a
   spike, but they are not a prerequisite.
2. **Yazi compatibility for data, not for internals.** Default keymap,
   default theme, icon rules, opener rules and `yazi.toml` semantics are
   adopted largely unchanged (MIT, with attribution). The runtime architecture is
   independent.
3. **Parity in tiers.** First a daily-drivable local file manager
   (M1), then Yazi core parity incl. search, VFS, plugins and DDS (M2), then
   ecosystem and polish (M3/M4). "Same functional scope" is verified via a
   measurable parity matrix and an automated parity harness.
4. **Native GTK experience.** Tabs, breadcrumb, context menus, command palette,
   drag & drop, system clipboard and accessibility are not replicated
   terminal components, but real GTK widgets.

---

## 1. What does "same functional scope" mean?

Yazi has grown over the years. A 1:1 reimplementation "in a weekend"
is not realistic. So parity is defined in a measurable way:

### 1.1 Parity tiers

| Tier | Meaning | Examples |
|---|---|---|
| **P0 – Core** | Daily local file manager that replaces Yazi in everyday use | Navigation, selection, copy/cut/paste, trash, rename, tabs, preview, sorting, filtering, search, tasks |
| **P1 – Power** | Yazi-typical power features | Bulk rename, archives, shell, opener rules, themes/flavors, session restore, DDS, VFS, Git, mounts |
| **P2 – Ecosystem** | Extensibility and integration | Lua plugins, package manager, own previewers, UI extensions, file chooser portal, rclone |
| **P3 – Terminal-specific** | Replaced by native GTK counterparts, not replicated | Kitty/Sixel/Überzug image protocols, OSC 52, CSI u, terminal DnD, `suspend` |

### 1.2 Terminal features and their GTK equivalents

| Yazi/Terminal | GTK4 implementation |
|---|---|
| Kitty/Sixel/iTerm/Überzug/Chafa image protocols | `GdkTexture` + `GtkPicture`; no protocol detection needed |
| Terminal clipboard (OSC 52, `xclip`, `wl-copy`) | GDK clipboard with `text/uri-list` and GNOME-Copied-Files |
| Terminal drag-and-drop protocol | native GDK DnD (`GtkDragSource`/`GtkDropTarget`) |
| CSI-u/terminal keyboard protocol | GDK keyboard events; full modifier support |
| `suspend` (job control) | not applicable; external terminal or embedded VTE (optional) |
| Terminal theme (ANSI colors, blink, reverse) | GTK CSS, Adwaita colors, focus/selection states |
| Ratatui widgets | `GtkListView`, `AdwTabView`, `GtkPopover`, `AdwDialog`, `AdwToast` |
| Yazi UI plugins (draw into the Ratatui buffer) | declarative GTK UI API; no 1:1 compatibility |
| `shell --block` in the terminal | external terminal or optional VTE widget |
| `--cwd-file`, `--chooser-file` | still supported, plus GApplication integration |

### 1.3 Deliberate non-goals (for now)

- No replication of the terminal UI or the image protocols.
- No full 1:1 compatibility for Yazi UI plugins that
  redraw the entire Ratatui buffer. They receive a new,
  declarative GTK API; functional plugins and previewers are kept largely
  compatible.
- No Windows/macOS support in M1. The architecture stays portable; Linux
  (Wayland/X11) is the primary target platform.
- No cloud synchronization, no secure erase, no own
  filesystem implementation.
- No replacement for `file(1)`, `fd`, `rg` or `7z` – these are used as optional
  external tools for shell/search/archive tasks, with clear
  fallbacks. The preview backends themselves are native (GtkSourceView,
  `GdkTexture`, pdfium, libarchive, GStreamer).

---

## 2. Technology decision

### 2.1 Why Rust?

- Yazi's performance comes from asynchronous I/O, worker pools and
  preloading. Rust + Tokio maps that directly.
- `mlua` enables a large intersection with the Yazi plugin ecosystem.
- Native integration with gtk4-rs, GIO/GVfs, GSettings and Flatpak.
- Good packageability as a single binary; no runtime dependency.

**Alternatives**

| Option | Advantage | Disadvantage |
|---|---|---|
| Python + PyGObject | faster prototype, less boilerplate | GIL/async, performance, plugin/threading complexity, packaging |
| Vala | native GTK integration, C level | smaller ecosystem, fewer libraries for async/plugins |
| C++ + gtkmm | full control | high effort, weaker memory safety |
| Yazi fork with a GTK frontend | maximum logic parity | tight coupling to Ratatui/TUI, difficult upstream maintenance |

### 2.2 Why GTK4 + libadwaita?

- Native GNOME look and feel, good Wayland support.
- `GtkListView` virtualizes large lists.
- `AdwTabView`, `AdwDialog`, `AdwToast`, `AdwToolbarView` provide modern
  components without building our own.
- Accessibility, high contrast and adaptive layouts are part of the toolkit.
- GtkSourceView 5 for code preview and syntax highlighting.

**Minimum versions**

- GTK **4.14+** (GNOME 46 / Ubuntu 24.04)
- libadwaita **1.5+**; newer widgets are used via feature detection
- Rust **1.92+** (MSRV; required by gtk4-rs 0.11), developed with a
  stable toolchain
- Linux: Wayland and X11

### 2.3 Reusing Yazi code?

**Not recommended for the core:**

- `yazi-core` depends on `yazi-tui`, `yazi-widgets`, Ratatui and global
  TUI state.
- `yazi-plugin` depends on `yazi-core`, `yazi-widgets` and Ratatui; the
  plugin API draws into the terminal buffer.
- `yazi-config` drags in `yazi-term`, `yazi-tty` and `yazi-widgets`.

**Worth examining in the M0 spike:**

- `yazi-fs` (metadata, sorting, copy/remove/trash, scanner)
- `yazi-vfs` (local/SFTP, URL types)
- `yazi-dds` (pub/sub, instance communication)
- `yazi-shared` (event/URL types)

If these crates can be cleanly used as libraries, they can be placed behind
our ports (`zuki-fs`, `zuki-vfs`, `zuki-dds`). The
public surface of our API remains independent of that.

**Safe to adopt (MIT):**

- Default keymap, default theme, icon rules, opener/previewer rules
- `package.toml` format for the plugin/flavor package manager
- Configuration semantics (`prepend_*`, `append_*`, `for = "linux"`, …)

---

## 3. Architecture

### 3.1 Layer model

```
┌──────────────────────────────────────────────────────────────┐
│ zuki-ui (GTK4/libadwaita)                                     │
│ Widgets, ViewModels, Keymap-Controller, Dialogs, CSS         │
├──────────────────────────────────────────────────────────────┤
│ zuki-core (pure Rust, no GTK)                                 │
│ AppState, Actions, Reducer, Tabs, Selection, Yank, History   │
│ Sort/Filter/Find/Search-State, Task-View, Keymap model       │
├──────────────────────────────────────────────────────────────┤
│ Services                                                     │
│ zuki-scheduler · zuki-preview · zuki-search · zuki-plugin        │
│ zuki-config · zuki-dds                                         │
├──────────────────────────────────────────────────────────────┤
│ Infrastructure                                               │
│ zuki-fs · zuki-vfs · GIO/GVfs · SFTP · OS-Integration          │
└──────────────────────────────────────────────────────────────┘
```

**Rule:** `zuki-core` and all service crates know nothing about GTK. The UI is a
projection of the state and exclusively sends `Action`s. This makes the
core logic testable without a display.

### 3.2 Workspace structure

```
zuki/
├── Cargo.toml                 # Workspace
├── crates/
│   ├── zuki-core/              # state, actions, reducer, keymap model
│   ├── zuki-fs/                # filesystem, metadata, MIME, trash, watcher
│   ├── zuki-vfs/               # VFS trait, Local, GIO, SFTP, rclone
│   ├── zuki-config/            # yazi.toml/keymap/theme/vfs + app config
│   ├── zuki-scheduler/         # tasks, priorities, workers, progress
│   ├── zuki-preview/           # provider registry, cache, preloader
│   ├── zuki-search/            # fd/rg/rga + internal walker
│   ├── zuki-plugin/            # Lua host, API, package manager
│   ├── zuki-dds/               # Pub/Sub, IPC, persistence
│   ├── zuki-cli/               # `yz` command line
│   └── zuki-ui/                # GTK widgets and view models
├── src/main.rs                # GApplication, wiring
├── data/                      # .desktop, icons, metainfo, CSS, GSchema
├── docs/                      # PLAN.md, REQUIREMENTS.md, ADRs
├── tests/                     # integration, fixtures, UI smoke tests
├── benches/                   # Criterion benchmarks
└── flatpak/                   # Flatpak manifest
```

### 3.3 State and event model

**Recommendation:** The `AppState` lives on the GTK main thread. All expensive
operations run in worker threads. This avoids locks for UI state and
makes the reducer deterministically testable.

```
GTK input (Key/Click/DnD)
        │
        ▼
   Action (zuki-core)
        │
        ▼
  Reducer / AppController  ──►  AppState (main thread, cheap)
        │
        ├──► Scheduler job (Tokio worker) ──► Progress/Result
        │                                          │
        └──► Preview/Search/Plugin job             │
                                                   ▼
                                          CoreEvent / UiEvent
                                                   │
                                                   ▼
                                       ViewModel / GTK update
```

- **Action**: user intent, e.g. `Navigate`, `ToggleSelection`, `Paste`,
  `Rename`, `SetSort`, `Open`, `Search`, `TabCreate`.
- **CoreEvent**: result from a worker, e.g. `DirectoryLoaded`,
  `PreviewReady`, `TaskProgress`, `SearchHit`, `ConfigReloaded`.
- **UiEvent**: UI-near effects, e.g. `Toast`, `DialogOpen`, `FocusPane`.
- The reducer performs no blocking I/O. It may at most
  reorder in-memory data; for large directories that is delegated to a
  worker and the result is returned as a snapshot.
- No `Arc<Mutex<AppState>>` in the UI code. One state, one owner.

### 3.4 Threading and async

| Pool | Task | Default |
|---|---|---|
| Main | GTK, Reducer, ViewModels | 1 |
| File-Worker | Copy/Move/Delete/Trash/Extract | 4–8 |
| Listing-Worker | `read_dir`, Stat, MIME, Watcher | 2–4 |
| Preview-Worker | Decode, PDF, Archive, Video-Frame | 2–4 |
| Preload-Worker | next/previous previews | 2 |
| Search-Worker | fd/rg/rga + Parser | 1–2 |
| Plugin-Worker | Lua-Tasks, Custom Previewer | 2–4 |
| Process-Worker | Shell/Opener/Archive | 2 |

- Priorities: **User File Ops > Listing > visible Preview > Search >
  Preload > Background**. Priority applies within a lane.
- **Reserved lanes are mandatory** (ADR-0004): A shared pool with FIFO
  blocks file operations under preview load up to 807 ms p99; with lanes
  it stays at 8.3 ms.
- Every task has a `CancellationToken`. Hover changes, tab changes,
  directory changes and canceling in the Task-Manager cancel the respective
  jobs. Waiting jobs are removed from the queue immediately, not just
  marked.
- Running work checks the token between **4–8 ms chunks**; monolithic
  backend calls need budgets before the call or process isolation.
- At most one running and one waiting job per preview slot; stale
  requests are canceled and discarded via a generation counter.
- Progress is throttled to ~10 Hz so the UI is not flooded.
- Results are fed into the UI via `glib::MainContext::spawn_local`.
- No blocking filesystem calls on the main thread.

### 3.5 Data model (excerpt)

```rust
struct AppState {
    tabs: Vec<TabState>,
    active_tab: usize,
    yank: YankState,
    tasks: TaskRegistry,
    config: ConfigState,
    dds: Option<DdsHandle>,
}

struct TabState {
    id: TabId,
    cwd: Url,
    parent: Option<Url>,
    entries: Arc<[FileEntry]>,
    visible: Vec<usize>,          // indices after filter/sort
    cursor: usize,
    selection: IndexSet<Url>,     // selection within the tab
    visual: Option<VisualState>,
    history: History,
    sort: SortSpec,
    filter: Option<FilterState>,
    find: Option<FindState>,
    search: Option<SearchState>,
    preview: PreviewState,
}

struct FileEntry {
    url: Url,
    name: OsString,
    kind: FileKind,
    meta: FileMeta,               // size, times, permissions, UID/GID, inode
    link_target: Option<PathBuf>,
    mime: OnceCell<Mime>,
    icon: IconRef,
    git: Option<GitStatus>,
}
```

`Url` is its own type (scheme + path) so that local paths, `sftp://`,
`smb://`, `trash://` and later VFS schemes are handled uniformly.
File names remain `OsString`; display is lossy, operations never.

### 3.6 UI layout

```
┌──────────────────────────────────────────────────────────────────────────┐
│  [Tab 1 ×] [Tab 2 ×] [+]     ← → ↑    ~/projects/zuki         [🔍] [☰]  │
├───────────────────┬────────────────────────────────┬─────────────────────┤
│ PARENT DIRECTORY  │ CURRENT                        │ PREVIEW             │
│  ..               │  📁 src/                       │  <Code / Image /    │
│  📁 docs/         │  📄 Cargo.toml                 │   PDF / Archive /   │
│  📄 README.md     │  📄 README.md                  │   Folder / Video>   │
│                   │  …                             │                     │
├───────────────────┴────────────────────────────────┴─────────────────────┤
│ NORMAL  3/42  selected 2  copied 1      │ ⠋ Copying 42 % 12.3 MB/s │ 644 │
└──────────────────────────────────────────────────────────────────────────┘
```

**Widget mapping**

| Area | GTK component |
|---|---|
| Window | `AdwApplicationWindow` + `AdwToolbarView` |
| Tabs | `AdwTabView` + `AdwTabBar` |
| Path/breadcrumb | `GtkBreadcrumb`-style `GtkBox` + `GtkEntry` (Ctrl+L) |
| Three panels | `GtkPaned` (horizontal), ratio from config, panels hideable |
| File list | `GtkListView` + `Gio.ListStore` + `SignalListItemFactory` |
| Preview | `GtkStack` with `GtkScrolledWindow`, `GtkSourceView`, `GtkPicture`, … |
| Status line | `GtkBox` + `GtkLabel` + `GtkProgressBar` |
| Task-Manager | `AdwDialog` + `GtkColumnView` |
| Dialogs | `AdwDialog` / `AdwAlertDialog` |
| Notifications | `AdwToastOverlay` + `GNotification` |
| Command Palette | `AdwDialog` + `GtkSearchEntry` + `GtkListView` |
| Which-Key | `GtkRevealer` (SlideUp) as bottom overlay above the status line |
| Context menu | `GtkPopoverMenu` / `GMenu` |
| Help | `AdwShortcutsDialog` + searchable action list |

**Responsive behavior**

- Beyond a configurable minimum width the parent panel is hidden.
- In very narrow windows the preview becomes a toggleable overlay.
- The status line reduces to position, selection and task progress.
- Panels can be shown/hidden via keyboard and via the command palette.

### 3.7 Keymap engine

Yazi keymaps are an important part of the functional scope. The engine is
therefore implemented independently and fully:

- Parser for Yazi notation: `a`, `A`, `<C-a>`, `<S-Tab>`, `<Enter>`, `<F1>`,
  `<D-…>`, sequences such as `[ "g", "g" ]` and `[ "c", "d" ]`.
- Contexts: `mgr`, `tasks`, `spot`, `pick`, `input`, `confirm`, `cmp`, `help`.
- Actions with arguments (`open --interactive`, `sort --by=size --reverse`,
  `search --via=rg --args='…'`).
- `prepend_keymap`, `append_keymap`, full replacement, `noop`,
  `for = "linux" | "macos" | "windows" | "unix"`.
- Multiple bindings and sequences; after the first key a
  Which-Key menu opens at the bottom edge of the window with the possible continuations.
- Modal input: normal/insert/visual mode in the input widget, including
  word movements, history recall, undo/redo and completion.
- The global keymap controller is disabled in text input, except for
  deliberately global shortcuts (Esc, Ctrl+…).
- Conflict checking when loading the config: duplicate bindings, unknown
  actions and TUI-only actions are reported, not silently ignored.
- In addition to the Yazi keymap there is conventional GTK operation:
  context menus, toolbar, command palette (`Ctrl+K`), help (`F1`/`?`).

### 3.8 Preview pipeline

```
Hover / tab switch
   │
   ▼
PreviewController (debounce ~40 ms, priority)
   │  provider selection by URL/MIME
   ▼
Cache (memory LRU + disk cache)
   │  hit ──► render immediately
   ▼
Worker: text/code · image · SVG · PDF · video frame · archive · JSON · folder
   │
   ▼
PreviewData (text, image bytes, pages, entries, error)
   │
   ▼
GTK widget in the preview stack; cancel discards stale results
```

**Providers**

| Type | Backend | Fallback |
|---|---|---|
| Text/Code | GtkSourceView 5, language detection | plain text |
| Image | `GdkTexture`, with `GdkPixbuf` target size on top | file icon + metadata |
| SVG | `resvg` | image backend / text |
| PDF | pdfium (BSD-3) via `PdfRenderer` port | external `pdftoppm` process |
| Video | GStreamer (first frame, duration/resolution) | file icon |
| Audio | metadata, cover | file icon |
| Archive | system libarchive, streamed listing | binary/hex view |
| JSON | `serde_json` pretty | `jq` if available |
| Folder | compact list/grid | empty folder |
| Binary | Hex-Dump | – |
| Remote | download into cache with size limit | "Remote preview disabled" |

**Rules**

- Hard limits for file size, pixels, archive entries and time; configurable.
- Preload of the next/previous N files, low priority, cancelable.
- Persistent thumbnail cache under `$XDG_CACHE_HOME/zuki/`, LRU with
  quota (default 1 GB), `yz cache clear`.
- Cache key: URL + mtime + size + relevant config.
- Images are downscaled to widget size and device scale; filters
  and quality configurable as in Yazi.
- Errors are shown as a friendly state with "Open with …", not
  as an empty area.

### 3.9 Scheduler and file operations

- Job types: `Copy`, `Move`, `Delete`, `Trash`, `Extract`, `Archive`,
  `Link`, `Hardlink`, `Preview`, `Preload`, `Search`, `Plugin`, `Process`.
- Each job: ID, priority, status, progress (files/bytes/speed/
  ETA), current path, error log, cancel token.
- Conflicts: skip, overwrite, rename, "apply to all",
  cancel. No silent overwriting.
- Copy: `copy_file_range`/reflink/`clonefile` where available, otherwise buffered
  stream; temp file + atomic rename to avoid half-written target files.
  Behavior on cancellation is configurable (delete or keep temp).
- Move: `rename` on the same filesystem, otherwise copy+delete with
  error handling; no partial deletion on copy error.
- Delete: Freedesktop trash specification via GIO/`trash`; permanent
  deletion only after confirmation.
- Metadata: permissions, timestamps and (where possible) xattrs preserved; follow/no-follow
  semantics for symlinks explicit.
- Task-Manager: running/waiting/failed/completed, inspector with
  log, cancel, retry, tidy up completed.
- On quit: warning for running tasks; wait/abort/"quit
  anyway" with a clear data warning.

### 3.10 Configuration and themes

**Config directory**

- Primary: `$XDG_CONFIG_HOME/zuki/`
- Compatibility mode: additionally reads `yazi.toml`, `keymap.toml`,
  `theme.toml`, `vfs.toml` and `init.lua` from `$XDG_CONFIG_HOME/yazi/`.
- `YAZI_CONFIG_HOME` is respected.
- App-specific options live in `zuki.toml` (e.g. `[gtk]`,
  `[window]`, `[cache]`) so that the Yazi configs remain unmodified.
- On first start: import assistant with a preview of the adopted
  keybindings/opening rules.

**Semantics**

- `prepend_*` / `append_*` / full replacement as in Yazi.
- Per-OS rules (`for`), placeholders in openers (`%s`, `%S`, `%d`, `%h`,
  `%sN`, `%%`), `block`, `orphan`, `desc`.
- Hot reload for keymap, theme and preview rules; invalid configs are
  reported with line/column error, the last valid config remains active.
- Unknown or TUI-only fields produce warnings in the diagnostics dialog,
  no crash.

**Themes/flavors**

- `theme.toml` and `flavor.toml` are translated into GTK CSS variables.
- `flavor.dark` / `flavor.light` are supported; system dark mode takes
  precedence, if configured.
- `tmtheme.xml` is converted into a style scheme for GtkSourceView;
  unmappable terminal attributes (blink, reverse, hidden) are
  ignored or mapped to GTK counterparts and documented.
- Icon rules: GTK icon theme as default, optionally Nerd Font glyphs as in
  Yazi (with font detection), emoji as a third option.
- Filetype rules (MIME/URL/`is`) are applied to list rows and icons.

**Keymap compatibility**

- All Yazi default actions are implemented or tracked in an
  `unsupported.toml` with rationale.
- TUI-only actions (`suspend`) become `noop` with a warning.
- The parity harness loads the Yazi default keymap and checks every binding.

### 3.11 Plugins

**Goal:** Keep functional plugins, previewers and preloaders largely
Yazi-compatible; enable UI plugins via a new, declarative GTK API.

- Lua 5.5 via `mlua`, one runtime context per worker thread.
- `init.lua` is executed on start.
- Plugin directories: `plugins/<name>.yazi/main.lua`, `flavors/<name>.yazi/`.
- Functional plugins: `entry(self, job)` with arguments; sync/async as in
  Yazi, incl. `@sync` annotation.
- Previewers: `peek(job)`/`seek(job)`; output as a **display list**
  (text lines with styles) or as an image/file reference that the GTK UI renders.
  This makes many Yazi previewers work without Ratatui.
- Preloaders: `preload(job)` with cache results.
- New native API (proposal): declarative tables like
  `ui.box`, `ui.label`, `ui.image`, `ui.list`, `ui.button`; the UI builds
  real GTK widgets from them. No access to raw GTK objects from Lua.
- API subset for `ya.*`: `emit`, `sync`, `dbg`, `err`, `notify`, `confirm`,
  `input`, `pick`, `readable_size`, `target_family`, `user_name`, `group_name`,
  `host_name`, `highlight`, cache/preview helpers. Unsupported
  functions return a clear error.
- Error isolation: plugin errors land in the task/plugin log, do not crash
  the app; timeouts and cancellation are possible.
- Package manager `yz pkg`: `add`, `delete`, `list`, `install`, `upgrade` with
  `package.toml` lock, revision and hash; compatible with the Yazi format.
- Security: plugins run with user permissions (as in Yazi). Documentation
  and warning on installation; Flatpak additionally confines them.

### 3.12 VFS

- Trait `Vfs` with async methods: `read_dir`, `metadata`, `read`, `write`,
  `copy`, `rename`, `remove`, `create_dir`, `symlink`, `read_link`,
  `set_permissions`, `watch`.
- Implementations:
  - `LocalVfs` (primary)
  - `GioVfs` for GVfs schemes (smb, ftp, webdav, mtp, …)
  - `SftpVfs` via `russh`/`russh-sftp` (Yazi parity)
  - `RcloneVfs` later via rclone subprocess (cloud)
- `vfs.toml` format with `[sftp.name]` is read; credentials via
  SSH agent, key file or password prompt. Passwords are not logged;
  optional storage via libsecret.
- Remote operations run as tasks with progress, cancel, retry and
  offline error states. Preview loads only on demand and with a limit.
- Mount manager: `GVolumeMonitor` + UDisks2 for mount/unmount/eject,
  "Places" sidebar and status display.

### 3.13 DDS and CLI

- GApplication with a unique ID; CLI invocations open a path/tab in the
  running instance (single-instance), optionally a new window.
- DDS server in the app process (no separate daemon), Unix socket under
  `$XDG_RUNTIME_DIR/zuki/`, permissions `0600`.
- Messages: JSON, versioned handshake, publish/subscribe,
  persistent `@` topics.
- Built-in events: `cd`, `hover`, `rename`, `bulk-rename`, `@yank`, `move`,
  `trash`, `delete`, `theme`.
- CLI `yz`:
  - `yz [PATH]` opens the app
  - `yz pub <kind> …`, `yz pub-to <id> …`
  - `yz emit <action> …`, `yz emit-to <id> …`
  - `yz pkg add|delete|list|install|upgrade`
  - `yz cache clear|size`
  - `yz doctor` (versions, backends, config errors)
  - `--cwd-file`, `--chooser-file`, `--client-id`, `--local-events`,
    `--remote-events`, `--new-window`, `--debug`
- `--chooser-file`/`--cwd-file` are written on exit; additionally there is
  a chooser mode for external programs.
- Persistence: session (tabs, CWD, cursor, sort, selected files)
  and cross-instance yank.

### 3.14 File chooser and system integration

- `.desktop` file, AppStream metainfo, icons, MIME handler for
  `inode/directory` (optionally as default file manager).
- "Open with" dialog via GAppInfo + Yazi opener rules; "Always open with"
  writes a user rule.
- Context menu in other apps' file managers: "Open in Zuki".
- Long-term: XDG desktop portal backend for `org.freedesktop.portal.FileChooser`
  (COULD, M3). Short-term: `--chooser-file` mode.
- Git integration (SHOULD, M2/M3): status markers, stage/unstage, diff preview
  via the `git` CLI; no libgit2 dependency needed.
- Notifications: in-app toast + optional desktop notification for
  long tasks when the window is not focused.

---

## 4. Milestones

### M0 – Discovery & technical spike (approx. 1–2 weeks)

**Goal:** Measure risks early, secure decisions.

**Progress (2026-11-05):** Four spikes completed.

- `GtkListView`: 500k entries run at 60 fps, 227 ms to first paint and
  170 MiB RSS (Wayland, simple rows); 100k reach 123 ms and 124 MiB.
  Result: no own virtualized widget needed, but incremental
  listing is mandatory. Details:
  [`SPIKE-REPORT-listview.md`](./SPIKE-REPORT-listview.md).
- Keymap parser: all 254 Yazi bindings (8 contexts, 35 sequences) are
  parsed; merge rules (`prepend`/`append`/`replace`, `noop`, `for`) are
  verified against `yazi-config` v26.9.1. 289 key presses round-trip
  losslessly through GDK keyvals, incl. `ISO_Left_Tab` and Unicode. Loading
  costs ~1 ms. Details:
  [`SPIKE-REPORT-keymap.md`](./SPIKE-REPORT-keymap.md).
- Preview backends: text 1 MiB in 11 ms, JPEG 24 MP in 30 ms, PDF page in
  8–13 ms, 20k archive listing in 83 ms, first video frame in 58 ms. Critical
  are 48 MP PNG (1053 ms / 453 MiB) and 100 MiB text (849 ms / 359 MiB) –
  both need workers, budgets and chunking. Poppler is GPL and is replaced by
  pdfium for the MIT app. Details:
  [`SPIKE-REPORT-preview.md`](./SPIKE-REPORT-preview.md),
  [ADR-0002](./adr/0002-preview-backends.md).
- Scheduler/cancellation: reserved lanes keep file operations under
  preview storm at 8.3 ms p99; a shared FIFO pool degrades to 807 ms.
  Cancellation with 4 ms chunks is at 3.3 ms p99, with 64 ms chunks at 44 ms.
  Waiting jobs are removed from the queue in ~2 µs. Details:
  [`SPIKE-REPORT-scheduler.md`](./SPIKE-REPORT-scheduler.md),
  [ADR-0004](./adr/0004-scheduler-cancellation.md).

- ~~Wireframes and UX flows (main window, dialogs, Task-Manager, Command
  Palette).~~ **done**; see [`WIREFRAMES.md`](./WIREFRAMES.md).
- ~~Spike: `GtkListView` with 10k/100k/500k entries.~~ **done**
- ~~Spike: GtkSourceView with large files, image decode, PDF page,
  archive list, video frame.~~ **done** (values and license finding in the
  preview report; pdfium evaluation before M2)
- ~~Spike: keymap parser incl. sequences, Which-Key, modal input.~~
  **done** (parser + Which-Key data + GDK keyval mapping; modal
  input follows in M1)
- ~~Spike: scheduler/cancellation with copy/preview.~~ **done**
  (lanes, priorities, chunk cancellation; see scheduler report and ADR-0004)
- ~~Decision: reuse Yazi crates or clean-room.~~
  **decided:** clean-room ports, see [ADR-0003](./adr/0003-yazi-crates.md)
- ~~Decision: name, license, minimum GTK versions, config path.~~
  **decided** (ADR-0001); working title `zuki`, trademark check before M3 open.
- **Exit:** spike report with measurements, updated plan, clickable
  prototype (optional).

### M1 – MVP "Daily Driver" (approx. 6–8 weeks)

**Goal:** Local file manager that replaces Yazi in everyday use.

- Three-panel layout, tabs, navigation, history, breadcrumb, hidden files.
- Selection, visual mode, copy/cut/paste, trash/delete, create, rename.
- Task-Manager with progress/cancel.
- Preview: text/code, image, folder, JSON, binary; PDF/archive as SHOULD.
- Sorting, filtering, incremental find.
- System clipboard, drag & drop, context menus.
- Opener rules + "Open with".
- Config: `yazi.toml`/`keymap.toml`/`theme.toml` (core fields), hot reload.
- Status line, toasts, help, command palette.
- `yz` basics: open app, `--cwd-file`, `--chooser-file`.
- **Exit:** All MUST requirements from `REQUIREMENTS.md` met; 50k files
  fluid; no data-loss bugs in integration tests; package for Arch
  installable.

**Progress (2026-11-05):** First vertical slice in place.

- Cargo workspace with `zuki-config`, `zuki-scheduler`, `zuki-core`, `zuki-fs`,
  `zuki-preview`, `zuki-ui` and root binary `zuki`; Edition 2024, MSRV 1.92.
- Keymap parser from the spike ported (17 tests), including the embedded
  Yazi default keymap and import from `~/.config/yazi/keymap.toml`.
- Scheduler with six lanes, priorities, FIFO and cooperative cancellation
  ported (6 integration tests).
- GTK window: Miller Columns with `GtkPaned` (parent directory |
  current directory | preview), `GtkListView` with `SingleSelection`,
  HeaderBar (back/forward/reload/hidden), status line and
  keymap controller with sequence timeout.
- Reusable bottom overlay (`GtkRevealer`) shows the
  Which-Key continuations as a 460 px card with key + description; it
  closes on exact binding, `Esc` or after a 3 s timeout.
- Parent column loads in the listing lane worker, highlights the current `cwd`
  and jumps to a different directory on click (generations/cancel
  against stale results).
- Preview in worker: text (16 MiB), JSON (8 MiB, pretty), directory
  (500 entries), binary hexdump (4 KiB) and images via GdkPixbuf
  (64 MiB file, 2560 px edge and 40 MP pixel budget).
- Open file via `Gio.AppInfo` in the process lane; `y` puts the path
  into the system clipboard.
- UI smoke test via `--smoke-ms`/`--smoke-keys` including Which-Key status;
  CI skeleton with Arch container, fmt, clippy, tests and Xvfb smoke.
- **Animations:** The directory change fades the middle column via
  crossfade (`GtkStack` with two list surfaces, 140 ms). This respects
  `gtk-enable-animations` or `prefers-reduced-motion`; Finder zoom remains
  deliberately out due to snapshot/overlay effort and conflicts with incremental listing.
- **Sorting:** `SortBy::Alphabetical|Extension|Modified|Size` + `SortOrder`
  in `AppState`; Yazi's `,` sequences (`,m`, `,e`, `,s`, `,a`, `,M/E/S/A`)
  dispatch `Action::SetSort`, reload follows immediately.
- **Incremental listing:** `read_directory_incremental` streams batches of
  300 entries; the UI processes them without a path filter (old jobs die via
  job cancellation on reload).
- **File operations (M1 status):** `y`/`x` (copy/cut), `p`/`P` (paste),
  `r` (rename) and `a` (create) work e2e. Rename/create go through
  modal `AdwDialog` prompts; FS ops run in the FileOps lane of the scheduler.
  Rename/cut/paste finish with an automatic reload of the cwd directory.
- **"Open with …" (`O` / `Shift+Enter`):** `open --interactive` opens a
  modal selection menu of all apps that GIO has registered for the MIME type
  (icon, name, subtitle); the default is marked. Selection starts the app
  asynchronously via `launch_uris_async`. Folders are rejected with the hint
  "Use Enter to open folders". 4 core tests: file case, folder rejection,
  empty list, filtered view.
- **Visual mode:** core state with anchor/cursor; `v` toggles, `Esc` ends it.
  The status line shows `[VISUAL lo..hi]` and highlights the mode in accent color.
- **Multi-selection:** persistent `selected: BTreeSet<usize>` in AppState
  (`entries` indices, filter-stable). `<Space>` toggles (Yazi's
  `[ "toggle", "arrow 1" ]` chain), `<C-a>`/`toggle_all --state=on`
  selects all visible, `<C-r>` inverts. Visual mode can be
  committed to the persistent set via `CommitVisual`. `Esc` runs the
  cascade visual exit → selection clear → filter clear. Ops (`y`, `d`,
  `D`, `r`) use `focused_paths()`: persistent > visual > cursor. The UI
  highlights selected rows with `.zuki-selected` (accent background,
  3 px accent border, bolder font) and additionally prefixes "●" in the
  name; the status line shows `[SELECTED n]`. Reload/directory change
  clears the selection, filter change does not. 8 unit tests cover
  toggle/C-a/C-r/invert/commit/Esc cascade/priority.
- **Trash/delete:** `d` trash-es via `gio::File::trash` with permanent
  fallback; `D` deletes irreversibly. Both ways with `AdwAlertDialog`
  confirmation and FileOps worker. The visual range or cursor is taken.
- **Find (`/`, `?`, `n`, `N`):** incremental search in the inline prompt at the bottom.
  Smart case (all lowercase → insensitive, otherwise sensitive). Backward search
  via `?`. `n`/`N` repeat the last search forward/backward; the
  find state (`find_last`) survives Enter. The cursor jump also updates
  the preview. 7 unit tests in the reducer cover wrap, direction, smart case,
  arrow state and error messages.
- **Filter (`f`):** inline prompt at the bottom edge, live filtering while
  typing (smart case like find). The filter model keeps `entries` complete
  and maintains a derived view (`visible_indices`); cursor, movement,
  visual mode, find and remove operate in the visible space. Reload/
  directory change resets the filter (Yazi parity). Enter closes
  the prompt and keeps the filtering; Esc in the prompt aborts and restores
  the full list. Additionally, `Esc` in normal mode clears an
  active filter (cascade: visual exit → filter clear, like Yazi's
  `escape` binding). Status: "N of M entries (filtered)". 11 unit tests
  cover cursor preservation, clamp, smart case, empty hits, visual mode,
  reload reset and the Esc cascade.
- **Single instance:** normal mode is GApplication single-instance; smoke
  tests set `ApplicationFlags::NON_UNIQUE` so that parallel Xvfb runs
  do not attach to a possibly running user instance.
- **Open in M1:** tabs, Task-Manager, context menus/DnD, hot reload,
  `yz` CLI, command palette, 50k acceptance, Arch package, search (`s`/`S` via
  fd/rg).

### M2 – Yazi core parity (approx. 8–12 weeks)

**Goal:** The typical Yazi power features and integrations.

- Search with `fd`/`rg`/`rga`, flat view, result actions.
- Bulk rename, bulk create, extract/create archives.
- Shell commands, blocking processes, terminal integration.
- Complete opener/previewer/preloader rules.
- Themes/flavors incl. tmTheme conversion; icon modes.
- Session restore, multi-instance DDS, `yz pub`/`emit`.
- VFS: GVfs + SFTP; mount manager.
- Lua: functional plugins, previewers, preloaders, `init.lua`.
- Git integration (status/stage/diff).
- Responsive layout, accessibility, fine-tuning.
- **Exit:** parity harness: all Yazi default keybindings resolved, all
  default openers/previewers present, SHOULD requirements met.

### M3 – Ecosystem & polish (approx. 6–10 weeks)

**Goal:** 1.0 candidate.

- Native declarative UI plugin API.
- Plugin/flavor package manager incl. GUI management.
- rclone integration.
- File chooser portal backend (optional).
- i18n (German/English), RTL preparation.
- Flatpak, Arch PKGBUILD, Debian package, AppStream, manpage/completions.
- Performance, memory and security audit.
- Crash recovery, diagnostics export, `yz doctor`.
- **Exit:** 1.0 release criteria; reproducible builds; documented
  compatibility boundaries.

### M4 – 1.0 and beyond

- Stabilization, bug fixes, upstream observation (Yazi versions).
- Optional: Windows/macOS, cloud VFS, additional plugins.
- Long-term: examine whether parts of the Yazi crates can be
  adopted as maintained libraries.

---

## 5. Testing and quality strategy

### 5.1 Test types

- **Unit:** reducer/actions, keymap parser, sort/filter logic, config merge,
  URL/path logic, template expansion, preview selection.
- **Integration:** tempdir fixtures for copy/move/trash/symlink/permissions/
  Unicode/NFC-NFD/broken symlinks/conflicts; scheduler cancel; config reload.
- **Property tests:** total ordering of sorts, filter idempotence,
  quote/template round-trips, parser round-trips.
- **UI smoke:** start under Xvfb/Weston headless, window construction, dialogs,
  keyboard navigation, screenshot golden tests for light/dark/high contrast.
- **Parity harness:** load Yazi default configs; every action, every opener,
  every previewer is checked against the implementation. Missing entries
  must be justified in `unsupported.toml`.
- **Performance:** Criterion for listing/sort/filter/preview; startup time;
  memory profiles with heaptrack; optional CI budgets.
- **Fuzzing:** TOML configs, keymap, shell templates, archive paths,
  preview inputs (images/PDF/archives).
- **Security:** shell injection via file names, zip slip, symlink
  traversal, IPC permissions, plugin timeouts, secret leaks in logs.

### 5.2 CI

- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`,
  `cargo doc`, `cargo deny`, `cargo audit`.
- Builds on Arch (current), Ubuntu 24.04 (GTK minimum), Fedora (current).
- Flatpak build.
- Nightly: parity harness + performance smoke.

### 5.3 Definition of done (global criteria)

A requirement is considered met when:

1. implementation + tests exist,
2. the acceptance criteria in `REQUIREMENTS.md` are met,
3. no blocking I/O happens on the main thread,
4. error cases produce an understandable UI message,
5. keyboard and mouse operation work,
6. the documentation/keymap help is updated.

---

## 6. Performance budgets (target values)

| Metric | Target |
|---|---|
| Cold start until window visible | < 500 ms (SSD), warm < 250 ms |
| 10k file directory until first paint | < 100 ms |
| 100k files until first paint | < 400 ms, then incremental |
| Scrolling with 100k entries | 60 fps, no hitches > 16 ms |
| Text preview first paint | < 50 ms (small file) |
| Image preview (cache hit) | < 50 ms |
| Image preview (decode) | < 250 ms for typical photos |
| PDF page | < 500 ms |
| First search hits (100k files) | < 300 ms |
| Copy throughput | ≥ 90 % of `cp` on the same FS |
| Cancel latency visible preview | < 16 ms (4–8 ms chunks) |
| Cancel latency file operations | < 200 ms |
| Idle memory | < 150 MB |
| Memory with 100k entries | < 300 MB |
| Default cache | 1 GB disk, 256 MB RAM (configurable) |
| Main-thread work per frame | < 8 ms |

---

## 7. Risks and countermeasures

| Risk | Impact | Countermeasure |
|---|---|---|
| Scope explosion (Yazi = years of work) | project never finished | parity tiers, MVP first, parity matrix, deliberate non-goals |
| `GtkListView` does not scale to 500k | hitches, memory | M0 spike; fallback: own virtualized widget behind `FileListView` interface |
| Plugin API not 1:1 mappable | Yazi plugins don't run | display list adapter + new declarative API; compatibility matrix; clear errors |
| Config semantics deviate | users surprised | Yazi defaults as test data, hot reload, warnings, parity harness |
| Data loss on copy/move/delete | loss of trust | temp+rename, conflict dialogs, integration tests, no silent overwrites, quit warning |
| Parser safety (images/PDF/archives) | crash/exploit | worker isolation, limits, timeouts, Flatpak, fuzzing |
| GPL/AGPL backend | license conflict with MIT | M0 license check; pdfium/pdftoppm instead of Poppler, GStreamer instead of ffmpeg (ADR-0002) |
| Memory spikes in preview | OOM, hitches | pixel/byte budgets, downscale, text limit, workers (ADR-0002) |
| Non-cancelable backend calls | visible hangs despite cancel | budgets before decode, chunking, process isolation if needed (ADR-0004) |
| Shared worker pool | head-of-line blocking | reserved lanes for FileOps/listing/preview (ADR-0004) |
| libarchive bundling | builds break, distribution conflict | system libarchive with own streaming FFI; no `libarchive2` |
| Shell injection via file names | code execution | template expansion with correct quoting, `--` support, tests with malicious names |
| IPC permissions | local attacks | socket `0600`, peer credentials, no remote binds, actions local only |
| GTK version fragmentation | builds break | minimum versions, CI matrix, feature gates |
| Yazi upstream changes | compatibility drifts | pin version, import data, no dependency on internals |
| Wayland/X11 differences (DnD, clipboard) | features broken | test matrix for both backends, fallbacks |
| inotify limits | watcher misses changes | per-directory watcher, debounce, manual refresh, fallback |
| Nerd fonts missing | broken icons | icon mode "GTK Symbolic" as default, font detection |
| Remote VFS latency | hanging UI | async, cancel, cache, limits, offline states |

---

## 8. Decided fundamental questions

**Confirmed on 2026-11-05.** These decisions are binding for M0/M1 and
documented as [ADR-0001](./adr/0001-fundamental-decisions.md).

| # | Question | Decision | Rationale |
|---|---|---|---|
| 1 | **Stack** | Rust + gtk4-rs 0.11 + libadwaita | performance, tokio-based I/O, `mlua` plugin host, good packaging |
| 2 | **Name** | **Zuki** (2026-11-28, ADR-0006) | yazi lineage via "z"; `zuki` free on crates.io, GitHub checked; repo and binary share the name |
| 3 | **Config** | own `$XDG_CONFIG_HOME/zuki/` + import from `$XDG_CONFIG_HOME/yazi/` | no write conflicts with Yazi; import assistant preserves compatibility |
| 4 | **Plugin parity** | functional/previewer/preloader plugins largely compatible; UI plugins via new declarative GTK API | large intersection without Ratatui dependency |
| 5 | **Platforms** | Linux first (Wayland + X11); Windows/macOS after 1.0 | focus on GTK/GNOME integration and testable quality |
| 6 | **Yazi crates** | M0 spike examines `yazi-fs`, `yazi-vfs`, `yazi-dds` behind own ports | reuse possible without coupling to TUI internals |
| 7 | **M1 scope** | preview: text/image/folder/JSON/binary; PDF/archive/video in M2 | fast daily driver, lower backend risk in the MVP |
| 8 | **License** | MIT with attribution for adopted Yazi data | compatible with Yazi and the ecosystem |

**Remaining detail decisions** (not M1-blocking): final
product name and trademark check, Flatpak app ID, cache quota in detail,
feature gates for GTK versions beyond 4.14.

---

## 9. Next step after approval

1. ~~Confirm the decisions from section 8.~~ **Done on 2026-11-05.**
2. M0 spikes as throwaway code in `spikes/` (not part of the product).
3. Finalize wireframes/UX flows.
4. Set up the Cargo workspace and CI skeleton.
5. First vertical slice: window → directory list → selection → preview →
   copy/trash → Task-Manager.

The detailed requirements are in
[`REQUIREMENTS.md`](./REQUIREMENTS.md).
