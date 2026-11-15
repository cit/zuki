# Wireframes and UX Flows

- **Status:** Draft for M0/M1
- **Date:** 2026-11-05
- **References:** [`PLAN.md`](PLAN.md) §3.6–3.8, [`REQUIREMENTS.md`](REQUIREMENTS.md),
  [`ADR-0001`](adr/0001-fundamental-decisions.md)

## 1. Principles

1. **Keyboard-first, mouse on equal footing.** Every action is reachable via
   the keyboard; every action reachable with the mouse has a visible
   counterpart in the context menu, the toolbar, or the command palette.
2. **One active focus.** There is always exactly one active area: the parent,
   the current panel, the preview, a dialog, or an overlay. The status line
   shows the mode, and the focus ring is clearly visible.
3. **No invisible modes.** Every state (Visual, Find, Search, Task,
   Which-Key) has a visible indicator and a defined Esc level.
4. **Yazi semantics are preserved.** Keys, sequences, contexts, and actions
   follow the Yazi keymap (see
   [`SPIKE-REPORT-keymap.md`](SPIKE-REPORT-keymap.md)). GTK-typical shortcuts
   are only added where Yazi has no equivalent.
5. **Immediate feedback.** Every input produces a visible reaction within one
   frame: moving the cursor, marking a selection, a spinner only after
   150 ms, errors as banner/toast instead of silent inaction.
6. **Nothing blocks.** Listing, preview, search, and file operations run
   outside the UI thread and are cancellable.

## 2. Window Regions

```
┌────────────────────────────────────────────────────────────────────────────┐
│ A  Tabs: [yazi-gtk ×] [Downloads ×] [+]           B  Path / Search C  ⋮  │
├──────────────────┬──────────────────────────────────┬──────────────────────┤
│ D  Parent         │ E  Current directory             │ F  Preview           │
│                   │                                  │                      │
│  📁 src/          │  📁 src/                         │  ┌────────────────┐  │
│  📄 Cargo.toml    │  📄 Cargo.toml                   │  │ Code / Image / │  │
│▸ 📁 docs/         │▸ 📄 README.md                   │  │ PDF / Archive /│  │
│  📄 README.md     │  📄 LICENSE                      │  │ Video / Folder │  │
│                   │  …                               │  └────────────────┘  │
│                   │                                  │  Metadata            │
├──────────────────┴──────────────────────────────────┴──────────────────────┤
│ G  NORMAL  3/42  selected 2  copied 1     │ ⠋ Copying 42 % 12,3 MB/s  │ 644 │
├─────────────────────────────────────────────────────────────────────────────┤
│ H  (optional) Which-Key-Popover, Banner, filter row, search hits             │
└─────────────────────────────────────────────────────────────────────────────┘
```

| Region | Content | GTK component |
|---|---|---|
| A | Tabs, new tab, tab overview | `AdwTabView` + `AdwTabBar` |
| B | Breadcrumb, switchable to path input, search field | `GtkBox` + `GtkEntry`, `GtkSearchEntry` |
| C | Main menu, view, settings | `GtkMenuButton` + `GMenu` |
| D | Parent directory, current folder highlighted; a click jumps into a directory | `GtkListView` + `SingleSelection` |
| E | Current directory (cursor, selection, visual) | `GtkListView` |
| F | Preview + metadata + actions | `GtkStack`, `GtkScrolledWindow`, `GtkPicture`, `GtkSourceView` |
| G | Mode, position, selection, yank, task, permissions | `GtkBox` + `GtkLabel` + `GtkProgressBar` |
| H | Context-dependent overlays | `GtkPopover`, `AdwBanner`, `AdwToastOverlay` |

**Focus order:** D → E → F → B → A → G. `Tab`/`Shift+Tab` only switches
between panels when no sequence is active; in Yazi contexts `Tab` remains
reserved for `spot`. Panels are switched primarily with `h`/`l` and the
panel actions.

## 3. Wireframe: Main Window (wide, ≥ 1200 px)

```
┌────────────────────────────────────────────────────────────────────────────┐
│ [yazi-gtk ×] [Downloads ×] [+]                    ~/Projekte/yazi-gtk  🔍 ⋮ │
├──────────────────┬──────────────────────────────────┬──────────────────────┤
│ ~/Projekte       │ ~/Projekte/yazi-gtk              │ README.md            │
│                  │                                  │ ──────────────────── │
│  📁 Standard…    │  📁 .github/                     │ # Yazi GTK           │
│  📁 docs/        │  📁 docs/                        │                      │
│  📁 yazi-gtk   ▸ │  📁 spikes/                      │ A native GTK4-       │
│  📁 zola         │  📄 .gitignore                   │ file manager …       │
│                  │▸ 📄 Cargo.toml                   │                      │
│                  │  📄 README.md                    │ ──────────────────── │
│                  │  📄 LICENSE                      │ 4,2 KiB · 2026-11-05 │
│                  │                                  │ Text · UTF-8 · LF   │
├──────────────────┴──────────────────────────────────┴──────────────────────┤
│ NORMAL  8/42  selected 0  copied 0                       │ 644  cit users   │
└────────────────────────────────────────────────────────────────────────────┘
```

