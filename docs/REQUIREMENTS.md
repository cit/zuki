# Zuki – Requirements

**As of:** 2026-11-05  
**Name:** Zuki (repository `zuki`)  
**Reference:** Yazi 26.9.1 · [`PLAN.md`](./PLAN.md)  
**Status:** M1 – first vertical slice implemented; requirements are being checked off incrementally.

---

## 0. Purpose and Structure of This Document

This document defines **what** the application must do. The technical
**how** part lives in [`PLAN.md`](./PLAN.md); in case of conflict this document
prevails for functional scope, and the plan prevails for architecture and technology.

The requirements are:

- **numbered** and individually testable (traceability in tests and the Parity Harness),
- **prioritized** as MUST / SHOULD / COULD,
- **assigned to milestones** M0–M4 (see plan, section 4),
- **equipped with acceptance criteria** wherever the criterion is not self-explanatory.

### 0.1 Priorities

| Priority | Meaning |
|---|---|
| **MUST** | Without this requirement, the respective milestone is not achieved. |
| **SHOULD** | Highly desirable; any deviation requires a documented rationale. |
| **COULD** | Optional extension, may be postponed. |

### 0.2 Parity Levels (Reference to Yazi)

| Level | Meaning | Target Milestone |
|---|---|---|
| **P0 – Core** | Replace Yazi in everyday use as a local file manager | M1 |
| **P1 – Pro** | Yazi-typical pro features (search, archives, VFS, plugins, DDS) | M2 |
| **P2 – Ecosystem** | Extensibility, package manager, system integration, polish | M3 |
| **P3 – Terminal-specific** | deliberately replaced, not replicated | – |

"Equal functional scope" means: **every P0/P1/P2 capability is either
implemented or tracked in `unsupported.toml` as not applicable, with a
rationale.** It does not mean that terminal internals are replicated.

### 0.3 Legend of Requirement IDs

`FR-<Area>-<Number>` functional, `NFR-<Area>-<Number>` non-functional,
`INT-<Number>` integration/compatibility, `SEC-<Number>` security,
`UX-<Number>` usability/accessibility.

---

## 1. Product Goal and Users

**Goal:** A native GTK4/libadwaita file manager for Linux that combines
Yazi's way of working (keyboard-centric, three panels, preview, tabs,
Task-Manager, configurable openers/keymaps) with a real desktop interface.

**Primary user groups**

1. **Yazi users** who want to keep using their keymap/theme/openers.
2. **Keyboard-oriented power users** who need a fast local file manager with
   preview and bulk operations.
3. **GNOME users** looking for a native file manager with Wayland, DnD,
   clipboard and portal integration.

**Non-goals (v1.0):** terminal emulation as a primary feature, cloud sync,
own filesystem implementation, Windows/macOS support, full 1:1
compatibility for Ratatui-drawing UI plugins.

---

## 2. Functional Requirements

### 2.1 Window, Tabs and Layout

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-WIN-001 | MUST | M1 | Main window with `AdwApplicationWindow`, toolbar and status line. | Window starts, toolbar and status visible. |
| FR-WIN-002 | MUST | M1 | Three-panel layout: parent directory, current directory, preview. | All three panels visible at the same time; widths adjustable via `GtkPaned`. |
| FR-WIN-003 | MUST | M1 | Panels individually showable/hideable, state is persisted. | Toggle via keymap/command palette; restart restores the state. |
| FR-WIN-004 | MUST | M1 | Multiple tabs with `AdwTabView`; new, closable, reorderable tab. | Tabs operable via keyboard and mouse; closing does not prompt unnecessarily. |
| FR-WIN-005 | MUST | M1 | Each tab has its own CWD, cursor, selection, sorting, filter and history. | Switching tabs restores exactly this state. |
| FR-WIN-006 | SHOULD | M2 | Responsive layout: parent panel and preview give way in a narrow window. | When the minimum width is exceeded, the file list remains operable. |
| FR-WIN-007 | SHOULD | M2 | Multiple windows (multi-window) each with its own tab set. | `--new-window` opens an independent window. |
| FR-WIN-008 | COULD | M3 | Grid/tile view as an alternative to the list view. | Switchable, preview and selection remain functionally equal. |

### 2.2 Navigation and File List

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-NAV-001 | MUST | M1 | Directory listing asynchronously, without blocking I/O in the main thread. | UI remains operable with 100k entries and slow mounts. |
| FR-NAV-002 | MUST | M1 | Navigation: in, out, to home, to parent directory, to an arbitrary path. | All targets reachable via keyboard and breadcrumb. |
| FR-NAV-003 | MUST | M1 | History with forward/back per tab. | Behavior matches browser history; no loss on reload. |
| FR-NAV-004 | MUST | M1 | Breadcrumb bar and path input (Ctrl+L) with completion. | Invalid paths produce an understandable error, no crash. |
| FR-NAV-005 | MUST | M1 | Toggle hidden files on/off (default: off, like Yazi). | Toggle takes effect immediately, state per tab. |
| FR-NAV-006 | MUST | M1 | Symlinks are recognized as such and optionally followed; broken symlinks are visible and not broken-on-click. | Broken link shows target and error state. |
| FR-NAV-007 | MUST | M1 | Cursor movement: up/down, page, beginning/end, first/last element. | Consistent with the Yazi default keymap. |
| FR-NAV-008 | MUST | M1 | Directories are reloaded incrementally (streaming) when entering/leaving, not only when complete. | First Paint well before the complete listing. |
| FR-NAV-009 | SHOULD | M2 | Bookmarks/quick access (Home, Downloads, trash, mounts, configurable places). | Sidebar and command palette access them. |
| FR-NAV-010 | SHOULD | M2 | Directory watcher updates lists on external changes (debounced, without cursor jump). | New/deleted file appears within ~1 s; cursor stays on the same entry. |
| FR-NAV-011 | COULD | M3 | "Recently visited" list and jump list. | – |

### 2.3 Selection, Visual Mode and Clipboard

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-SEL-001 | MUST | M1 | Single and multiple selection (Ctrl/Shift, toggle). | Selection remains stable across sort/filter changes (URL-based). |
| FR-SEL-002 | MUST | M1 | Visual mode with range selection and extension. | Like Yazi: start, move, end, action on range. |
| FR-SEL-003 | MUST | M1 | "Select all", "deselect", "invert selection". | – |
| FR-SEL-004 | MUST | M1 | Yank (copy/cut) with visible state in the status line. | Copy/cut of multiple files and directories possible. |
| FR-SEL-005 | MUST | M1 | Paste into current directory incl. conflict handling. | No silent overwrite. |
| FR-SEL-006 | MUST | M1 | System clipboard integration: write/read text URIs and GNOME copied files. | Paste in Nautilus/Files and vice versa works. |
| FR-SEL-007 | SHOULD | M2 | Cross-tab and cross-window yank (cross-instance). | Copy in instance A, paste in instance B. |
| FR-SEL-008 | SHOULD | M2 | Drag & drop within the app and out/in from outside (GDK-DnD). | Internal move semantics, external copy semantics, honor modifiers. |
| FR-SEL-009 | COULD | M3 | Selection by pattern/glob/regex. | – |

### 2.4 File Operations and Task-Manager

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-OPS-001 | MUST | M1 | Copy files and directories recursively, with progress and cancel. | Cancellation leaves no half-finished target file (temp + atomic rename). |
| FR-OPS-002 | MUST | M1 | Move (rename on the same FS, otherwise copy+delete). | No data loss on errors; source is preserved on copy error. |
| FR-OPS-003 | MUST | M1 | Delete into the Freedesktop trash; permanent deletion only after confirmation. | Trash file appears in the system trash and is restorable. |
| FR-OPS-004 | MUST | M1 | Create: file, directory (also nested). | Name conflicts are caught. |
| FR-OPS-005 | MUST | M1 | Rename with the full name preselected; no extension truncation. | Unicode and spaces are preserved. |
| FR-OPS-006 | MUST | M1 | Conflict dialog: skip, overwrite, rename, "for all", cancel. | Every option works correctly on all subsequent conflicts. |
| FR-OPS-007 | MUST | M1 | Task-Manager: running/waiting/failed/completed, progress, speed, ETA, current path, log, cancel, retry. | Every task is cancellable; cancel latency < 200 ms. |
| FR-OPS-008 | MUST | M1 | Warning on exit with running tasks (wait/cancel/exit anyway). | No silent cancellation of running write operations. |
| FR-OPS-009 | MUST | M1 | Errors per file are collected and shown in the task log; one error does not stop the overall job. | Partially failed jobs are recognizable as such. |
| FR-OPS-010 | SHOULD | M2 | Bulk rename (pattern, numbering, regex, preview). | Preview shows old → new; conflicts block execution. |
| FR-OPS-011 | SHOULD | M2 | Bulk create (multiple files/folders from list/pattern). | – |
| FR-OPS-012 | SHOULD | M2 | Create symlink and hardlink (relative/absolute). | Target resolution correct; error on unsupported FS. |
| FR-OPS-013 | SHOULD | M2 | Change permissions (chmod) and show metadata (size, timestamps, UID/GID, inode, MIME). | Changes take effect immediately in the list. |
| FR-OPS-014 | SHOULD | M2 | Metadata (timestamps, permissions, xattrs where possible) preserved on copy. | Comparison test against `cp -a` expectation. |
| FR-OPS-015 | COULD | M3 | Duplicate detection (hash) and "find duplicates". | – |