**Visual semantics**

| State | Rendering |
|---|---|
| Cursor | filled row in accent color, high-contrast text |
| Selection | additional checkbox/area + counter in the status line |
| Hover | subtle background lightening, no cursor jump |
| Focus | 2-px ring around the active panel, never color alone |
| Directory | icon + name, size as "–", counter optional |
| Symlink | name + `→ target`, broken link in red |
| Missing permissions | lock icon, actions disabled in the context menu |

**Live behavior:** Hovering over a row sets the preview candidate after a
40 ms debounce; cursor movement via the keyboard loads immediately (no
debounce). Stale results are discarded as soon as the cursor moves on.

## 4. Wireframe: Narrow Windows

**800–1199 px:** The parent panel is collapsed; a breadcrumb shows the
parent path. `H`/`L` still switches logically, the animation is omitted.

```
┌──────────────────────────────────────────────────────────────┐
│ [yazi-gtk ×] [+]                        ~/Projekte/…     🔍 ⋮ │
├──────────────────────────────┬───────────────────────────────┤
│ CURRENT                      │ PREVIEW                       │
│  📁 .github/                 │  README.md                    │
│  📁 docs/                    │  # Yazi GTK                   │
│▸ 📁 spikes/                  │  A native GTK4-…              │
│  📄 Cargo.toml               │                               │
├──────────────────────────────┴───────────────────────────────┤
│ NORMAL  3/42  selected 0                       │ 644  cit users │
└──────────────────────────────────────────────────────────────┘
```

**< 800 px:** The preview becomes an overlay (`F` or the `Tab` action
"Preview"). The overlay is closed with `Esc`, `F`, or a click outside. The
file list keeps the focus; the overlay is not modal for keyboard
navigation.

## 5. Wireframe: Which-Key

After the first key of a sequence, a card unfolds at the bottom edge of the
window (460 px wide, `GtkRevealer`, `SlideUp`, 140 ms). It sits above the
status line, blocks no input, and disappears on timeout (M1: 3 s) or `Esc`.
The same area is later used by the command palette and context actions.

```
┌──────────────────────────────────────────────────────────────┐
│                                                              │
│  File list                                                   │
│                                                              │
│              ┌────────────────────────────┐                  │
│              │ g                          │                  │
│              │ g   Go to top              │                  │
│              │ h   Go home                │                  │
│              │ c   Go to ~/.config         │                  │
│              │ d   Go to ~/Downloads      │                  │
│              │ t   Go to trash bin        │                  │
│              │ f   Follow hovered symlink │                  │
│              │ Esc to cancel              │                  │
│              └────────────────────────────┘                  │
├──────────────────────────────────────────────────────────────┤
│ NORMAL  g…                                      │ 644  cit users │
└──────────────────────────────────────────────────────────────┘
```

- Source of the entries: `Keymap::resolve()` from the keymap spike, in
  binding order (first hit wins); your own `~/.config/yazi/keymap.toml` is
  already merged in.
- Display: the next key and the description (`desc`, otherwise the action).
  Multi-key sequences are reduced to the respective next key in M1.
- With more than approx. 8 continuations, the list scrolls (max. 300 px high).
- `noop` slots do not appear; with an exact binding or a mistyped input, the
  card is hidden immediately.

## 6. Wireframe: Command Palette

Invocation: `Ctrl+K` (GTK level, free in all contexts) or the menu "Run
command". The palette searches actions, configuration entries, directories,
and tabs; it does not replace Yazi actions, but makes them discoverable.

```
┌──────────────────────────────────────────────────────────────┐
│  > _                                                         │
│  ─────────────────────────────────────────────────────────── │
│  Actions                                                     │
│  ⇥ Open new tab                                  Ctrl+T      │
│  ⇥ Change directory…                             Ctrl+L      │
│  ⇥ Toggle preview                                F            │
│  ⇥ Open task manager                             Ctrl+Shift+T │
│  Places                                                      │
│  ⇥ ~/Downloads                                               │
│  ⇥ ~/Projekte/yazi-gtk                                       │
└──────────────────────────────────────────────────────────────┘
```