### 2.5 Sorting, Filtering, Finding, Searching

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-SORT-001 | MUST | M1 | Sorting by name, size, modification time, type/extension; ascending/descending; directories first (configurable). | Total order, deterministic, case-insensitivity configurable. |
| FR-SORT-002 | MUST | M1 | Sorting per tab, default from config. | New tab takes the default, existing tab keeps its own choice. |
| FR-FILT-001 | MUST | M1 | Filter (glob/substring) on visible entries, without re-reading the directory. | Filter is idempotent and reversible. |
| FR-FIND-001 | MUST | M1 | Incremental find in the list (next/previous hit, wrap-around optional). | Hits are highlighted; Esc restores the state. |
| FR-SRCH-001 | SHOULD | M2 | Recursive search in the current directory via `fd` (default), with fallback to an internal walker. | First hits < 300 ms with 100k files; result list streams. |
| FR-SRCH-002 | SHOULD | M2 | Content search via `rg` (optionally `rga` for archives/PDF), configurable arguments. | Hits show file, line, context; jump to line. |
| FR-SRCH-003 | SHOULD | M2 | Flat view of search hits with actions (open, show in folder, copy, delete). | Actions act on hit URLs, not on the list. |
| FR-SRCH-004 | SHOULD | M2 | Search cancellable and with a progress indicator. | Cancel terminates the subprocess and cleans up the state. |
| FR-SRCH-005 | COULD | M3 | Search history and saved searches. | – |

### 2.6 Preview

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-PRV-001 | MUST | M1 | Preview for text/code with syntax highlighting (GtkSourceView) and a size limit. | Large files are truncated and marked as truncated. |
| FR-PRV-002 | MUST | M1 | Preview for images (PNG/JPEG/WebP/GIF/SVG), scaled and preserving aspect ratio. | No flicker on hover change; stale results are discarded. |
| FR-PRV-003 | MUST | M1 | Preview for directories (compact list/grid). | Counts entries, shows types. |
| FR-PRV-004 | MUST | M1 | Preview for JSON, binary files (hex) and unknown types (metadata + icon). | Never an empty area without explanation. |
| FR-PRV-005 | SHOULD | M2 | PDF preview via `PdfRenderer` port (pdfium, fallback `pdftoppm`), page by page. Poppler is excluded because of the GPL. | First page < 500 ms; paging possible. |
| FR-PRV-006 | SHOULD | M2 | Archive preview (streamed listing via the system libarchive), without full extraction. | Entries, sizes, nested paths rendered safely; first entries < 100 ms. |
| FR-PRV-007 | SHOULD | M2 | Video preview (first frame, duration, resolution via GStreamer), audio metadata. | Missing GStreamer plugins lead to a clean fallback. |
| FR-PRV-008 | MUST | M1 | Preload of next/previous files, cancellable, low priority. | No impact on typing/scroll latency. |
| FR-PRV-009 | MUST | M1 | Persistent thumbnail cache with quota and `yz cache clear\|size`. | Cache key contains URL, mtime, size, config. |
| FR-PRV-010 | MUST | M1 | Configurable limits for file size, pixels, archive entries and time. | Exceeding produces a note, no crash. |
| FR-PRV-011 | SHOULD | M2 | Own previewers from Lua and configurable preview rules. | See FR-PLG-004. |
| FR-PRV-012 | COULD | M3 | Preview for remote files with opt-in and a size limit. | – |
| FR-PRV-013 | COULD | M2 | Office document preview (ODF, OOXML, legacy MS formats) via an optional LibreOffice conversion, cached, paging possible. | Cached revisit is instant; missing LibreOffice falls back cleanly. |
| FR-PRV-014 | COULD | M3 | Network capture preview (pcap/pcapng): summary and packet list, own bounded parser; optional tshark upgrade. See `docs/BACKLOG.md`. | No hex dump for captures; corrupt files fall back cleanly. |

### 2.7 Opening, Openers and Shell

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-OPEN-001 | MUST | M1 | Open with system default (GAppInfo) and an "Open with …" dialog. | Multiple selection opens multiple files correctly. |
| FR-OPEN-002 | MUST | M1 | Yazi opener rules: `%s`, `%S`, `%d`, `%h`, `%sN`, `%%`, `block`, `orphan`, `desc`, `for`. | Template expansion is quoting-safe (SEC-003). |
| FR-OPEN-003 | MUST | M1 | "Always open with" writes a user rule without modifying the system file. | Rule survives restart and is editable. |
| FR-OPEN-004 | SHOULD | M2 | Execute a shell command in the current directory; blocking processes with cancel. | Output/exit code is displayed. |
| FR-OPEN-005 | SHOULD | M2 | External terminal for interactive shell/commands (configurable). | Missing terminal produces a clear note. |
| FR-OPEN-006 | COULD | M3 | Optional embedded VTE widget. | – |