- Fuzzy search over titles, aliases, and key bindings; key shortcuts are
  shown on the right.
- `Enter` runs, `Shift+Enter` runs and does not close (for repeated
  actions), `Esc` closes.
- Unavailable actions (missing permissions, no plugin, TUI-only) are shown
  grayed out with the reason in a tooltip.
- The palette also lists disabled/overridden Yazi bindings with their origin,
  so that configuration errors become visible.

## 7. Wireframe: Task Manager

Invocation: `Ctrl+Shift+T`, a click on the task display in the status line,
or the menu. Not modal for the main window; file operations continue
running.

```
┌────────────────────────────────────────────────────────────────────┐
│  Tasks                                                       [×]  │
│  ──────────────────────────────────────────────────────────────── │
│  ⠋ Copying   42 %   12,3 MB/s   0:07 remaining        [Cancel]    │
│     ~/Downloads/… → ~/Projekte/… (1.234 files)                     │
│  ⠋ Search   „foo“   3.412 hits                        [Cancel]    │
│  ✓ Extract     archive.zip → ~/tmp        2 min ago    [Details]  │
│  ✗ Delete   3 files                       Error        [Details]  │
├────────────────────────────────────────────────────────────────────┤
│  [Cancel all]                             [Clear finished]        │
└────────────────────────────────────────────────────────────────────┘
```

- Grouping: running, pending, finished, failed.
- Progress with a determinate/indeterminate `GtkProgressBar`; the text names
  source, target, and count.
- Cancel is cooperative: the running file is written to the end, then stopped
  cleanly; partial results are reported.
- Errors open a detail dialog with the path, the error code, and "Open in
  terminal"/"Retry".
- Task entries do not disappear immediately, so that errors remain readable.

## 8. Dialogs

### 8.1 Rename / Create / Search

```
┌──────────────────────────────────────────────────────┐
│  Rename                                              │
│  ──────────────────────────────────────────────────  │
│  New name:                                           │
│  ┌────────────────────────────────────────────────┐  │
│  │ README.md                                     │  │
│  └────────────────────────────────────────────────┘  │
│  ⚠ The name is already taken.                        │
│                                                      │
│                          [Cancel]     [Rename]      │
└──────────────────────────────────────────────────────┘
```

- The input field starts with the base name selected, without the extension.
- Live validation: empty, invalid characters, name conflict, name too long.
- `Enter` confirms, `Esc` aborts; errors do not move the focus.
- Bulk rename uses its own editor with preview (M2).

### 8.2 Delete / Overwrite

```
┌──────────────────────────────────────────────────────┐
│  Move 3 files to the trash?                          │
│  ──────────────────────────────────────────────────  │
│  • report.pdf                                        │
│  • bild.png                                          │
│  • and 1 more item                                   │
│                                                      │
│  ☐ Delete permanently (cannot be restored)           │
│                                                      │
│                            [Cancel]     [Delete]     │
└──────────────────────────────────────────────────────┘
```

- The default is the trash; permanent deletion requires an additional
  confirmation (checkbox + button text "Delete permanently").
- On conflicts (copy/move): "Overwrite", "Skip", "Rename", "For all",
  "Cancel". The default focus is on "Cancel".
- Dangerous actions are never the default button.

### 8.3 Password-protected Archive

- The dialog names the archive and the number of encrypted entries.
- Password field with a "Show" toggle; the password is never logged.
- Wrong password: error in the dialog, retry without losing the input.

### 8.4 Configuration Diagnostics

```
┌──────────────────────────────────────────────────────────────────┐
│  Configuration loaded – 2 warnings                          [×]  │
│  ─────────────────────────────────────────────────────────────── │
│  ⚠ keymap.toml: unknown action    „shell --blok“        [Open]   │
│  ⚠ theme.toml: color „fg.activ“ unknown                [Open]   │
│                                                                  │
│  The app continues with the remaining settings.                  │
│                                            [Copy diagnostics]    │
└──────────────────────────────────────────────────────────────────┘
```

- Warnings appear as an `AdwBanner` above the file list, not as a blocking
  dialog; details in the dialog.
- Errors during hot reload keep the old configuration active.

## 9. Context Menu

Right-click on a file:

```
┌──────────────────────────────┐
│ Open                    Enter│
│ Open with…                   │
│ ──────────────────────────── │
│ Cut                      x   │
│ Copy                     y   │
│ Paste                    p   │
│ Create symlink           -   │
│ ──────────────────────────── │
│ Rename                   r   │
│ Move to trash            d   │
│ ──────────────────────────── │
│ Copy path                c p │
│ Open in terminal         t   │
│ Properties               :   │
└──────────────────────────────┘
```