### 2.8 Keymap and Usability

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-KEY-001 | MUST | M1 | Parser for Yazi notation: `a`, `<C-a>`, `<S-Tab>`, `<Enter>`, `<F1>`, `<D-…>`, sequences. | Roundtrip tests for all default bindings. |
| FR-KEY-002 | MUST | M1 | Contexts `mgr`, `tasks`, `spot`, `pick`, `input`, `confirm`, `cmp`, `help`. | Wrong context does not trigger. |
| FR-KEY-003 | MUST | M1 | Actions with arguments (`open --interactive`, `sort --by=size --reverse`, …). | Unknown action/argument produces a diagnostic, no crash. |
| FR-KEY-004 | MUST | M1 | `prepend_keymap`, `append_keymap`, replace, `noop`, `for = "linux"\|…`. | Merge semantics identical to Yazi for default data. |
| FR-KEY-005 | MUST | M1 | Sequences with a Which-Key popover after the first key; timeout configurable. | `g g`, `c d` work; Esc aborts. |
| FR-KEY-006 | MUST | M1 | Modal input (Normal/Insert/Visual) in input widgets incl. word movement, history, undo/redo, completion. | Keymap controller is disabled in the text field, except global shortcuts. |
| FR-KEY-007 | MUST | M1 | Conflict check on load: duplicate bindings, unknown actions, TUI-only actions. | Diagnostics dialog lists file, line, problem. |
| FR-KEY-008 | MUST | M1 | Usual GTK handling in parallel: context menu, toolbar, command palette (Ctrl+K), help (F1/`?`). | Every keymap action is also findable via the palette. |
| FR-KEY-009 | SHOULD | M2 | Complete Yazi default keymap resolved or justified in `unsupported.toml`. | Parity harness green. |

### 2.9 Configuration, Theme and Icons

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-CFG-001 | MUST | M1 | Reads `yazi.toml`, `keymap.toml`, `theme.toml`, `vfs.toml` from `$XDG_CONFIG_HOME/zuki/`; `YAZI_CONFIG_HOME` is respected. | Missing files → defaults without error. |
| FR-CFG-002 | MUST | M1 | Import assistant for existing `~/.config/yazi/` configs with preview. | Import is optional, idempotent and overrides nothing without asking. |
| FR-CFG-003 | MUST | M1 | App options in `zuki.toml` (`[gtk]`, `[window]`, `[cache]`, `[preview]`, `[keys]`). | Yazi files remain unmodified. |
| FR-CFG-004 | MUST | M1 | Hot reload for keymap/theme/preview rules; last valid config remains active on errors. | Errors show line/column; app remains operable. |
| FR-CFG-005 | MUST | M1 | Unknown/TUI-only fields produce warnings, no abort. | Diagnostics dialog collects them. |
| FR-CFG-006 | MUST | M1 | `theme.toml`/`flavor.toml` are turned into GTK CSS variables; dark/light and system dark mode. | Theme change without restart. |
| FR-CFG-007 | SHOULD | M2 | `tmtheme.xml` → GtkSourceView style scheme; unmappable attributes documented. | Code preview follows the theme. |
| FR-CFG-008 | MUST | M1 | Icon modes: GTK symbolic (default), Nerd Font (with font detection), emoji. | Missing Nerd Font falls back cleanly to symbolic. |
| FR-CFG-009 | SHOULD | M2 | Filetype rules (MIME/URL/`is`) for icons and display. | Rule priority like Yazi. |
| FR-CFG-010 | SHOULD | M2 | Install/select flavors (also via package manager). | Active flavor is visible and persistent. |

### 2.10 Session, Persistence and Restoration

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-SES-001 | MUST | M1 | Persistence of window size, panel ratio, visibility, last directory. | Restart restores the state. |
| FR-SES-002 | SHOULD | M2 | Full session restore: tabs, CWDs, cursor, sorting, selection. | Restore is switchable off and error-robust (deleted paths). |
| FR-SES-003 | SHOULD | M2 | Crash recovery: last consistent state, note to the user. | No endless crash loop through a corrupted session. |
| FR-SES-004 | COULD | M3 | Named sessions/workspaces. | – |

### 2.11 Plugins and Extensibility

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-PLG-001 | SHOULD | M2 | Lua runtime (5.5) with `init.lua`, plugin directories `plugins/<name>.yazi/`, `flavors/<name>.yazi/`. | `init.lua` is executed on start; errors isolated. |
| FR-PLG-002 | SHOULD | M2 | Function plugins `entry(self, job)` incl. `@sync`, arguments and error return. | Example plugin from the Yazi docs runs. |
| FR-PLG-003 | SHOULD | M2 | `ya.*` subset: `emit`, `sync`, `dbg`, `err`, `notify`, `confirm`, `input`, `pick`, `readable_size`, `target_family`, `user_name`, `group_name`, `host_name`, `highlight`, cache/preview helpers. | Unsupported function returns a clear error. |
| FR-PLG-004 | SHOULD | M2 | Previewers `peek(job)`/`seek(job)` with display lists or image/file reference. | Simple Yazi previewer works without Ratatui. |
| FR-PLG-005 | SHOULD | M2 | Preloader `preload(job)` with cached results. | Results appear in the preview. |
| FR-PLG-006 | COULD | M3 | Declarative GTK UI API (`ui.box`, `ui.label`, `ui.image`, `ui.list`, `ui.button`). | No raw GTK access from Lua. |
| FR-PLG-007 | SHOULD | M2 | Timeouts, cancellation and error isolation for plugins. | Faulty plugin does not crash the app. |
| FR-PLG-008 | SHOULD | M3 | Package manager `yz pkg add\|delete\|list\|install\|upgrade` in Yazi `package.toml` format. | Lockfile, revision and hash are checked. |
| FR-PLG-009 | COULD | M3 | GUI management for plugins and flavors. | – |

### 2.12 VFS, Remote and Mounts

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-VFS-001 | MUST | M1 | Unified `Url` type for local paths and future schemes (`sftp://`, `smb://`, `trash://`). | Operations are scheme-aware; file names remain `OsString`. |
| FR-VFS-002 | SHOULD | M2 | `vfs.toml` format with `[sftp.name]`; credentials via agent, key or password prompt. | Passwords never appear in the log. |
| FR-VFS-003 | SHOULD | M2 | GVfs schemes (smb, ftp, webdav, mtp, …) via GIO. | Remote listing is async and cancellable. |
| FR-VFS-004 | SHOULD | M2 | SFTP via `russh`/`russh-sftp` with progress, retry, offline states. | Connection drop produces a clear error state. |
| FR-VFS-005 | SHOULD | M2 | Mount manager via `GVolumeMonitor`/UDisks2: mount, unmount, eject, places sidebar. | Mounts appear/disappear live. |
| FR-VFS-006 | COULD | M3 | rclone integration for cloud targets. | – |
| FR-VFS-007 | SHOULD | M2 | Remote preview only on demand and with a limit. | No large downloads without opt-in. |

### 2.13 DDS, CLI and System Integration

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-DDS-001 | MUST | M1 | Single instance via GApplication; CLI opens path/tab in the running instance. | Second invocation does not create a second window (except `--new-window`). |
| FR-DDS-002 | SHOULD | M2 | DDS server in the app process, Unix socket `$XDG_RUNTIME_DIR/zuki/`, permissions `0600`, versioned handshake. | Foreign users cannot connect. |
| FR-DDS-003 | SHOULD | M2 | Publish/subscribe, persistent `@` topics, `yz pub`/`yz pub-to`, `yz emit`/`yz emit-to`. | Messages only reach authorized instances. |
| FR-DDS-004 | SHOULD | M2 | Built-in events: `cd`, `hover`, `rename`, `bulk-rename`, `@yank`, `move`, `trash`, `delete`, `theme`. | Events are documented and stable. |
| FR-CLI-001 | MUST | M1 | `yz [PATH]` opens the app; `--cwd-file`, `--chooser-file` are written. | Files contain the expected path. |
| FR-CLI-002 | SHOULD | M2 | `yz cache clear\|size`, `yz doctor` (versions, backends, config errors). | `doctor` provides a usable diagnostic without a GUI. |
| FR-CLI-003 | SHOULD | M2 | `--client-id`, `--local-events`, `--remote-events`, `--new-window`, `--debug`. | Options are documented and tested. |
| FR-SYS-001 | MUST | M1 | `.desktop` file, app icon, AppStream metainfo; opens directories via `inode/directory`. | App appears in the GNOME app grid. |
| FR-SYS-002 | SHOULD | M2 | Context menu entry "Open in Zuki" in other file managers. | – |
| FR-SYS-003 | COULD | M3 | XDG portal backend for `org.freedesktop.portal.FileChooser`. | – |
| FR-SYS-004 | SHOULD | M2 | Git integration via the `git` CLI: status markers, stage/unstage, diff preview. | No libgit2 needed; missing Git → feature off. |
| FR-SYS-005 | COULD | M3 | Desktop notification for long tasks in the background. | – |

### 2.14 Archives