- Entries are disabled when the action is not applicable, with the reason in
  a tooltip.
- The menu shows the same key shortcuts as the keymap; changes to the keymap
  update the menu.
- Right-clicking a non-selected entry first sets the cursor and selection to
  that entry.

## 10. UX Flows

### F1 – Navigation with Live Preview

1. The user starts in `~/`; the list shows the directory, cursor on the
   first entry. The left column shows the content of the parent directory
   with `~/` highlighted.
2. `j`/`k` or the arrow keys move the cursor; the preview is updated after a
   40 ms debounce.
3. `l`/`Enter` enters a directory, `h` goes to the parent directory.
   History is kept per tab; `H`/`L` jumps in the history.
4. While loading, the preview shows a placeholder with the file name and an
   abort hint; after 150 ms a spinner appears.
5. A quick change discards old results; there is no flickering and no wrong
   file content.

**Error:** Unreadable directory → row with lock + banner "No permission";
the preview shows metadata instead of an empty area.

### F2 – Copy and Paste with Conflict

1. `Space` marks files (the selection is preserved when scrolling).
2. `y` copies, `x` cuts; the status line shows "copied 2".
3. Open the target directory, `p` pastes.
4. If the target name exists, the conflict dialog appears with "Overwrite /
   Skip / Rename / For all / Cancel".
5. The task appears in the status line; the task manager is reachable via
   `Ctrl+Shift+T`.
6. After completion: toast "3 files copied" with "Undo" (only if safe) and
   "Show in target".

**Cancellation:** `Esc` in the task manager or "Cancel" stops after the
current file; already copied files remain, the report names the boundary.

### F3 – Rename

1. `r` opens the inline editor above the row (not modal), base name
   selected.
2. `Enter` confirms, `Esc` discards, `Tab` jumps to the next file.
3. Conflict → error text below the field, focus stays in the field.
4. Success → the cursor stays on the renamed file, an undo entry for the
   session.

### F4 – Delete

1. `d` opens the delete dialog (trash).
2. `Enter` confirms; with multiple files, the dialog shows the count and the
   first names.
3. Permanent deletion only via the checkbox; the button changes text and
   color.
4. Success → toast with "Undo" (trash), error → task details.

### F5 – Search and Filtering

Three clearly separated levels:

| Level | Invocation | Behavior |
|---|---|---|
| Find in panel | `/` | marks hits in the visible directory, `n`/`N` jumps |
| Filter | `f` (Yazi) | reduces the visible list, status line shows the filter |
| Global search | `s`/`S` | starts `fd`/`rg` as a task, hits in a new tab/panel |

- The global search is streaming: first hits after < 300 ms, the rest
  incrementally; `Esc` aborts and keeps the hits so far.
- A click on a hit opens the parent folder with the cursor on the file; the
  preview shows the hit context.

### F6 – Command Palette

1. `Ctrl+K` opens the palette, focus in the search field.
2. Typing filters fuzzy; the first action is preselected.
3. `Enter` runs and closes; the status line confirms the action.
4. Unknown/unavailable actions are shown with the reason, not hidden.

### F7 – Task Lifecycle

```
queued → running → (done | failed | cancelled)
             │
             └─ cancel requested → running (current item) →      cancelled
```

- Every task has an ID, type, source, target, progress, start time, error.
- The status line shows the oldest running task; further ones as "+2".
- Errors remain visible until they are acknowledged or cleared.
- On quit with running tasks: dialog "Cancel and quit / Keep running in the
  background / Back".

### F8 – Configuration Errors

1. On start, the app loads the preset + user config; the keymap parser
   delivers diagnostics instead of aborting.
2. Warnings appear as a banner; the app runs with the valid parts.
3. "Open" jumps to the line in `keymap.toml` (GTK editor or `xdg-open`).
4. Hot reload on file change: on error, the old config stays active, the
   banner names the error.

### F9 – Open With

1. `o` opens with the default opener, `O` opens the picker.
2. The picker lists opener rules (Yazi-compatible) and `GAppInfo`
   applications, grouped by "Recommended" and "All".
3. "Always open with" writes a user rule and shows the changed `opener.toml`
   in a toast.
4. If the application is missing: clear error + "Choose another
   application".

### F10 – Drag & Drop

1. Dragging from the list starts a DnD with file URIs; targets are panels,
   tabs, bookmarks, and external apps.