| ID | Prio | Ms | Requirement | Acceptance |
|---|---|---|---|---|
| FR-ARC-001 | SHOULD | M2 | Extract archives (zip, tar, 7z, …) via 7-Zip with progress/cancel. | Zip-slip and absolute paths are rejected. |
| FR-ARC-002 | SHOULD | M2 | Create archive from selection (format configurable). | Result verifiable with `7z t`/`tar tf`. |
| FR-ARC-003 | SHOULD | M2 | Password-protected archives: prompt, no logging of the password. | Wrong password → clear error. |

---

## 3. Non-functional Requirements

### 3.1 Performance

| ID | Prio | Requirement | Acceptance |
|---|---|---|---|
| NFR-PERF-001 | MUST | Cold start to visible window < 500 ms (SSD), warm < 250 ms. | Measured in CI smoke, median over 10 runs. |
| NFR-PERF-002 | MUST | 10k entries to first paint < 100 ms; 100k < 400 ms, then incremental. | Benchmark fixture. |
| NFR-PERF-003 | MUST | Scrolling with 100k entries at 60 fps, no jank > 16 ms. | Frame times in profiling. |
| NFR-PERF-004 | MUST | No blocking I/O and no filesystem stat bursts on the main thread. | Code review + `tracing` warnings in the debug build. |
| NFR-PERF-005 | MUST | Main thread work per frame < 8 ms. | Profiling. |
| NFR-PERF-006 | SHOULD | Copy throughput ≥ 90 % of `cp` on the same FS. | Benchmark. |
| NFR-PERF-007 | SHOULD | Cancel latency < 200 ms. | Automated test with a large copy. |
| NFR-PERF-008 | SHOULD | Idle memory < 150 MB; with 100k entries < 300 MB. | heaptrack/Massif. |
| NFR-PERF-009 | SHOULD | Text preview < 50 ms (cache miss, small file), image < 250 ms, PDF page < 500 ms. | Benchmark. |
| NFR-PERF-010 | SHOULD | First search hits < 300 ms with 100k files. | Benchmark with `fd`. |
| NFR-PERF-011 | MUST | Progress updates throttled to ~10 Hz. | No UI flooding with bulk operations. |

### 3.2 Reliability and Data Integrity

| ID | Prio | Requirement | Acceptance |
|---|---|---|---|
| NFR-REL-001 | MUST | No data-loss bugs: copy via temp+rename, move without partial deletion, delete only after confirmation. | Integration tests incl. cancellation/fault injection. |
| NFR-REL-002 | MUST | Crashes or plugin errors corrupt neither user data nor config. | Config is written atomically; last valid config remains. |
| NFR-REL-003 | MUST | Errors are shown to the user in an understandable way (toast/dialog/log), never silently swallowed. | Fault-injection tests. |
| NFR-REL-004 | SHOULD | Resume after a crash without data loss; session restore error-robust. | – |
| NFR-REL-005 | SHOULD | Behavior on a full disk, missing permissions, offline remote and broken symlinks is defined and tested. | – |

### 3.3 Security

| ID | Prio | Requirement | Acceptance |
|---|---|---|---|
| SEC-001 | MUST | No shell injection via file names, URLs or plugin arguments; correct quoting and `--` separation. | Tests with `$(…)`, `;`, backticks, newlines, Unicode. |
| SEC-002 | MUST | Archive extraction prevents zip-slip, absolute paths, symlink escapes. | Fuzzing + targeted fixtures. |
| SEC-003 | MUST | Template expansion in openers is quoting-safe and documented. | Property/unit tests. |
| SEC-004 | MUST | DDS socket only for the owner (`0600`), no remote binds, check peer credentials. | Integration test with a second user. |
| SEC-005 | MUST | Passwords/secrets are never logged; optional storage only via libsecret. | Log scan in test. |
| SEC-006 | MUST | Parsers for images/PDF/archives run in workers with limits, timeouts and error isolation. | Fuzzing, crash-freedom on corrupted files. |
| SEC-007 | SHOULD | Plugins run with user privileges; installation shows a warning; Flatpak additionally sandboxes. | Documented and visible in the UI. |
| SEC-008 | SHOULD | `cargo audit`/`cargo deny` without critical findings in release. | CI. |

### 3.4 Usability and Accessibility

| ID | Prio | Requirement | Acceptance |
|---|---|---|---|
| UX-001 | MUST | All core functions are reachable without a mouse; every action findable via the command palette. | Keyboard-only walkthrough. |
| UX-002 | MUST | Visible focus, sufficient contrast, high-contrast support. | Screenshot golden tests light/dark/HC. |
| UX-003 | MUST | Screen-reader-friendly names/roles for list, panels, dialogs, status. | AT-SPI check. |
| UX-004 | MUST | Destructive actions are clearly recognizable as such and require confirmation if not reversible. | – |
| UX-005 | SHOULD | Undo for rename/create/trash (where safely possible), at least an undo note. | – |
| UX-006 | SHOULD | Progress and errors are visible even for long operations, without blocking the workflow. | – |
| UX-007 | SHOULD | UI language German and English, RTL preparation (COULD). | i18n catalog, no hardcoded strings. |
| UX-008 | SHOULD | Reduced motion/animations respect the system setting. | – |