2. An internal drop on a panel asks on conflicts like F2; `Shift` = Move,
   `Ctrl` = Copy, otherwise the default (config).
3. A drop on a tab switches the tab and pastes there.
4. Cancel with `Esc` or a drop outside; no half copies.

### F11 – Session and Quit

1. On quit, tabs, CWD, cursor, sorting, and selection are saved (session
   file, versioned).
2. On start, the session is restored, missing paths are skipped and
   reported.
3. Running tasks prevent a silent quit (F7).
4. Crash: On the next start, the last session is offered, not automatically
   loaded if it is marked as unclean.

## 11. Interaction Details

### Mouse

| Gesture | Effect |
|---|---|
| Single click | Set cursor, replace selection |
| `Ctrl`+click | Toggle selection |
| `Shift`+click | Select a range |
| Double click | Open (file) / Enter (directory) |
| Middle click | Open in a new tab |
| Right click | Context menu, cursor on the target |
| Drag | DnD (F10) |
| Scroll | Scroll the list, preview only when the focus is in the preview |

In the parent column, a single click jumps directly into the clicked
directory; files there are not navigation targets. The current `cwd`
remains marked in this column.

### Esc Hierarchy

1. Abort the running sequence/Which-Key,
2. Close the overlay/palette/dialog,
3. End Visual/Find/Filter,
4. Abort the running task (only in the task context),
5. Clear the selection.

The order is context-dependent and is shown in the status line as a hint
("Esc: clear filter").

### Keyboard Additions to the Yazi Keymap

Only where Yazi has no equivalent; all are overridable in `yazi-gtk.toml`
and do not collide with the Yazi defaults (`<C-f>`, `<C-b>`, `<C-u>`,
`<C-d>`, `<C-a>`, `<C-r>`, `<C-s>`, `<C-c>`, `<C-z>` are occupied):

| Key | Action |
|---|---|
| `Ctrl+K` | Command Palette |
| `Ctrl+L` | Focus the path input |
| `Ctrl+Shift+F` | Global search |
| `Ctrl+T` / `Ctrl+W` | New tab / Close tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / Previous tab |
| `Ctrl+Shift+T` | Task-Manager |
| `Ctrl+,` | Settings |
| `F1` | Help/Shortcuts |

### Transitions on Directory Change

Implemented: subtle crossfade of the middle column (140 ms). Two list areas
sit in a `GtkStack`; on a directory change, the inactive area is refilled
invisibly and then revealed via `StackTransitionType::Crossfade`. The old
content stays in place until the moment of the switch. No Finder zoom: that
would require a snapshot of the old list, a scaled texture, and its own
overlay layer, and it would collide with the incremental listing and the
keyboard focus.

- Only the column content animates, not the entire window.
- Cursor/selection remain operable during the animation; the focus moves to
  the new list area if needed.
- `GtkStack` respects `gtk-enable-animations` or `prefers-reduced-motion`
  and then disables the transition.
- The two areas can be reused later for tabs or preview transitions.

### Loading and Error States

| Situation | Rendering |
|---|---|
| Directory loading | first entries immediately, rest incrementally, no full mask |
| Preview loading | file name + type + spinner after 150 ms |
| Preview too large | "Preview disabled (limit: …)" + "Load anyway" |
| No permissions | lock + banner, actions disabled |
| Empty directory | "This folder is empty" + "Create file" |
| No hit | search term + "Clear filter" |
| Backend missing | "PDF support not available" + "Open with system program" |

## 12. Accessibility

- Every row has an accessible name from file name, type, and size; the
  preview gets a summary ("Image, 6000 × 4000").
- Focus is never marked by color alone (ring + contrast).
- All actions have key shortcuts and are reachable via the palette.
- `prefers-reduced-motion`: no panel animations, no pulse effects.
- High contrast: its own theme variant; symbol colors meet 3:1.
- Screen reader announcements for task start/end/error, not for every
  progress update (throttled to 10 s).
- Minimum hit areas 24 × 24 px; scaling up to 200 % without clipping.
- Dialogs are focused, `Esc` closes, and the focus returns to the trigger.

## 13. Open Points (User Tests in M1)

1. Double click to open vs. pure keyboard Yazi users – optionally
   switchable off?
2. Should the preview load on every cursor step or only on hover/tab
   switch? Currently: keyboard immediately, mouse with a 40 ms debounce.
3. Three panels vs. two panels as the default on 13″ displays.
4. Position of the Which-Key popover (status line vs. cursor).
5. Task manager as a dialog vs. a sidebar with many parallel tasks.
6. Handling of very long file names in the status line (ellipsize vs.
   tooltip).