### 3.5 Portability, Build and Maintainability

| ID | Prio | Requirement | Acceptance |
|---|---|---|---|
| NFR-PORT-001 | MUST | Linux primary; Wayland and X11 are tested. | CI/smoke matrix. |
| NFR-PORT-002 | MUST | GTK **4.14+**, libadwaita **1.5+**, Rust **1.92+** (MSRV, via rustup). | Build on Ubuntu 24.04 (GTK 4.14) and Arch. |
| NFR-PORT-003 | SHOULD | Arch PKGBUILD and Flatpak manifest in M3; `.deb` optional. | Installable and startable. |
| NFR-PORT-004 | SHOULD | Reproducible builds; documented build dependencies. | – |
| NFR-MAINT-001 | MUST | `cargo fmt --check`, `clippy -D warnings`, tests, docs green in CI. | CI. |
| NFR-MAINT-002 | MUST | Core logic (`zuki-core`) testable without GTK; UI is a projection of the state. | Unit tests without a display. |
| NFR-MAINT-003 | MUST | Public APIs documented; ADRs for architectural decisions. | `cargo doc` without warnings. |
| NFR-MAINT-004 | SHOULD | Yazi version pinned; compatibility boundaries documented. | `COMPATIBILITY.md`. |

### 3.6 Internationalization and Localization

| ID | Prio | Requirement | Acceptance |
|---|---|---|---|
| NFR-I18N-001 | MUST | No hardcoded user-visible strings; Fluent catalogs (`data/i18n/<locale>/zuki.ftl`) embedded at compile time, `en` as reference and fallback. | Catalog tests in `zuki_core::i18n` (both catalogs parse, same keys and placeholders). |
| NFR-I18N-002 | MUST | Unicode incl. NFC/NFD, emoji, RTL file names displayed correctly and operated on unmodified. | Fixture tests. |
| NFR-I18N-003 | SHOULD | Date/size format per locale; sizes binary/decimal configurable. | – |

---

## 4. Parity Matrix (Yazi → Zuki)

Status: **planned** for all rows; checked mechanically by the Parity Harness
from M1 onward. "Replacement" = deliberately different, native implementation (P3).

| Yazi Capability | Level | Status | Implementation / Requirement |
|---|---|---|---|
| Directory navigation, history, tabs | P0 | planned | FR-NAV-*, FR-WIN-* |
| Selection, visual mode, yank | P0 | planned | FR-SEL-* |
| Copy/Move/Delete/Trash/Rename/Create | P0 | planned | FR-OPS-* |
| Task-Manager with progress/cancel | P0 | planned | FR-OPS-007/008 |
| Sorting/filter/incremental find | P0 | planned | FR-SORT-*, FR-FILT-*, FR-FIND-* |
| Preview text/image/folder/JSON/binary | P0 | planned | FR-PRV-001…004 |
| Opener rules, "open with" | P0 | planned | FR-OPEN-* |
| Keymap incl. sequences/Which-Key | P0 | planned | FR-KEY-* |
| Yazi configs, theme, icons | P0 | planned | FR-CFG-* |
| System clipboard, DnD | P0 | planned | FR-SEL-006/008 |
| Search (`fd`/`rg`/`rga`), flat view | P1 | planned | FR-SRCH-* |
| Bulk rename, bulk create | P1 | planned | FR-OPS-010/011 |
| Extract/create archives | P1 | planned | FR-ARC-* |
| Shell/processes | P1 | planned | FR-OPEN-004/005 |
| PDF/video/audio preview | P1 | planned | FR-PRV-005/007 |
| Session restore | P1 | planned | FR-SES-002 |
| DDS, `yz pub`/`emit` | P1 | planned | FR-DDS-* |
| VFS: GVfs/SFTP, mounts | P1 | planned | FR-VFS-* |
| Lua: function/previewer/preloader | P1 | planned | FR-PLG-001…005 |
| Git integration | P1 | planned | FR-SYS-004 |
| Flavors, tmTheme | P1 | planned | FR-CFG-007/010 |
| Plugin/flavor package manager | P2 | planned | FR-PLG-008 |
| UI plugins | P2 | planned | FR-PLG-006 (new GTK API) |
| rclone/cloud | P2 | planned | FR-VFS-006 |
| File selection portal | P2 | planned | FR-SYS-003 |
| i18n, Flatpak/packages, A11y polish | P2 | planned | NFR-*, UX-* |
| Kitty/Sixel/Überzug/Chafa | P3 | **Replacement** | `GdkTexture`/`GtkPicture` |
| OSC 52 / xclip / wl-copy | P3 | **Replacement** | GDK-Clipboard |
| Terminal DnD protocol | P3 | **Replacement** | GDK-DnD |
| CSI u / terminal keyboard | P3 | **Replacement** | GDK-Events |
| `suspend` / job control | P3 | **Replacement** | external terminal / VTE optional |
| Ratatui UI plugins (raw buffer) | P3 | **Replacement** | declarative GTK UI API |

**Unsupported actions** are tracked in `unsupported.toml`:

```toml
# Example
[[item]]
id = "suspend"
kind = "action"
reason = "Job control makes sense in a terminal, not in a GTK app."
replacement = "minimize window / external terminal"
```

---

## 5. Global Acceptance Criteria (Definition of Done)

A requirement is considered met if **all** points hold:

1. Implementation exists and is covered by unit/integration tests.
2. The acceptance criterion of this requirement is verifiably met.
3. No blocking I/O on the main thread.
4. Error cases produce an understandable message and no crash.
5. Keyboard **and** mouse operation work (where applicable).
6. Keymap help/command palette and documentation are updated.
7. For Yazi reference: present in the Parity Harness or justified in
   `unsupported.toml`.

### 5.1 Milestone Exit Criteria

| Milestone | Exit |
|---|---|
| **M0** | Spike report with measurements (GtkListView 10k/100k/500k, preview backends, keymap parser, scheduler); decisions from plan §8 confirmed; wireframes. |
| **M1** | All **MUST/M1** requirements met; 50k files smooth; no data-loss bugs in integration tests; Arch package installable; keyboard-only walkthrough passes. |
| **M2** | All **SHOULD/M2** requirements met or postponed with a rationale; Parity Harness: all Yazi default keybindings resolved, all default openers/previewers present. |
| **M3** | 1.0 criteria: all remaining SHOULD met, Flatpak/packages, i18n, A11y audit, security audit, reproducible builds, documented compatibility boundaries. |
| **M4** | Stabilization and maintenance process; optional Windows/macOS/cloud. |

---

## 6. Test Strategy (Reference)

The complete strategy lives in [`PLAN.md`](./PLAN.md), section 5.
Requirement-relevant items in particular:

- **Unit:** Reducer, keymap parser, sorting, filter, config merge, templates.
- **Integration:** Copy/Move/Trash/Symlink/permissions/Unicode/conflicts, scheduler cancel.
- **Property:** total order, filter idempotency, template/parser roundtrips.
- **UI smoke:** Xvfb/Weston headless, keyboard navigation, golden screenshots.
- **Parity Harness:** Yazi default configs against implementation + `unsupported.toml`.
- **Performance:** Criterion, startup, heaptrack, CI budgets.
- **Fuzzing/security:** configs, keymap, templates, archive paths, image/PDF inputs, IPC.

---

## 7. Decisions

**Confirmed on 2026-11-05** (details and consequences:
[ADR-0001](./adr/0001-fundamental-decisions.md)):

| # | Question | Decision |
|---|---|---|
| 1 | Stack | Rust + gtk4-rs 0.11 + libadwaita |
| 2 | Name | **Zuki** (2026-11-28, ADR-0006) |
| 3 | Config | Own directory + import from `~/.config/yazi/` |
| 4 | Plugin parity | Functionally compatible + new declarative GTK UI API |
| 5 | Platforms | Linux first (Wayland/X11) |
| 6 | Yazi crates | M0 spike for `yazi-fs`/`yazi-vfs`/`yazi-dds` |
| 7 | M1 preview | Text/image/folder/JSON/binary; PDF/archive/video in M2 |
| 8 | License | MIT with attribution |

Still open (not M1-blocking): final product name, Flatpak app ID,
cache quota in detail, feature gates for GTK versions above 4.14.

---

## 8. Glossary

| Term | Meaning |
|---|---|
| **Yank** | Copying/cutting of files within the app (not the system clipboard alone). |
| **Opener** | Rule that determines how a file is opened. |
| **Previewer / Preloader** | Plugin or provider that generates the preview respectively preloads. |
| **DDS** | Yazi's inter-instance messaging system (publish/subscribe). |
| **VFS** | Virtual filesystem that unifies local and remote schemes. |
| **Parity Harness** | Automated test that checks Yazi defaults against the implementation. |
| **`unsupported.toml`** | Justified list of deliberately not implemented Yazi capabilities. |
| **P0–P3** | Parity levels (core, pro, ecosystem, terminal-specific). |
