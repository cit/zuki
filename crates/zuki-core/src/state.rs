//! AppState and deterministic reducer.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::action::{Action, Effect};
use crate::archive::{ArchiveKind, default_compress_name};
use crate::entry::FileEntry;
use crate::i18n::{Value, t, t0};

/// How a navigation is attached to the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationKind {
    Push,
    Back,
    Forward,
}

/// Why a directory is loaded; determines where the cursor is set after
/// loading. Public because `TabState::pending` carries this type
/// publicly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigationReason {
    /// No special target (reload, first load, …).
    Plain,
    /// Via h (parent) or Back/Forward: the folder we come from
    /// should be marked in the new listing.
    Select(OsString),
}

/// Ongoing navigation: where does it go, how was it triggered, and
/// what should be selected afterwards? Public because `TabState.pending`
/// holds it — the UI must read the path (for generation comparison).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingNavigation {
    pub path: PathBuf,
    pub kind: NavigationKind,
    pub reason: NavigationReason,
}

/// Sort key for the directory listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortBy {
    Alphabetical,
    Extension,
    Modified,
    Size,
}

/// Direction of the sorting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

impl SortOrder {
    pub fn is_descending(self) -> bool {
        matches!(self, SortOrder::Descending)
    }
}

/// Result of a worker job.
#[derive(Clone, Debug)]
pub enum CoreEvent {
    DirectoryLoaded {
        path: PathBuf,
        entries: Vec<FileEntry>,
    },
    DirectoryFailed {
        path: PathBuf,
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Info(String),
    Error(String),
}

impl Status {
    pub fn text(&self) -> &str {
        match self {
            Status::Info(text) | Status::Error(text) => text,
        }
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Status::Error(_))
    }
}

/// Per-tab state. Everything that lives isolated per tab is here:
/// cwd, listing, cursor, selection, visual, filter, history, loading, status.
/// Global things (yank buffer, sort defaults, keymap) stay in
/// [`AppState`] above.
#[derive(Clone, Debug)]
pub struct TabState {
    pub cwd: PathBuf,
    pub entries: Vec<FileEntry>,
    pub cursor: usize,
    pub history: Vec<PathBuf>,
    pub history_pos: usize,
    pub loading: bool,
    pub status: Status,
    pub pending: Option<PendingNavigation>,
    /// Visual mode anchor (`None` = no visual mode active).
    pub visual_anchor: Option<usize>,
    /// Last find query (`/`/`?` search), used by `FindArrow` (n/N).
    pub find_last: Option<(String, bool)>,
    /// Active filter (`f`).
    pub filter_query: Option<String>,
    /// Indices into `entries` that are visible. Always sorted ascending.
    pub visible_indices: Vec<usize>,
    /// Persistently selected `entries` indices.
    pub selected: std::collections::BTreeSet<usize>,
    /// Optional custom tab name (yazi `t r` / `tab_rename`).
    /// `None` means: the title is derived automatically from `cwd`.
    pub name: Option<String>,
    /// `true` while this tab shows the trash bin (its `files`
    /// directory). The UI maintains it on directory load; the tab
    /// title then shows the trash label instead of the basename.
    pub trash: bool,
}

impl TabState {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            history: vec![cwd.clone()],
            cwd,
            entries: Vec::new(),
            cursor: 0,
            history_pos: 0,
            loading: false,
            status: Status::Info(t0("y-ready")),
            pending: None,
            visual_anchor: None,
            find_last: None,
            filter_query: None,
            visible_indices: Vec::new(),
            selected: std::collections::BTreeSet::new(),
            name: None,
            trash: false,
        }
    }

    /// Display title: custom name, then the trash label, otherwise
    /// cwd base name (fallback `/`). No markup escaping — that is
    /// the UI's job.
    pub fn title(&self) -> String {
        if let Some(name) = &self.name
            && !name.is_empty()
        {
            return name.clone();
        }
        if self.trash {
            return t0("y-tab-trash");
        }
        self.cwd
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("/")
            .to_string()
    }
}

/// Global app state: a list of tabs plus active index. All per-tab
/// fields live in [`TabState`]; global fields are directly here.
///
/// For backward compatibility with the old single-tab code,
/// `AppState` implements `Deref`/`DerefMut` to the active tab. Existing code
/// (`state.entries`, `state.cursor`) works unchanged.
#[derive(Clone, Debug)]
pub struct AppState {
    /// All tabs. Invariant: never empty (`len() >= 1`).
    pub tabs: Vec<TabState>,
    /// Index of the active tab in `tabs`. Invariant: `< tabs.len()`.
    pub active_tab: usize,
    /// Yank buffer: paths + cut flag. Global because copy between tabs is
    /// conceivable (yazi parity).
    pub yank: Vec<PathBuf>,
    pub yank_cut: bool,
    /// Global UI defaults (sorting, hidden flag etc.). Inherited to
    /// the new tab on `TabNew`, thereafter changeable per tab.
    pub show_hidden: bool,
    pub sort_by: SortBy,
    pub sort_order: SortOrder,
}

impl std::ops::Deref for AppState {
    type Target = TabState;
    fn deref(&self) -> &TabState {
        // Invariant: active_tab < tabs.len() — panic-free.
        &self.tabs[self.active_tab]
    }
}

impl std::ops::DerefMut for AppState {
    fn deref_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active_tab]
    }
}

impl AppState {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            tabs: vec![TabState::new(cwd)],
            active_tab: 0,
            yank: Vec::new(),
            yank_cut: false,
            show_hidden: false,
            sort_by: SortBy::Alphabetical,
            sort_order: SortOrder::Ascending,
        }
    }

    /// Returns the currently active tab (read).
    pub fn active(&self) -> &TabState {
        &self.tabs[self.active_tab]
    }

    /// Returns the currently active tab (write).
    pub fn active_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active_tab]
    }

    /// Append a new tab at the end. Starts with the cwd of the argument —
    /// usually the cwd of the previous active tab (yazi behavior).
    /// Returns the new tab index.
    pub fn tab_new(&mut self, cwd: PathBuf) -> usize {
        self.tabs.push(TabState::new(cwd));
        self.tabs.len() - 1
    }

    /// Closes the tab at index `idx`. If that was the active tab,
    /// the neighbor becomes active. The last tab (list would become empty) is
    /// not closable — false.
    pub fn tab_close(&mut self, idx: usize) -> bool {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return false;
        }
        self.tabs.remove(idx);
        if self.active_tab > idx {
            self.active_tab -= 1;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        true
    }

    /// Switches to the tab with index `idx`. Invalid indices are
    /// clamped instead of panicking (UI robustness).
    pub fn tab_switch(&mut self, idx: usize) -> usize {
        self.active_tab = idx.min(self.tabs.len().saturating_sub(1));
        self.active_tab
    }

    /// Activate the next tab (wrap-around).
    pub fn tab_next(&mut self) -> usize {
        self.active_tab = (self.active_tab + 1) % self.tabs.len().max(1);
        self.active_tab
    }

    /// Activate the previous tab (wrap-around).
    pub fn tab_prev(&mut self) -> usize {
        let n = self.tabs.len();
        if n == 0 {
            self.active_tab = 0;
        } else {
            self.active_tab = (self.active_tab + n - 1) % n;
        }
        self.active_tab
    }

    /// Expose — public API. Number of visible entries.
    pub fn visible_len(&self) -> usize {
        self.visible_indices.len()
    }

    /// True if nothing is visible (whether the directory is empty or the filter
    /// throws out all entries).
    pub fn visible_is_empty(&self) -> bool {
        self.visible_indices.is_empty()
    }

    /// Translates a visible position (`cursor` space) to the `entries` index.
    pub fn entry_index(&self, view_index: usize) -> Option<usize> {
        self.visible_indices.get(view_index).copied()
    }

    /// Translation of visible position → file entry (like `entries[i]`).
    pub fn visible_entry(&self, view_index: usize) -> Option<&FileEntry> {
        self.entry_index(view_index).map(|i| &self.entries[i])
    }

    pub fn current(&self) -> Option<&FileEntry> {
        self.visible_entry(self.cursor)
    }

    /// Visual mode active?
    pub fn visual_active(&self) -> bool {
        self.visual_anchor.is_some()
    }

    /// Marked visible positions for the UI: either the visual range
    /// (anchor..cursor) or just the cursor. The UI uses this for the marking
    /// in the list.
    pub fn selection(&self) -> std::ops::RangeInclusive<usize> {
        match self.visual_anchor {
            Some(anchor) => {
                let (lo, hi) = if anchor <= self.cursor {
                    (anchor, self.cursor)
                } else {
                    (self.cursor, anchor)
                };
                lo..=hi
            }
            None => {
                let idx = if self.visible_is_empty() {
                    0
                } else {
                    self.cursor
                };
                idx..=idx
            }
        }
    }

    /// Sets the filter and recomputes `visible_indices`. The cursor is
    /// — if possible — kept on the formerly marked entry, otherwise
    /// clamped to the same visible position (yazi behavior while typing).
    pub fn set_filter(&mut self, query: Option<String>) {
        // Next selection candidate: what is currently under the cursor.
        let current_path = self.current().map(|entry| entry.path.clone());
        let current_entry_index = self.entry_index(self.cursor);
        // The visual anchor is a visible POSITION: follow its entry, or
        // leave visual mode if that entry is filtered out (a clamped
        // position would silently cover other files).
        let anchor_path = self
            .visual_anchor
            .and_then(|anchor| self.visible_entry(anchor))
            .map(|entry| entry.path.clone());
        self.filter_query = match query {
            Some(q) if q.is_empty() => None,
            other => other,
        };
        self.recompute_visible();
        if self.visual_anchor.is_some() {
            self.visual_anchor = anchor_path.and_then(|path| {
                self.visible_indices
                    .iter()
                    .position(|&i| self.entries[i].path == path)
            });
        }
        if let Some(path) = current_path {
            // Reset the cursor to the same entry, if visible.
            if let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str().map(str::to_string))
                && let Some(view_pos) = self
                    .visible_indices
                    .iter()
                    .position(|&i| self.entries[i].name == name)
            {
                self.cursor = view_pos;
                return;
            }
        }
        // The cursor entry is filtered out: stay where it was in the
        // list — the nearest visible entry BEFORE it (else the first).
        // A plain clamp of the position landed on an unrelated file.
        self.cursor = current_entry_index
            .and_then(|old| self.visible_indices.iter().rposition(|&i| i < old))
            .unwrap_or(0)
            .min(self.visible_len().saturating_sub(1));
    }

    /// Rebuilds `visible_indices` from `entries` + `filter_query`.
    fn recompute_visible(&mut self) {
        match &self.filter_query {
            None => {
                self.visible_indices = (0..self.entries.len()).collect();
            }
            Some(query) => {
                self.visible_indices = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, entry)| {
                        if matches(&entry.name, query) {
                            Some(i)
                        } else {
                            None
                        }
                    })
                    .collect();
            }
        }
        // A shrinking visible list (reload, filter change) can leave the
        // visual anchor beyond the last visible row: clamp it to the same
        // invariant the cursor has (every caller clamps the cursor).
        let max_visible = self.visible_len().saturating_sub(1);
        if let Some(anchor) = &mut self.visual_anchor {
            *anchor = (*anchor).min(max_visible);
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.history_pos > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_pos + 1 < self.history.len()
    }

    /// The directory a reload must load: the pending navigation target
    /// if one is in flight, else the cwd. Reloading the cwd while a
    /// navigation is pending would be dropped as stale by
    /// `apply_event` and leave the tab stuck in "Loading…".
    pub fn reload_target(&self) -> PathBuf {
        self.pending
            .as_ref()
            .map(|pending| pending.path.clone())
            .unwrap_or_else(|| self.cwd.clone())
    }

    /// Effect to (re)load the current directory (see `reload_target`).
    pub fn reload_effect(&self) -> Effect {
        Effect::LoadDirectory {
            path: self.reload_target(),
        }
    }

    /// Selects the visible entry at `index`, clamped to the valid
    /// range (visible length, not `entries.len()`).
    pub fn select(&mut self, index: usize) -> bool {
        let next = index.min(self.visible_len().saturating_sub(1));
        let changed = next != self.cursor;
        self.cursor = next;
        changed
    }

    fn navigate(&mut self, path: PathBuf, kind: NavigationKind) -> Vec<Effect> {
        self.navigate_with_reason(path, kind, NavigationReason::Plain)
    }

    fn navigate_with_reason(
        &mut self,
        path: PathBuf,
        kind: NavigationKind,
        reason: NavigationReason,
    ) -> Vec<Effect> {
        self.loading = true;
        self.status = Status::Info(t(
            "y-loading",
            &[("path", Value::str(path.display().to_string()))],
        ));
        self.pending = Some(PendingNavigation {
            path: path.clone(),
            kind,
            reason,
        });
        vec![Effect::LoadDirectory { path }]
    }

    /// Collects the paths pending for an operation (for `y`, `d`,
    /// `D`, `r` etc.). Priority (yazi parity):
    ///
    /// 1. **Persistent selection** (`selected`): contains `entries` indices;
    ///    we only return entries that still exist.
    /// 2. **Visual range**: active anchor+cursor (visible positions).
    /// 3. **Cursor entry** as fallback.
    ///
    /// Empty list if nothing is visible. The view acts as a filter:
    /// an invisible but persistent hit remains affected.
    pub fn focused_paths(&self) -> Vec<PathBuf> {
        if !self.selected.is_empty() {
            return self
                .selected
                .iter()
                .filter_map(|&i| self.entries.get(i).map(|e| e.path.clone()))
                .collect();
        }
        if self.visible_is_empty() {
            return Vec::new();
        }
        let range = self.selection();
        let last = (*range.end()).min(self.visible_len().saturating_sub(1));
        let first = (*range.start()).min(last);
        (first..=last)
            .filter_map(|view_idx| self.visible_entry(view_idx).map(|e| e.path.clone()))
            .collect()
    }

    fn parent(&self) -> Option<PathBuf> {
        self.cwd.parent().map(Path::to_path_buf)
    }

    fn commit_history(&mut self, path: &Path, kind: NavigationKind) {
        match kind {
            NavigationKind::Push => {
                let next_pos = self.history_pos + 1;
                self.history.truncate(next_pos);
                if self.history.last().map(PathBuf::as_path) != Some(path) {
                    self.history.push(path.to_path_buf());
                }
                self.history_pos = self.history.len() - 1;
            }
            NavigationKind::Back => {
                self.history_pos = self.history_pos.saturating_sub(1);
            }
            NavigationKind::Forward => {
                if self.history_pos + 1 < self.history.len() {
                    self.history_pos += 1;
                }
            }
        }
    }
}

/// Paste focus (`since feat/paste-focus`): given the fresh listing
/// (entry space), the visible indices and the ACTUAL target paths of a
/// finished paste, map them onto the selection: every pasted entry is
/// marked (`selected`, entry space) and the cursor lands on the first
/// pasted entry in visible order (visible space). Nautilus/Explorer
/// semantics — after a paste the pasted items ARE the selection.
///
/// Returns `None` when no target is present in the listing (the paste
/// failed entirely, or the entries were removed before the reload
/// landed). Targets are the real destination paths (collision suffixes
/// and force-overwrites included), so matching is exact.
pub fn paste_focus(
    entries: &[FileEntry],
    visible: &[usize],
    targets: &[PathBuf],
) -> Option<(std::collections::BTreeSet<usize>, usize)> {
    if targets.is_empty() {
        return None;
    }
    let target_set: std::collections::HashSet<&PathBuf> = targets.iter().collect();
    let mut selected = std::collections::BTreeSet::new();
    let mut cursor: Option<usize> = None;
    for (view_idx, &entry_idx) in visible.iter().enumerate() {
        let Some(entry) = entries.get(entry_idx) else {
            continue;
        };
        if target_set.contains(&entry.path) {
            if cursor.is_none() {
                cursor = Some(view_idx);
            }
            selected.insert(entry_idx);
        }
    }
    cursor.map(|cursor| (selected, cursor))
}

/// Executes an action and returns the necessary effects.
pub fn reduce(state: &mut AppState, action: Action) -> Vec<Effect> {
    match action {
        Action::MovePrev => {
            state.select(state.cursor.saturating_sub(1));
            Vec::new()
        }
        Action::MoveNext => {
            if state.cursor + 1 < state.visible_len() {
                state.select(state.cursor + 1);
            }
            Vec::new()
        }
        Action::MoveTop => {
            state.select(0);
            Vec::new()
        }
        Action::MoveBottom => {
            state.select(state.visible_len().saturating_sub(1));
            Vec::new()
        }
        Action::JumpNewest => {
            // Newest visible entry by mtime. The current sort order is
            // deliberately ignored; ties keep the first entry in list
            // order (strict `>`). Entries without an mtime are skipped.
            let mut best: Option<(usize, SystemTime)> = None;
            for (view_idx, &entries_idx) in state.visible_indices.iter().enumerate() {
                let Some(mtime) = state.entries[entries_idx].modified else {
                    continue;
                };
                let newer = best.as_ref().is_none_or(|(_, latest)| mtime > *latest);
                if newer {
                    best = Some((view_idx, mtime));
                }
            }
            match best {
                Some((view_idx, _)) => {
                    state.select(view_idx);
                }
                None if !state.visible_indices.is_empty() => {
                    state.status = Status::Info(t0("y-jump-newest-none"));
                }
                None => {
                    // Empty listing: no-op like `g g`.
                }
            }
            Vec::new()
        }
        Action::PageUp => {
            state.select(state.cursor.saturating_sub(10));
            Vec::new()
        }
        Action::PageDown => {
            state.select(state.cursor.saturating_add(10));
            Vec::new()
        }
        Action::Enter | Action::Open => {
            let Some(entry) = state.current() else {
                return Vec::new();
            };
            let name = entry.name.clone();
            let path = entry.path.clone();
            if entry.is_dir() {
                state.navigate(path, NavigationKind::Push)
            } else if ArchiveKind::detect(&name).is_extractable() {
                // Yazi parity: the open table turns "Enter on
                // archive" into an Extract (extract → parent directory).
                // `cx` triggers the same action explicitly.
                let cwd = state.cwd.clone();
                state.status = Status::Info(t("y-extracting", &[("name", Value::str(name))]));
                vec![Effect::Extract {
                    src: path,
                    dst: cwd,
                }]
            } else {
                state.status = Status::Info(t("y-opening", &[("name", Value::str(name))]));
                vec![Effect::Open { path }]
            }
        }
        Action::OpenInteractive => {
            // We only switch to "UI please take over" — the
            // listing of registered apps lies with GTK (GIO).
            // The reducer only validates that we have a file under the
            // cursor (no folder, no empty list).
            let Some(entry) = state.current() else {
                state.status = Status::Info(t0("y-nothing-to-open"));
                return Vec::new();
            };
            if entry.is_dir() {
                state.status = Status::Info(t0("y-use-enter-folders"));
                return Vec::new();
            }
            let name = entry.name.clone();
            let path = entry.path.clone();
            state.status = Status::Info(t("y-open-with", &[("name", Value::str(name))]));
            vec![Effect::OpenInteractive { path }]
        }
        Action::Shell { command } => {
            // Yazi `spawn` semantics: placeholders (PWD, SELECTED, CURRENT)
            // are resolved here, the actual execution (sh -c,
            // detached) is a UI effect — zuki-core stays pure.
            // SELECTED: marked paths (marks/visual/cursor — focused_paths).
            // CURRENT: cursor file, if the cursor is on a file
            // (yazi: `$CURRENT` is empty for a directory cursor).
            let cwd = state.cwd.clone();
            let selected = state.focused_paths();
            let current = state
                .current()
                .filter(|e| !e.is_dir())
                .map(|e| e.path.clone());
            state.status = Status::Info(t(
                "y-shell-prompt",
                &[("command", Value::str(command.to_string()))],
            ));
            vec![Effect::Shell {
                command,
                cwd,
                selected,
                current,
            }]
        }
        Action::ShellPrompt => {
            // Yazi `;`/`shell --interactive`: the UI opens the
            // `>` inline prompt; Enter commits the entered text
            // as `Action::Shell` (see UI effect).
            state.status = Status::Info(t0("y-shell"));
            vec![Effect::ShellPrompt]
        }
        Action::About => {
            // F1 / header menu: the UI presents the about dialog.
            // Pure presentation, no state change.
            vec![Effect::About]
        }
        Action::Help => {
            // `~` / all keymap contexts: the UI presents the help
            // screen (keybinding overview of the loaded keymap). Pure
            // presentation, no state change.
            vec![Effect::Help]
        }
        Action::Seek { amount } => {
            // Yazi `seek` (J/K): scroll the preview pane. The preview
            // widget is UI-owned, so this is a pure signal — no core
            // state change.
            vec![Effect::Seek { amount }]
        }
        Action::CompressPrompt => {
            // `ca`: archive name prompt. Default = cursor file name
            // without extension (`a.txt` → `a`; the UI appends `.zip`
            // without an extension). No cursor file → empty.
            let default_name = state
                .current()
                .filter(|e| !e.is_dir())
                .map(|e| default_compress_name(&e.name))
                .unwrap_or_default();
            state.status = Status::Info(t0("y-compress"));
            vec![Effect::CompressPrompt { default_name }]
        }
        Action::Compress { archive } => {
            // Selection → ONE archive in the cwd. sources = focused_paths
            // (Marks > Visual > Cursor). `archive` relative → absolute
            // against cwd; the format comes from the extension (UI).
            let sources = state.focused_paths();
            if sources.is_empty() {
                return Vec::new();
            }
            let dst = state.cwd.clone();
            let archive_path = if archive.is_absolute() {
                archive.clone()
            } else {
                dst.join(&archive)
            };
            state.status = Status::Info(t(
                "y-compressing",
                &[
                    ("n", Value::num(sources.len() as i64)),
                    ("target", Value::str(archive_path.display().to_string())),
                ],
            ));
            vec![Effect::Compress {
                sources,
                dst,
                archive: archive_path,
            }]
        }
        Action::Extract => {
            // `cx` or Enter on archive: extract the cursor entry into its
            // parent directory (== cwd). Like the Enter arm —
            // here without "Open" alternatives.
            let Some(entry) = state.current() else {
                return Vec::new();
            };
            if entry.is_dir() || !ArchiveKind::detect(&entry.name).is_extractable() {
                state.status = Status::Info(t0("y-nothing-to-extract"));
                return Vec::new();
            }
            let src = entry.path.clone();
            let dst = state.cwd.clone();
            state.status = Status::Info(t(
                "y-extracting",
                &[("name", Value::str(entry.name.clone()))],
            ));
            vec![Effect::Extract { src, dst }]
        }
        Action::FileInfo => {
            // `i`: file info for `focused_paths` — the same
            // Marks > Visual > Cursor semantics as Compress/Remove.
            // Single entry → details, multiple → combined info
            // (count + total size, yazi parity).
            let paths = state.focused_paths();
            if paths.is_empty() {
                return Vec::new();
            }
            let status = match paths.len() {
                1 => {
                    let name = paths[0]
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| paths[0].display().to_string());
                    t("y-info-one", &[("name", Value::str(name))])
                }
                n => t("y-info-many", &[("n", Value::num(n as i64))]),
            };
            state.status = Status::Info(status);
            vec![Effect::FileInfo { paths }]
        }
        Action::Copy { ty } => {
            // `c …`: copy the focused entries (Marks > Visual >
            // Cursor, `focused_paths`) to the system clipboard as
            // text — one line per entry (yazi `copy <type>` parity).
            // The text is built here (pure, `crate::clip`); the UI
            // performs the clipboard write.
            let paths = state.focused_paths();
            let text = crate::clip::clip_text(ty, &paths, &state.cwd);
            if text.is_empty() {
                state.status = Status::Info(t0("y-nothing-to-copy"));
                return Vec::new();
            }
            let n = text.lines().count();
            state.status = Status::Info(t("y-copied", &[("n", Value::num(n as i64))]));
            vec![Effect::CopyText { text }]
        }
        Action::Quit => vec![Effect::Quit],
        Action::Leave => match state.parent() {
            // On leaving (h), exactly the folder we come from should be
            // marked in the parent directory (yazi behavior).
            Some(parent) => match state.cwd.file_name() {
                Some(name) => state.navigate_with_reason(
                    parent,
                    NavigationKind::Push,
                    NavigationReason::Select(name.to_os_string()),
                ),
                None => state.navigate(parent, NavigationKind::Push),
            },
            None => Vec::new(),
        },
        Action::Back => {
            if state.can_go_back() {
                let target = state.history[state.history_pos - 1].clone();
                // In the target, mark the directory we go back from.
                let reason = state
                    .cwd
                    .file_name()
                    .map(|name| NavigationReason::Select(name.to_os_string()))
                    .unwrap_or(NavigationReason::Plain);
                state.navigate_with_reason(target, NavigationKind::Back, reason)
            } else {
                Vec::new()
            }
        }
        Action::Forward => {
            if state.can_go_forward() {
                let target = state.history[state.history_pos + 1].clone();
                let reason = state
                    .cwd
                    .file_name()
                    .map(|name| NavigationReason::Select(name.to_os_string()))
                    .unwrap_or(NavigationReason::Plain);
                state.navigate_with_reason(target, NavigationKind::Forward, reason)
            } else {
                Vec::new()
            }
        }
        Action::ToggleHidden => {
            state.show_hidden = !state.show_hidden;
            state.status = Status::Info(if state.show_hidden {
                t0("y-hidden-shown")
            } else {
                t0("y-hidden-hidden")
            });
            vec![state.reload_effect()]
        }
        Action::Reload => vec![state.reload_effect()],
        Action::Jump(path) => state.navigate(path, NavigationKind::Push),
        // `cd --interactive` (`g <Space>`): pure UI action — the
        // location bar is focused by the window, nothing changes here.
        Action::CwdPrompt => Vec::new(),
        Action::SetSort(by, order) => {
            state.sort_by = by;
            state.sort_order = order;
            // The select tags are locale-independent: the catalog maps
            // `name`/`extension`/... to the localized wording.
            state.status = Status::Info(t(
                "y-sorted",
                &[
                    (
                        "by",
                        Value::str(match by {
                            SortBy::Alphabetical => "name",
                            SortBy::Extension => "extension",
                            SortBy::Modified => "modified",
                            SortBy::Size => "size",
                        }),
                    ),
                    (
                        "order",
                        Value::str(if order.is_descending() { "desc" } else { "asc" }),
                    ),
                ],
            ));
            vec![state.reload_effect()]
        }
        Action::Yank => {
            let paths = state.focused_paths();
            if paths.is_empty() {
                return Vec::new();
            }
            state.yank = paths.clone();
            state.yank_cut = false;
            state.visual_anchor = None;
            let count = paths.len();
            state.status = Status::Info(t("y-yanked", &[("n", Value::num(count as i64))]));
            vec![Effect::Yank { paths }]
        }
        Action::Cut => {
            let paths = state.focused_paths();
            if paths.is_empty() {
                return Vec::new();
            }
            state.yank = paths.clone();
            state.yank_cut = true;
            state.visual_anchor = None;
            let count = paths.len();
            state.status = Status::Info(t("y-cut", &[("n", Value::num(count as i64))]));
            Vec::new()
        }
        Action::Paste { force } => {
            if state.yank.is_empty() {
                state.status = Status::Info(t0("y-nothing-to-paste"));
                return Vec::new();
            }
            let sources = state.yank.clone();
            let cut = state.yank_cut;
            let dst = state.cwd.clone();
            let count = sources.len();
            state.status = Status::Info(t(
                "y-pasting",
                &[
                    ("verb", Value::str(if cut { "move" } else { "copy" })),
                    ("n", Value::num(count as i64)),
                    ("dst", Value::str(dst.display().to_string())),
                ],
            ));
            vec![Effect::Paste {
                sources,
                dst,
                cut,
                force,
            }]
        }
        Action::Rename(name) => {
            let Some(entry) = state.current() else {
                return Vec::new();
            };
            let Some(parent) = entry.path.parent() else {
                state.status = Status::Error(t0("y-no-parent"));
                return Vec::new();
            };
            let trimmed = name.trim();
            // `.`/`..` resolve OUTSIDE the entry's parent directory
            // (parent.join("..") is the grandparent): with a force
            // overwrite the rename would delete that directory before
            // replacing it. Legitimate names never are a dot.
            if trimmed.is_empty()
                || trimmed == "."
                || trimmed == ".."
                || trimmed.contains(std::path::MAIN_SEPARATOR)
            {
                state.status = Status::Error(t0("y-invalid-name"));
                return Vec::new();
            }
            let from = entry.path.clone();
            let to = parent.join(trimmed);
            state.status = Status::Info(t(
                "y-renaming",
                &[("name", Value::str(trimmed.to_string()))],
            ));
            vec![Effect::Rename { from, to }]
        }
        Action::Create { path, is_dir } => vec![Effect::Create { path, is_dir }],
        Action::RemoveRequest { .. } => {
            // Intercepted on the UI side (confirmation dialog), there
            // `Action::Remove` is delivered afterwards.
            state.status = Status::Info(t0("y-remove-needs-confirm"));
            Vec::new()
        }
        Action::Remove { paths, permanently } => {
            if paths.is_empty() {
                return Vec::new();
            }
            state.visual_anchor = None;
            let count = paths.len();
            state.status = Status::Info(t(
                "y-removing",
                &[
                    (
                        "verb",
                        Value::str(if permanently { "delete" } else { "trash" }),
                    ),
                    ("n", Value::num(count as i64)),
                ],
            ));
            vec![Effect::Remove { paths, permanently }]
        }
        Action::TrashBin => {
            // The UI resolves the trash path (the core is
            // filesystem-independent) and loads the `files` directory
            // like any other directory.
            vec![Effect::TrashBin]
        }
        Action::Restore { paths } => {
            if paths.is_empty() {
                return Vec::new();
            }
            state.visual_anchor = None;
            let count = paths.len();
            state.status = Status::Info(t("y-restoring", &[("n", Value::num(count as i64))]));
            vec![Effect::Restore { paths }]
        }
        Action::EmptyTrashRequest => {
            // Intercepted on the UI side (confirmation dialog), there
            // `Action::EmptyTrash` is delivered afterwards.
            state.status = Status::Info(t0("y-empty-trash-needs-confirm"));
            Vec::new()
        }
        Action::EmptyTrash => {
            state.status = Status::Info(t0("y-emptying-trash"));
            vec![Effect::EmptyTrash]
        }
        Action::VisualToggle => {
            if state.visual_active() {
                state.visual_anchor = None;
                state.status = Status::Info(t0("y-normal-mode"));
            } else {
                if state.visible_is_empty() {
                    state.status = Status::Info(t0("y-empty-directory"));
                    return Vec::new();
                }
                state.visual_anchor = Some(state.cursor);
                state.status = Status::Info(t0("y-visual-mode"));
            }
            Vec::new()
        }
        Action::ExitVisual => {
            // Yazi parity: `Esc` in normal mode walks the cascade:
            // 1. end visual mode, 2. clear the persistent selection,
            // 3. clear the active filter. Each step prevents the
            // next — the user clears piece by piece.
            if state.visual_active() {
                state.visual_anchor = None;
                state.status = Status::Info(t0("y-normal-mode"));
                return Vec::new();
            }
            if !state.selected.is_empty() {
                state.selected.clear();
                state.status = Status::Info(t0("y-selection-cleared"));
                return vec![Effect::RefreshList];
            }
            if state.filter_query.is_some() {
                // `set_filter` keeps the cursor on the same ENTRY (by
                // name). Only clamping the position moved it onto
                // another file: filtered position 0 = "banana", unfiltered
                // position 0 = "apple" — the next action hit the wrong one.
                state.set_filter(None);
                state.status = Status::Info(t(
                    "y-entries",
                    &[("n", Value::num(state.entries.len() as i64))],
                ));
                return vec![Effect::RefreshList];
            }
            Vec::new()
        }
        Action::Find { query, previous } => {
            if query.is_empty() || state.visible_is_empty() {
                // Empty query: do nothing — `find_last` stays in place,
                // so that accidentally opening + closing the prompt
                // does not break the previous search. It is cleared
                // explicitly on Esc (see UI).
                return Vec::new();
            }
            // Find works in the *visible* range: active filters narrow
            // the jump space.
            let target = find_match(state, &query, state.cursor, previous);
            if let Some(view_index) = target {
                state.cursor = view_index;
                state.find_last = Some((query.clone(), previous));
                let name = &state.visible_entry(view_index).expect("in-bounds").name;
                state.status = Status::Info(t("y-found", &[("name", Value::str(name.clone()))]));
            } else {
                state.status = Status::Error(t("y-not-found", &[("query", Value::str(query))]));
            }
            Vec::new()
        }
        Action::FindArrow { previous } => {
            let Some((last_query, _)) = state.find_last.clone() else {
                state.status = Status::Info(t0("y-no-active-find"));
                return Vec::new();
            };
            let target = find_match(state, &last_query, state.cursor, previous);
            if let Some(view_index) = target {
                state.cursor = view_index;
                let name = &state.visible_entry(view_index).expect("in-bounds").name;
                state.status = Status::Info(t("y-found", &[("name", Value::str(name.clone()))]));
            } else {
                state.status =
                    Status::Info(t("y-no-more-matches", &[("query", Value::str(last_query))]));
            }
            Vec::new()
        }
        Action::FilterRequest => {
            // The UI catches this and opens the prompt; the reducer only
            // reports back that the UI is responsible.
            Vec::new()
        }
        Action::Filter { query } => {
            state.set_filter(query);
            let visible = state.visible_len();
            let total = state.entries.len();
            state.status = if state.filter_query.is_some() {
                Status::Info(t(
                    "y-filtered",
                    &[
                        ("visible", Value::num(visible as i64)),
                        ("total", Value::num(total as i64)),
                    ],
                ))
            } else {
                Status::Info(t("y-entries", &[("n", Value::num(total as i64))]))
            };
            Vec::new()
        }
        Action::ToggleSelection => {
            // Space: toggle the cursor entry. The cursor is a visible position,
            // `selected` stores `entries` indices — translate first.
            let Some(&entries_idx) = state.visible_indices.get(state.cursor) else {
                return Vec::new();
            };
            if state.selected.contains(&entries_idx) {
                state.selected.remove(&entries_idx);
            } else {
                state.selected.insert(entries_idx);
            }
            state.status = status_selected(state);
            Vec::new()
        }
        Action::SelectAll => {
            // C-a: select all *visible* entries (with an active
            // filter only the filtered hits, not the full set).
            let indices: Vec<usize> = state.visible_indices.clone();
            for idx in indices {
                state.selected.insert(idx);
            }
            state.status = status_selected(state);
            Vec::new()
        }
        Action::InvertSelection => {
            let indices: Vec<usize> = state.visible_indices.clone();
            for idx in indices {
                if !state.selected.remove(&idx) {
                    state.selected.insert(idx);
                }
            }
            state.status = status_selected(state);
            Vec::new()
        }
        Action::CommitVisual => {
            // End visual mode and save the range as a persistent selection
            // (yazi's `V` or Enter in visual mode).
            let Some(anchor) = state.visual_anchor.take() else {
                return Vec::new();
            };
            let lo = anchor.min(state.cursor);
            let hi = anchor
                .max(state.cursor)
                .min(state.visible_len().saturating_sub(1));
            for view_idx in lo..=hi {
                if let Some(&entries_idx) = state.visible_indices.get(view_idx) {
                    state.selected.insert(entries_idx);
                }
            }
            state.status = status_selected(state);
            Vec::new()
        }
        Action::ClearSelection => {
            if state.selected.is_empty() {
                return Vec::new();
            }
            state.selected.clear();
            state.status = status_selected(state);
            Vec::new()
        }
        Action::JumpQuery => {
            // The UI opens the fzf-like jump dialog. Walk in the background
            // via zuki_jump::JumpWalker; filtering client-side.
            vec![Effect::JumpPrompt]
        }
        Action::ZoxideQuery => {
            // UI case: opens the zoxide prompt. The reducer emits the
            // trigger effect — the dialog lives in the UI, the query goes
            // via subprocess.
            vec![Effect::ZoxidePrompt]
        }
        Action::TabNew => {
            // Create a new tab with the cwd of the previous active one and
            // activate it immediately (yazi behavior).
            let cwd = state.cwd.clone();
            let idx = state.tab_new(cwd);
            state.tab_switch(idx);
            // The new tab has no listing yet — request a load effect.
            vec![
                Effect::RefreshList,
                Effect::LoadDirectory {
                    path: state.cwd.clone(),
                },
            ]
        }
        Action::TabOpen(path) => {
            let idx = state.tab_new(path.clone());
            state.tab_switch(idx);
            vec![Effect::RefreshList, Effect::LoadDirectory { path }]
        }
        Action::TabClose => {
            // If only one tab is left: quit. Otherwise: remove.
            if state.tabs.len() <= 1 {
                vec![Effect::Quit]
            } else {
                state.tab_close(state.active_tab);
                // The active tab now has possibly a different cwd/cursor —
                // the UI must rebuild list + preview.
                vec![
                    Effect::RefreshList,
                    Effect::LoadDirectory {
                        path: state.cwd.clone(),
                    },
                ]
            }
        }
        Action::TabSwitch(idx) => {
            let new = state.tab_switch(idx);
            state.status = Status::Info(t("y-tab", &[("n", Value::num(new as i64 + 1))]));
            // The switched-to tab may show a stale listing (external
            // changes while it was in the background), and the FS
            // monitor still watches the old tab's directory — the
            // in-place reload fixes both.
            vec![Effect::RefreshList, Effect::RefreshActiveTab]
        }
        Action::TabSwitchRelative(delta) => {
            let new = if delta >= 0 {
                state.tab_next()
            } else {
                state.tab_prev()
            };
            state.status = Status::Info(t("y-tab", &[("n", Value::num(new as i64 + 1))]));
            vec![Effect::RefreshList, Effect::RefreshActiveTab]
        }
        Action::TabSwap(delta) => {
            let n = state.tabs.len();
            if n < 2 {
                return Vec::new();
            }
            let active = state.active_tab as i32;
            let wrapped = (active + delta).rem_euclid(n as i32) as usize;
            state.tabs.swap(active as usize, wrapped);
            state.active_tab = wrapped;
            vec![Effect::RefreshList, Effect::RefreshActiveTab]
        }
        Action::TabRenamePrompt => {
            // The UI opens an inline prompt, prefilled with the current title.
            vec![Effect::TabRenamePrompt]
        }
        Action::TasksShow => vec![Effect::TasksOverlay],
        Action::SearchPrompt { by_content } => {
            vec![Effect::SearchOverlay { by_content }]
        }
        Action::SearchSelect { path, is_dir } => {
            // Same semantics as JumpTo: dir → cd; file → parent-cd +
            // selection after the load. We delegate.
            reduce(state, Action::JumpTo { path, is_dir })
        }
        Action::TaskCancel(_) => {
            // Cancellation itself is a UI matter (JobHandle lives there); the
            // reducer marks nothing in the state. Completely transparent.
            Vec::new()
        }
        Action::TabRenameCommit(name) => {
            let trimmed = name.trim();
            // Empty = clear the custom name → automatic cwd title
            // (yazi behavior on empty input in the rename dialog).
            state.active_mut().name = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
            // The tab bar needs a refresh — RefreshList suffices, because
            // sync_ui rebuilds the tabs anyway.
            vec![Effect::RefreshList]
        }
        Action::ZoxideJump(path) => {
            // cd to a zoxide hit. If the path no longer
            // exists, the reload returns a clean error — we have to check
            // nothing here.
            state.navigate(path, NavigationKind::Push)
        }
        Action::JumpTo { path, is_dir } => {
            if is_dir {
                state.navigate(path, NavigationKind::Push)
            } else {
                // Open the file + load the parent directory
                // in its folder and select the file. That is the yazi
                // behavior for fzf hits.
                let parent = path
                    .parent()
                    .map(std::path::Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("/"));
                let name = path.file_name().map(std::ffi::OsStr::to_os_string);
                match name {
                    Some(name) => state.navigate_with_reason(
                        parent,
                        NavigationKind::Push,
                        NavigationReason::Select(name),
                    ),
                    None => state.navigate(parent, NavigationKind::Push),
                }
            }
        }
    }
}

/// Status line after a selection change: count plus context.
pub(crate) fn status_selected(state: &AppState) -> Status {
    let n = state.selected.len();
    match n {
        0 => Status::Info(t0("y-selection-cleared")),
        1 => Status::Info(t0("y-selected-one")),
        _ => Status::Info(t("y-selected", &[("n", Value::num(n as i64))])),
    }
}

/// Smart case matching like yazi: as long as the query only contains
/// lowercase letters, the search is case-insensitive; otherwise case-sensitive.
fn matches(haystack: &str, needle: &str) -> bool {
    if needle.chars().all(|c| !c.is_uppercase()) {
        contains_ignore_case(haystack, needle)
    } else {
        haystack.contains(needle)
    }
}

/// Case-insensitive substring test without materializing a lowercased
/// copy of `haystack` (the filter re-runs this for every entry on
/// every keystroke). `char::to_lowercase` is allocation-free per
/// char; only the (short) needle is lowercased, into a small window.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    let needle_chars: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_chars.is_empty() {
        return true;
    }
    let mut window: std::collections::VecDeque<char> =
        std::collections::VecDeque::with_capacity(needle_chars.len());
    for c in haystack.chars().flat_map(char::to_lowercase) {
        window.push_back(c);
        if window.len() > needle_chars.len() {
            window.pop_front();
        }
        if window.len() == needle_chars.len() && window == needle_chars {
            return true;
        }
    }
    false
}

/// Searches from visible position `from_index` for the next visible hit for
/// `query`. With an active filter, Find only jumps within the visible
/// (yazi parity). Circular: goes once through all visible entries.
/// Return value is a visible position, not an `entries` index.
fn find_match(state: &AppState, query: &str, from: usize, previous: bool) -> Option<usize> {
    let total = state.visible_len();
    if total == 0 {
        return None;
    }
    // Start one position next to the cursor (otherwise "n" would stay on the same one).
    for step in 1..=total {
        let view_idx = if previous {
            (from + total - step) % total
        } else {
            (from + step) % total
        };
        let Some(entry) = state.visible_entry(view_idx) else {
            continue;
        };
        if matches(&entry.name, query) {
            return Some(view_idx);
        }
    }
    None
}

/// Processes a worker result. Returns follow-up effects if any.
pub fn apply_event(state: &mut AppState, event: CoreEvent) -> Vec<Effect> {
    match event {
        CoreEvent::DirectoryLoaded { path, entries } => {
            // Stale loads must not touch state at all: a load for a
            // directory that is no longer the active navigation (tab
            // switch, faster re-navigation, reload of a directory the
            // user already left) would replace cwd/entries and eat the
            // pending navigation. The UI drops stale runs via its
            // listing generation; this guard covers direct callers.
            // Active = the pending navigation targets `path`, or (no
            // pending) `path` is the current cwd (a reload).
            let active = state
                .pending
                .as_ref()
                .map(|pending| pending.path == path)
                .unwrap_or_else(|| path == state.cwd);
            if !active {
                return Vec::new();
            }
            let previous = state.current().map(|entry| entry.name.clone());
            let pending = state.pending.take();
            let matched = pending.as_ref().is_some_and(|pending| pending.path == path);
            // An explicit cursor target (e.g. the entered folder for Back/Leave)
            // takes precedence over the last entry name.
            let wanted = pending.as_ref().and_then(|pending| match &pending.reason {
                NavigationReason::Select(name) if pending.path == path => Some(name.clone()),
                _ => None,
            });

            let old_cursor = state.cursor;
            // A reload (FS watch, tab switch, toggles) keeps what the user
            // built: the filter, the marks and the visual range — remapped
            // by path onto the new listing (yazi keys its selection by URL
            // too). Before, every reload wiped them: a download landing in
            // the folder silently turned "trash these 20 marked files"
            // into "trash the cursor file". A navigation starts clean
            // (and leaves visual mode instead of carrying an anchor into
            // another directory).
            let reload = !matched;
            let marked: std::collections::HashSet<PathBuf> = state
                .selected
                .iter()
                .filter_map(|&i| state.entries.get(i).map(|e| e.path.clone()))
                .collect();
            let old_anchor = state.visual_anchor;
            let anchor_path = old_anchor
                .and_then(|anchor| state.visible_entry(anchor))
                .map(|entry| entry.path.clone());
            state.cwd = path;
            state.entries = entries;
            if !reload {
                state.filter_query = None;
            }
            state.recompute_visible();
            state.selected = if reload {
                state
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| marked.contains(&e.path))
                    .map(|(i, _)| i)
                    .collect()
            } else {
                Default::default()
            };
            state.visual_anchor = if reload {
                // Follow the anchor entry; if it is gone (deleted), keep
                // the old position clamped to the new list.
                anchor_path
                    .and_then(|path| {
                        state
                            .visible_indices
                            .iter()
                            .position(|&i| state.entries[i].path == path)
                    })
                    .or_else(|| {
                        old_anchor
                            .filter(|_| state.visible_len() > 0)
                            .map(|anchor| anchor.min(state.visible_len() - 1))
                    })
            } else {
                None
            };
            state.cursor = wanted
                .as_ref()
                .and_then(|name| {
                    // Assignment in the visible space: position in
                    // `visible_indices`, not in `entries`.
                    state.visible_indices.iter().position(|&i| {
                        std::ffi::OsStr::new(&state.entries[i].name) == name.as_os_str()
                    })
                })
                .or_else(|| {
                    previous.and_then(|name| {
                        state
                            .visible_indices
                            .iter()
                            .position(|&i| state.entries[i].name == name)
                    })
                })
                // Name gone (deleted/renamed): keep the old position instead
                // of jumping forward; the clamp happens below.
                .unwrap_or(old_cursor);
            state.cursor = state.cursor.min(state.visible_len().saturating_sub(1));
            state.loading = false;
            // A reload must not wipe an error the user has not seen yet
            // (e.g. "cannot move to trash" — the failing task reloads the
            // folder right after its toast). A navigation replaces it.
            if !(reload && state.status.is_error()) {
                state.status = Status::Info(t(
                    "y-entries",
                    &[("n", Value::num(state.entries.len() as i64))],
                ));
            }
            // zoxide learns the active directory. The caller (UI) feeds
            // `ZoxideTrack` into a background task — non-blocking.
            let track_effect = Effect::ZoxideTrack {
                path: state.cwd.clone(),
            };

            if matched && let Some(pending) = pending {
                state.commit_history(&state.cwd.clone(), pending.kind);
            }
            // Successful directory load: register the directory in zoxide.
            // The UI catches `ZoxideTrack` and starts the add request on
            // a background lane. On errors (zoxide not in $PATH etc.)
            // this stays unnoticed for the flow.
            vec![track_effect]
        }
        CoreEvent::DirectoryFailed { path, message } => {
            // Same staleness rule as DirectoryLoaded: a failure for a
            // directory that is no longer active must not clear the
            // active navigation's pending/loading state or flash an
            // error for a directory the user is no longer looking at.
            let active = state
                .pending
                .as_ref()
                .map(|pending| pending.path == path)
                .unwrap_or_else(|| path == state.cwd);
            if !active {
                return Vec::new();
            }
            state.loading = false;
            state.pending = None;
            state.status = Status::Error(t(
                "y-load-error",
                &[
                    ("path", Value::str(path.display().to_string())),
                    ("message", Value::str(message)),
                ],
            ));
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::CopyType;
    use crate::entry::EntryKind;
    use std::time::{Duration, UNIX_EPOCH};

    fn entry(name: &str, dir: bool) -> FileEntry {
        FileEntry {
            name: name.into(),
            path: PathBuf::from("/work").join(name),
            kind: if dir {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            size: 0,
            modified: None,
            selected: false,
            symlink_target: None,
        }
    }

    /// Entry with a fixed mtime `secs` after the epoch.
    fn entry_mtime(name: &str, secs: u64) -> FileEntry {
        FileEntry {
            modified: Some(UNIX_EPOCH + Duration::from_secs(secs)),
            ..entry(name, false)
        }
    }

    fn loaded(state: &mut AppState, path: &str, entries: Vec<FileEntry>) {
        apply_event(
            state,
            CoreEvent::DirectoryLoaded {
                path: PathBuf::from(path),
                entries,
            },
        );
    }

    #[test]
    fn rename_rejects_dot_names() {
        // `.`/`..` resolve outside the entry's parent directory
        // (parent.join("..") is the grandparent) — the rename target
        // could then be an existing directory that a force overwrite
        // would delete. The reducer must refuse them up front.
        for bad in [".", "..", " . ", " .. "] {
            let mut state = AppState::new(PathBuf::from("/work"));
            loaded(&mut state, "/work", vec![entry("a.txt", false)]);
            let effects = reduce(&mut state, Action::Rename(bad.into()));
            assert!(
                effects.is_empty(),
                "name {bad:?} must not produce an effect"
            );
            assert_eq!(state.status.text(), t0("y-invalid-name"));
        }
    }

    #[test]
    fn rename_produces_retarget_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        let effects = reduce(&mut state, Action::Rename("b.txt".into()));
        assert_eq!(
            effects,
            vec![Effect::Rename {
                from: PathBuf::from("/work/a.txt"),
                to: PathBuf::from("/work/b.txt"),
            }]
        );
    }

    #[test]
    fn rename_rejects_separators_and_empty() {
        for bad in ["", "a/b"] {
            let mut state = AppState::new(PathBuf::from("/work"));
            loaded(&mut state, "/work", vec![entry("a.txt", false)]);
            let effects = reduce(&mut state, Action::Rename(bad.into()));
            assert!(
                effects.is_empty(),
                "name {bad:?} must not produce an effect"
            );
            assert_eq!(state.status.text(), t0("y-invalid-name"));
        }
    }

    #[test]
    fn tab_rename_sets_custom_title() {
        let mut state = AppState::new(PathBuf::from("/work"));
        // Automatic title from cwd.
        assert_eq!(state.tabs[0].title(), "work");
        let effects = reduce(&mut state, Action::TabRenameCommit("  build  ".into()));
        assert_eq!(state.tabs[0].name.as_deref(), Some("build"));
        assert_eq!(state.tabs[0].title(), "build");
        assert_eq!(effects, vec![Effect::RefreshList]);
    }

    #[test]
    fn tab_switch_requests_fresh_listing() {
        // A switched-to tab must re-read its directory in place:
        // external changes while it was in the background never reach
        // the FS monitor (inotify is not retroactive), and the monitor
        // itself is only reinstalled by the load. TabNew/TabClose already
        // emit LoadDirectory; the plain switches must not forget it.
        let mut state = AppState::new(PathBuf::from("/a"));
        reduce(&mut state, Action::TabNew); // two tabs, active = 1
        let expected = vec![Effect::RefreshList, Effect::RefreshActiveTab];

        let effects = reduce(&mut state, Action::TabSwitch(0));
        assert_eq!(effects, expected);

        let effects = reduce(&mut state, Action::TabSwitchRelative(1));
        assert_eq!(effects, expected);

        let effects = reduce(&mut state, Action::TabSwap(1));
        assert_eq!(effects, expected);
    }

    #[test]
    fn paste_focus_marks_targets_and_moves_cursor() {
        // Entry space: a.txt, x.txt, z.txt — all visible.
        let entries = vec![
            entry("a.txt", false),
            entry("x.txt", false),
            entry("z.txt", false),
        ];
        let visible = vec![0, 1, 2];
        let targets = vec![PathBuf::from("/work/x.txt"), PathBuf::from("/work/z.txt")];

        let (selected, cursor) =
            paste_focus(&entries, &visible, &targets).expect("targets present");
        // Both pasted entries marked (entry space), cursor on the FIRST
        // pasted entry in visible order (visible space).
        assert_eq!(selected, std::collections::BTreeSet::from([1usize, 2usize]));
        assert_eq!(cursor, 1);
    }

    #[test]
    fn paste_focus_respects_visible_order_under_filter() {
        // Entries a, b, c; the filter hides b → visible = [0, 2] (a, c).
        // The pasted c sits at entry index 2 but visible index 1.
        let entries = vec![
            entry("a.txt", false),
            entry("b.txt", false),
            entry("c.txt", false),
        ];
        let visible = vec![0, 2];
        let targets = vec![PathBuf::from("/work/c.txt")];

        let (selected, cursor) = paste_focus(&entries, &visible, &targets).expect("target present");
        assert_eq!(selected, std::collections::BTreeSet::from([2usize]));
        assert_eq!(cursor, 1);
    }

    #[test]
    fn paste_focus_absent_targets_is_none() {
        let entries = vec![entry("a.txt", false)];
        // Nothing pasted (all sources failed) or the entry vanished
        // before the reload landed: no focus change.
        assert!(paste_focus(&entries, &[0], &[]).is_none());
        assert!(paste_focus(&entries, &[0], &[PathBuf::from("/work/gone.txt")]).is_none());
    }

    #[test]
    fn tab_rename_empty_resets_to_cwd_title() {
        let mut state = AppState::new(PathBuf::from("/work"));
        reduce(&mut state, Action::TabRenameCommit("build".into()));
        assert_eq!(state.tabs[0].title(), "build");
        // Empty/whitespace input = clear the custom name.
        reduce(&mut state, Action::TabRenameCommit("   ".into()));
        assert_eq!(state.tabs[0].name, None);
        assert_eq!(state.tabs[0].title(), "work");
    }

    #[test]
    fn tab_rename_is_per_tab_not_global() {
        let mut state = AppState::new(PathBuf::from("/a"));
        reduce(&mut state, Action::TabNew); // now 2 tabs, active = 1
        reduce(&mut state, Action::TabRenameCommit("zweiter".into()));
        assert_eq!(state.tabs[1].title(), "zweiter");
        assert_eq!(state.tabs[0].name, None);
        assert_eq!(state.tabs[0].title(), "a");
    }

    #[test]
    fn tab_rename_survives_tab_switch() {
        let mut state = AppState::new(PathBuf::from("/a"));
        reduce(&mut state, Action::TabRenameCommit("keep".into()));
        reduce(&mut state, Action::TabNew);
        reduce(&mut state, Action::TabSwitch(0));
        assert_eq!(state.active().title(), "keep");
    }

    #[test]
    fn tab_rename_prompt_effect() {
        let mut state = AppState::new(PathBuf::from("/a"));
        let effects = reduce(&mut state, Action::TabRenamePrompt);
        assert_eq!(effects, vec![Effect::TabRenamePrompt]);
    }

    #[test]
    fn map_action_tab_rename_interactive_and_direct() {
        use crate::action::{Action as A, map_action};
        let cwd = Path::new("/x");
        let arg = |s: &str| vec![s.to_string()];
        // --interactive opens the prompt.
        assert_eq!(
            map_action("tab_rename", &arg("--interactive"), cwd, None),
            Some(A::TabRenamePrompt)
        );
        // Direct set without --interactive.
        assert_eq!(
            map_action("tab_rename", &arg("work"), cwd, None),
            Some(A::TabRenameCommit("work".into()))
        );
    }

    #[test]
    fn actions_from_binding_w_key_end_to_end() {
        // End-to-end: binding like in data/keymap-default.toml for `w`.
        // If that yields [] here, `actions_from_binding` is broken.
        let binding = zuki_config::Binding {
            chord: vec![],
            actions: vec![zuki_config::Action {
                name: "tasks:show".to_string(),
                args: vec![],
                raw: "tasks:show".to_string(),
            }],
            desc: None,
            source: zuki_config::BindingSource::Preset,
        };
        let cwd = Path::new("/x");
        let actions = crate::action::actions_from_binding(&binding, cwd, None);
        assert_eq!(actions, vec![Action::TasksShow]);
    }

    #[test]
    fn map_action_search_fd_and_rg() {
        use crate::action::map_action;
        let cwd = Path::new("/x");
        let arg = |s: &str| vec![s.to_string()];
        assert_eq!(
            map_action("search", &arg("--via=fd"), cwd, None),
            Some(Action::SearchPrompt { by_content: false })
        );
        assert_eq!(
            map_action("search", &arg("--via=rg"), cwd, None),
            Some(Action::SearchPrompt { by_content: true })
        );
        // Default without --via is fd (yazi behavior).
        assert_eq!(
            map_action("search", &[], cwd, None),
            Some(Action::SearchPrompt { by_content: false })
        );
        // Unknown engine → None (no panic).
        assert_eq!(map_action("search", &arg("--via=locate"), cwd, None), None);
    }

    #[test]
    fn map_action_tasks_show_variants() {
        use crate::action::map_action;
        let cwd = Path::new("/x");
        // Current yazi syntax.
        assert_eq!(
            map_action("tasks:show", &[], cwd, None),
            Some(Action::TasksShow)
        );
        // Older syntax with show --tasks.
        let arg = |s: &str| vec![s.to_string()];
        assert_eq!(
            map_action("show", &arg("--tasks"), cwd, None),
            Some(Action::TasksShow)
        );
        // Preset alternatives.
        assert_eq!(
            map_action("tab_tasks", &[], cwd, None),
            Some(Action::TasksShow)
        );
    }

    #[test]
    fn cursor_is_clamped() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false)],
        );
        assert_eq!(state.cursor, 0);
        reduce(&mut state, Action::MovePrev);
        assert_eq!(state.cursor, 0);
        reduce(&mut state, Action::MoveBottom);
        assert_eq!(state.cursor, 1);
        reduce(&mut state, Action::MoveNext);
        assert_eq!(state.cursor, 1);
        state.select(99);
        assert_eq!(state.cursor, 1);
    }

    #[test]
    fn jump_newest_selects_entry_with_newest_mtime() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry_mtime("new", 300),
                entry_mtime("mid", 200),
                entry_mtime("old", 100),
            ],
        );
        reduce(&mut state, Action::MoveBottom);
        assert_eq!(state.cursor, 2);
        reduce(&mut state, Action::JumpNewest);
        assert_eq!(state.cursor, 0);
        assert_eq!(
            state.visible_entry(state.cursor).expect("in-bounds").name,
            "new"
        );
    }

    #[test]
    fn jump_newest_respects_active_filter() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry_mtime("a.txt", 100),
                entry_mtime("b.md", 900),
                entry_mtime("c.txt", 500),
            ],
        );
        reduce(
            &mut state,
            Action::Filter {
                query: Some("txt".into()),
            },
        );
        assert_eq!(state.visible_len(), 2);
        reduce(&mut state, Action::JumpNewest);
        assert_eq!(
            state.visible_entry(state.cursor).expect("in-bounds").name,
            "c.txt",
            "the newer .md is hidden by the filter and must not win"
        );
    }

    #[test]
    fn jump_newest_skips_entries_without_mtime() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("no-time", false), entry_mtime("timed", 100)],
        );
        reduce(&mut state, Action::JumpNewest);
        assert_eq!(
            state.visible_entry(state.cursor).expect("in-bounds").name,
            "timed"
        );
    }

    #[test]
    fn jump_newest_without_any_mtime_sets_status() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false)],
        );
        reduce(&mut state, Action::JumpNewest);
        assert_eq!(state.cursor, 0, "cursor stays put");
        assert_eq!(
            state.status.text(),
            t0("y-jump-newest-none"),
            "… and the status explains why"
        );
    }

    #[test]
    fn jump_newest_tie_keeps_first_in_list_order() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry_mtime("first", 100), entry_mtime("second", 100)],
        );
        reduce(&mut state, Action::JumpNewest);
        assert_eq!(
            state.visible_entry(state.cursor).expect("in-bounds").name,
            "first"
        );
    }

    #[test]
    fn jump_newest_is_noop_on_empty_listing() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", Vec::new());
        let status_before = state.status.clone();
        reduce(&mut state, Action::JumpNewest);
        assert_eq!(state.cursor, 0);
        assert_eq!(state.status, status_before, "no status, no effect");
    }

    #[test]
    fn cwd_prompt_is_a_ui_only_noop() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a", false)]);
        let status_before = state.status.clone();
        let effects = reduce(&mut state, Action::CwdPrompt);
        assert!(effects.is_empty(), "the UI focuses the location bar");
        assert_eq!(state.cwd, PathBuf::from("/work"));
        assert_eq!(state.status, status_before);
    }

    #[test]
    fn enter_loads_directory_and_records_history() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("sub", true)]);
        let effects = reduce(&mut state, Action::Enter);
        assert_eq!(
            effects,
            [Effect::LoadDirectory {
                path: PathBuf::from("/work/sub")
            }]
        );
        assert!(state.loading);
        assert_eq!(
            state.cwd,
            PathBuf::from("/work"),
            "cwd changes on load only"
        );

        loaded(&mut state, "/work/sub", vec![]);
        assert_eq!(state.cwd, PathBuf::from("/work/sub"));
        assert_eq!(
            state.history,
            [PathBuf::from("/work"), PathBuf::from("/work/sub")]
        );
        assert!(state.can_go_back());
        assert!(!state.can_go_forward());
    }

    #[test]
    fn back_and_forward_walk_history() {
        let mut state = AppState::new(PathBuf::from("/work"));
        reduce(&mut state, Action::Jump(PathBuf::from("/work/a")));
        loaded(&mut state, "/work/a", vec![]);
        reduce(&mut state, Action::Jump(PathBuf::from("/work/b")));
        loaded(&mut state, "/work/b", vec![]);
        assert_eq!(state.history_pos, 2);

        let effects = reduce(&mut state, Action::Back);
        assert_eq!(
            effects,
            [Effect::LoadDirectory {
                path: PathBuf::from("/work/a")
            }]
        );
        // Before the load, the position stays unchanged.
        assert_eq!(state.history_pos, 2);
        loaded(&mut state, "/work/a", vec![]);
        assert_eq!(state.history_pos, 1);
        assert!(state.can_go_forward());

        reduce(&mut state, Action::Forward);
        loaded(&mut state, "/work/b", vec![]);
        assert_eq!(state.history_pos, 2);
    }

    #[test]
    fn new_navigation_truncates_forward_history() {
        let mut state = AppState::new(PathBuf::from("/work"));
        reduce(&mut state, Action::Jump(PathBuf::from("/work/a")));
        loaded(&mut state, "/work/a", vec![]);
        reduce(&mut state, Action::Jump(PathBuf::from("/work/b")));
        loaded(&mut state, "/work/b", vec![]);
        reduce(&mut state, Action::Back);
        loaded(&mut state, "/work/a", vec![]);
        assert_eq!(state.history_pos, 1);

        reduce(&mut state, Action::Jump(PathBuf::from("/work/c")));
        loaded(&mut state, "/work/c", vec![]);
        assert_eq!(
            state.history,
            [
                PathBuf::from("/work"),
                PathBuf::from("/work/a"),
                PathBuf::from("/work/c")
            ]
        );
        assert!(!state.can_go_forward());
    }

    #[test]
    fn hidden_toggle_reloads_current_directory() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a", false)]);
        assert!(!state.show_hidden);
        let effects = reduce(&mut state, Action::ToggleHidden);
        assert!(state.show_hidden);
        assert_eq!(
            effects,
            [Effect::LoadDirectory {
                path: PathBuf::from("/work")
            }]
        );
    }

    #[test]
    fn leave_selects_folder_we_came_from() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("aaa", true), entry("sub", true), entry("zzz", true)],
        );

        // l: switch into "sub" (cursor was on "aaa" before — irrelevant).
        state.select(1);
        reduce(&mut state, Action::Enter);
        loaded(&mut state, "/work/sub", vec![entry("inner", false)]);
        // Move the cursor inside sub, to make sure that when going back
        // this name ("inner") is not searched for.
        state.select(0);

        // h: back to /work → "sub" must be marked, not "aaa"/"inner".
        reduce(&mut state, Action::Leave);
        loaded(
            &mut state,
            "/work",
            vec![entry("aaa", true), entry("sub", true), entry("zzz", true)],
        );
        assert_eq!(state.cursor, 1);
        assert_eq!(state.current().unwrap().name, "sub");
    }

    #[test]
    fn back_selects_folder_we_came_from() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("other", true), entry("sub", true), entry("zzz", true)],
        );

        // Navigate into sub via Jump (instead of Enter) — the cursor in /work
        // was NOT on "sub" there.
        reduce(&mut state, Action::Jump(PathBuf::from("/work/sub")));
        loaded(&mut state, "/work/sub", vec![entry("inner", false)]);
        state.select(0);

        // H (Back) → /work: "sub" should be selected, not the last
        // cursor entry "inner" (does not exist here anyway) or 0.
        reduce(&mut state, Action::Back);
        loaded(
            &mut state,
            "/work",
            vec![entry("other", true), entry("sub", true), entry("zzz", true)],
        );
        assert_eq!(state.cursor, 1);
        assert_eq!(state.current().unwrap().name, "sub");
    }

    #[test]
    fn failed_load_keeps_old_directory_and_reports_error() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a", false)]);
        reduce(&mut state, Action::Leave);
        apply_event(
            &mut state,
            CoreEvent::DirectoryFailed {
                path: PathBuf::from("/"),
                message: "denied".into(),
            },
        );
        assert_eq!(state.cwd, PathBuf::from("/work"));
        assert!(!state.loading);
        assert!(state.status.is_error());
        assert_eq!(state.status.text(), "/: denied");
    }

    #[test]
    fn cursor_is_preserved_by_name_on_reload() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false), entry("c", false)],
        );
        state.select(1);
        loaded(
            &mut state,
            "/work",
            vec![entry("c", false), entry("b", false)],
        );
        assert_eq!(state.cursor, 1);
        assert_eq!(state.current().unwrap().name, "b");
    }

    // --- Find/FindArrow tests ------------------------------------------------

    #[test]
    fn find_moves_cursor_to_next_match_case_insensitive() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a.txt", false),
                entry("b.txt", false),
                entry("Cargo.lock", false),
                entry("docs", true),
            ],
        );
        state.select(0);
        reduce(
            &mut state,
            Action::Find {
                query: "cargo".into(),
                previous: false,
            },
        );
        assert_eq!(state.cursor, 2);
        assert_eq!(state.current().unwrap().name, "Cargo.lock");
        // The find state is stored.
        assert_eq!(state.find_last, Some(("cargo".into(), false)));
    }

    #[test]
    fn find_wraps_around() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.txt", false), entry("b.txt", false)],
        );
        state.select(1);
        // "a" lies before the cursor; without wrap there would be no hit.
        reduce(
            &mut state,
            Action::Find {
                query: "a".into(),
                previous: false,
            },
        );
        assert_eq!(state.cursor, 0);
        assert_eq!(state.current().unwrap().name, "a.txt");
    }

    #[test]
    fn find_previous_goes_backwards() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("alpha.log", false),
                entry("beta.log", false),
                entry("gamma.log", false),
            ],
        );
        state.select(2);
        reduce(
            &mut state,
            Action::Find {
                query: "log".into(),
                previous: true,
            },
        );
        assert_eq!(state.cursor, 1);
        assert_eq!(state.current().unwrap().name, "beta.log");
    }

    #[test]
    fn find_smart_case_respects_capital_letters() {
        // Only lowercase = insensitive: "cargo" matches "Cargo.lock".
        // With uppercase sensitive: "Cargo" does not match "cargo.lock".
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("README.txt", false),
                entry("cargo.lock", false),
                entry("Cargo.toml", false),
            ],
        );
        state.select(0);
        reduce(
            &mut state,
            Action::Find {
                query: "cargo".into(),
                previous: false,
            },
        );
        // Smart case off (no uppercase) → insensitive → first match.
        assert_eq!(state.current().unwrap().name, "cargo.lock");
    }

    #[test]
    fn find_arrow_uses_last_query_and_advances() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("aa.txt", false),
                entry("ab.txt", false),
                entry("ac.txt", false),
                entry("xy.txt", false),
            ],
        );
        state.select(0);
        reduce(
            &mut state,
            Action::Find {
                query: "a".into(),
                previous: false,
            },
        );
        assert_eq!(state.cursor, 1); // ab.txt
        reduce(&mut state, Action::FindArrow { previous: false });
        assert_eq!(state.cursor, 2); // ac.txt
        reduce(&mut state, Action::FindArrow { previous: false });
        // Wraps back to aa.txt.
        assert_eq!(state.cursor, 0);
    }

    #[test]
    fn find_without_match_reports_error() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("foo.txt", false)]);
        state.select(0);
        reduce(
            &mut state,
            Action::Find {
                query: "nope".into(),
                previous: false,
            },
        );
        assert_eq!(state.cursor, 0); // unchanged
        assert!(state.status.text().starts_with("Not found"));
        assert!(state.find_last.is_none());
    }

    #[test]
    fn find_arrow_without_prior_find_is_noop() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("foo.txt", false)]);
        state.select(0);
        reduce(&mut state, Action::FindArrow { previous: false });
        assert_eq!(state.cursor, 0);
        assert!(state.status.text().contains("No active find"));
    }

    // --- Filter tests --------------------------------------------------------

    #[test]
    fn filter_narrows_visible_list() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple.txt", false),
                entry("banana.txt", false),
                entry("cherry.txt", false),
                entry("avocado.txt", false),
            ],
        );
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        assert_eq!(state.current().unwrap().name, "banana.txt");
        assert_eq!(state.cursor, 0);
        // The total count stays in `entries`.
        assert_eq!(state.entries.len(), 4);
    }

    #[test]
    fn filter_preserves_cursor_position_when_current_still_visible() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple.txt", false),
                entry("banana.txt", false),
                entry("cherry.txt", false),
                entry("avocado.txt", false),
            ],
        );
        state.select(2); // cherry.txt
        reduce(
            &mut state,
            Action::Filter {
                query: Some("e".into()),
            },
        );
        // Visible: apple, cherry. Cherry is index 1 in the visible.
        assert_eq!(state.visible_len(), 2);
        assert_eq!(state.current().unwrap().name, "cherry.txt");
        assert_eq!(state.cursor, 1);
    }

    #[test]
    fn filter_clamps_cursor_when_current_filtered_out() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple.txt", false),
                entry("banana.txt", false),
                entry("cherry.txt", false),
                entry("avocado.txt", false),
            ],
        );
        state.select(3); // avocado.txt — is filtered out.
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        assert_eq!(state.cursor, 0);
        assert_eq!(state.current().unwrap().name, "banana.txt");
    }

    #[test]
    fn filter_clearing_restores_full_list_and_cursor() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple.txt", false),
                entry("banana.txt", false),
                entry("cherry.txt", false),
                entry("avocado.txt", false),
            ],
        );
        state.select(1);
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        // Clear the filter → full list, the cursor is still on banana.txt
        // (which now stands at index 1 in the visible view).
        reduce(&mut state, Action::Filter { query: None });
        assert_eq!(state.visible_len(), 4);
        assert_eq!(state.current().unwrap().name, "banana.txt");
        assert_eq!(state.cursor, 1);
        assert!(state.filter_query.is_none());
    }

    #[test]
    fn filter_no_match_yields_empty() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("apple.txt", false), entry("banana.txt", false)],
        );
        state.select(1);
        reduce(
            &mut state,
            Action::Filter {
                query: Some("xyz".into()),
            },
        );
        assert_eq!(state.visible_len(), 0);
        assert!(state.visible_is_empty());
        assert!(state.current().is_none());
    }

    #[test]
    fn filter_smart_case_respects_upper() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("README.md", false),
                entry("readme.txt", false),
                entry("Readme.rst", false),
            ],
        );
        // Lowercase query = case-insensitive.
        reduce(
            &mut state,
            Action::Filter {
                query: Some("readme".into()),
            },
        );
        assert_eq!(state.visible_len(), 3);
        // With uppercase = case-sensitive.
        reduce(
            &mut state,
            Action::Filter {
                query: Some("README".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        assert_eq!(state.current().unwrap().name, "README.md");
    }

    #[test]
    fn filter_match_keeps_to_lowercase_semantics() {
        // The allocation-free search must keep the exact semantics of
        // the old `haystack.to_lowercase().contains(...)` check.
        assert!(matches("Hello World", "world"));
        assert!(matches("Hello World", "llo w"));
        assert!(!matches("Hello World", "xyz"));
        // Multi-char lowercase expansion ('İ' → i + combining dot).
        assert!(matches("İstanbul", "i̇s"));
        assert!(matches("Äpfel", "äpf"));
        // Empty needle matches everything (like `contains("")`).
        assert!(matches("anything", ""));
        assert!(matches("", ""));
        assert!(!matches("", "a"));
        // An uppercase needle stays case-sensitive.
        assert!(!matches("Hello World", "WORLD"));
        assert!(matches("Hello World", "World"));
    }

    #[test]
    fn filter_does_not_break_visual_selection() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("aa.txt", false),
                entry("ab.txt", false),
                entry("ac.txt", false),
                entry("xy.txt", false),
            ],
        );
        // Cursor on index 0, v + jj → visual 0..2 (aa, ab, ac).
        state.select(0);
        reduce(&mut state, Action::VisualToggle);
        state.select(2);
        // Filter out everything except the three a-files.
        reduce(
            &mut state,
            Action::Filter {
                query: Some("a".into()),
            },
        );
        assert_eq!(state.visible_len(), 3);
        assert!(state.visual_active());
        // Selection 0..=2 in the visible.
        let paths = state.focused_paths();
        assert_eq!(paths.len(), 3);
        assert!(paths.iter().all(|p| p.to_string_lossy().contains("/a")));
    }

    #[test]
    fn visual_anchor_clamped_when_reload_shrinks_the_list() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("aa", false),
                entry("ab", false),
                entry("ac", false),
                entry("ad", false),
                entry("ae", false),
            ],
        );
        // Visual range 2..=4 (anchor 2, cursor 4).
        state.select(2);
        reduce(&mut state, Action::VisualToggle);
        state.select(4);
        assert_eq!(state.selection(), 2..=4);
        // Reload with a shorter list (e.g. a bulk delete): the anchor must
        // be clamped, never pointing beyond the visible end.
        loaded(
            &mut state,
            "/work",
            vec![entry("aa", false), entry("ab", false)],
        );
        assert!(state.visual_active());
        assert_eq!(state.visible_len(), 2);
        assert_eq!(state.selection(), 1..=1);
        // Committing stays in range: only entry 1 gets marked.
        reduce(&mut state, Action::CommitVisual);
        assert!(!state.visual_active());
        assert_eq!(state.selected.len(), 1);
        assert!(state.selected.contains(&1));
    }

    #[test]
    fn reload_keeps_marks_and_filter_by_path() {
        // A download landing in the folder used to wipe the marks
        // (and the filter): "trash 2 marked files" became "trash the
        // cursor file".
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a.txt", false),
                entry("b.txt", false),
                entry("c.log", false),
            ],
        );
        state.selected.extend([0, 2]); // a.txt, c.log
        loaded(
            &mut state,
            "/work",
            vec![
                entry("0-download.txt", false),
                entry("a.txt", false),
                entry("b.txt", false),
                entry("c.log", false),
            ],
        );
        let marked: Vec<_> = state
            .focused_paths()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(marked, ["a.txt", "c.log"]);
        // Filter survives a reload too.
        reduce(
            &mut state,
            Action::Filter {
                query: Some("txt".into()),
            },
        );
        assert_eq!(state.visible_len(), 3);
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a.txt", false),
                entry("b.txt", false),
                entry("c.log", false),
            ],
        );
        assert_eq!(state.filter_query.as_deref(), Some("txt"));
        assert_eq!(state.visible_len(), 2);
    }

    #[test]
    fn reload_drops_marks_of_deleted_entries() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false), entry("c", false)],
        );
        state.selected.extend([0, 1]);
        loaded(
            &mut state,
            "/work",
            vec![entry("b", false), entry("c", false)],
        );
        assert_eq!(state.selected.iter().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(state.entries[0].name, "b");
    }

    #[test]
    fn navigation_leaves_visual_mode_and_drops_marks() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", true), entry("b", false)],
        );
        state.selected.insert(1);
        reduce(&mut state, Action::VisualToggle);
        assert!(state.visual_active());
        reduce(&mut state, Action::Jump(PathBuf::from("/other")));
        loaded(
            &mut state,
            "/other",
            vec![entry("x", false), entry("y", false)],
        );
        assert!(!state.visual_active(), "visual mode carried into /other");
        assert!(state.selected.is_empty());
    }

    #[test]
    fn reload_during_a_pending_navigation_targets_it() {
        // Tab stuck in "Loading…": the reload of the OLD cwd was dropped
        // as stale while the navigation stayed pending forever.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a", false)]);
        reduce(&mut state, Action::Jump(PathBuf::from("/slow")));
        assert_eq!(
            state.reload_effect(),
            Effect::LoadDirectory {
                path: PathBuf::from("/slow")
            }
        );
        loaded(&mut state, "/slow", vec![entry("z", false)]);
        assert_eq!(state.cwd, PathBuf::from("/slow"));
        assert!(!state.loading);
        assert!(state.pending.is_none());
    }

    #[test]
    fn an_error_status_survives_a_reload_but_not_a_navigation() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a", false)]);
        state.status = Status::Error("cannot move to trash".into());
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false)],
        );
        assert_eq!(state.status.text(), "cannot move to trash");
        reduce(&mut state, Action::Jump(PathBuf::from("/other")));
        loaded(&mut state, "/other", vec![entry("x", false)]);
        assert!(!state.status.is_error());
    }

    #[test]
    fn tab_open_adds_and_activates_a_tab_at_the_folder() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("docs", true)]);
        let effects = reduce(&mut state, Action::TabOpen(PathBuf::from("/work/docs")));
        assert_eq!(state.tabs.len(), 2);
        assert_eq!(state.active_tab, 1);
        assert_eq!(state.cwd, PathBuf::from("/work/docs"));
        assert!(effects.contains(&Effect::LoadDirectory {
            path: PathBuf::from("/work/docs")
        }));
        // The original tab is untouched.
        assert_eq!(state.tabs[0].cwd, PathBuf::from("/work"));
        loaded(&mut state, "/work/docs", vec![entry("a.md", false)]);
        assert!(!state.loading);
        assert_eq!(state.entries.len(), 1);
    }

    #[test]
    fn esc_clearing_a_filter_keeps_the_cursor_entry() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple", false),
                entry("banana", false),
                entry("cherry", false),
            ],
        );
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        assert_eq!(state.current().unwrap().name, "banana");
        reduce(&mut state, Action::ExitVisual);
        assert!(state.filter_query.is_none());
        assert_eq!(state.current().unwrap().name, "banana");
    }

    #[test]
    fn filter_change_follows_or_drops_the_visual_anchor() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("xa", false),
                entry("b", false),
                entry("c", false),
                entry("ya", false),
            ],
        );
        // Anchor on xa, cursor on b; filter "a" hides b: the range must
        // not silently become xa..ya.
        reduce(&mut state, Action::VisualToggle);
        state.select(1);
        reduce(
            &mut state,
            Action::Filter {
                query: Some("a".into()),
            },
        );
        let range: Vec<_> = state.selection().collect();
        let names: Vec<_> = range
            .iter()
            .filter_map(|&p| state.visible_entry(p))
            .map(|e| e.name.clone())
            .collect();
        assert!(
            !names.contains(&"ya".to_string()),
            "range grew to {names:?}"
        );
        // Anchor entry filtered out entirely: visual mode ends.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("b", false), entry("xa", false)],
        );
        reduce(&mut state, Action::VisualToggle);
        reduce(
            &mut state,
            Action::Filter {
                query: Some("a".into()),
            },
        );
        assert!(!state.visual_active());
    }

    #[test]
    fn filter_reset_on_navigation() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.txt", false), entry("b.txt", false)],
        );
        reduce(
            &mut state,
            Action::Filter {
                query: Some("a".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        reduce(&mut state, Action::Jump(PathBuf::from("/other")));
        loaded(
            &mut state,
            "/other",
            vec![entry("x.txt", false), entry("y.txt", false)],
        );
        // The filter is reset after a directory change.
        assert!(state.filter_query.is_none());
        assert_eq!(state.visible_len(), 2);
    }

    #[test]
    fn esc_clears_active_filter_and_emits_refresh() {
        // Yazi parity: Esc in normal mode clears an active filter.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple.txt", false),
                entry("banana.txt", false),
                entry("cherry.txt", false),
            ],
        );
        state.select(2);
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        assert!(state.filter_query.is_some());
        // The cursor was on cherry (index 2) — it was clamped by the filter to
        // banana.txt. After Esc the full list must be back.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.filter_query.is_none());
        assert_eq!(state.visible_len(), 3);
        assert_eq!(
            effects,
            vec![Effect::RefreshList],
            "filter clear must emit a refresh effect for the UI"
        );
    }

    #[test]
    fn esc_prefers_visual_exit_over_filter_clear() {
        // If visual mode is active AND a filter is set, visual exit wins —
        // clearing the filter then needs another Esc.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("aa.txt", false),
                entry("ab.txt", false),
                entry("xy.txt", false),
            ],
        );
        reduce(
            &mut state,
            Action::Filter {
                query: Some("a".into()),
            },
        );
        assert_eq!(state.visible_len(), 2);
        reduce(&mut state, Action::VisualToggle);
        assert!(state.visual_active());
        // First Esc: end visual, the filter remains.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(!state.visual_active());
        assert!(
            state.filter_query.is_some(),
            "filter may only be cleared by Esc if no visual was active"
        );
        assert!(effects.is_empty(), "visual exit does not emit RefreshList");
        // Second Esc: now clear the filter.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.filter_query.is_none());
        assert_eq!(
            effects,
            vec![Effect::RefreshList],
            "filter clear emits RefreshList"
        );
        assert_eq!(state.visible_len(), 3);
    }

    #[test]
    fn esc_without_visual_or_filter_is_noop() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.txt", false), entry("b.txt", false)],
        );
        state.select(1);
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(effects.is_empty(), "an idle Esc must not emit anything");
        assert_eq!(state.cursor, 1);
        assert!(state.filter_query.is_none());
    }

    // --- Multi-Selection (Space / C-a / C-r / Commit) -----------------------

    #[test]
    fn space_toggles_cursor_entry_only() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a.txt", false),
                entry("b.txt", false),
                entry("c.txt", false),
            ],
        );
        // First Space on a.txt → insert.
        reduce(&mut state, Action::ToggleSelection);
        assert_eq!(state.selected.len(), 1);
        assert!(state.selected.contains(&0));
        // Second Space on a.txt → out again.
        reduce(&mut state, Action::ToggleSelection);
        assert!(state.selected.is_empty());
    }

    #[test]
    fn space_toggles_then_moves_next_via_binding() {
        // Yazi binding: `[ "toggle", "arrow 1" ]` — from actions_from_binding
        // two actions come one after another.
        let cwd = Path::new("/work");
        let binding = zuki_config::Binding {
            chord: Vec::new(),
            actions: vec![
                zuki_config::Action {
                    name: "toggle".into(),
                    args: Vec::new(),
                    raw: "toggle".into(),
                },
                zuki_config::Action {
                    name: "arrow".into(),
                    args: vec!["1".into()],
                    raw: "arrow 1".into(),
                },
            ],
            desc: None,
            source: zuki_config::BindingSource::Preset,
        };
        let actions = crate::action::actions_from_binding(&binding, cwd, None);
        assert_eq!(actions, [Action::ToggleSelection, Action::MoveNext]);

        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a.txt", false),
                entry("b.txt", false),
                entry("c.txt", false),
            ],
        );
        for action in actions {
            reduce(&mut state, action);
        }
        // a.txt selected, cursor on b.txt.
        assert!(state.selected.contains(&0));
        assert_eq!(state.cursor, 1);
    }

    #[test]
    fn select_all_selects_only_visible_entries() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("alpha.txt", false),
                entry("beta.txt", false),
                entry("gamma.txt", false),
            ],
        );
        reduce(
            &mut state,
            Action::Filter {
                query: Some("a".into()),
            },
        );
        // Filter "a" matches alpha, beta, gamma — all three visible.
        assert_eq!(state.visible_len(), 3);
        reduce(&mut state, Action::SelectAll);
        assert_eq!(state.selected.len(), 3);
        // Again with real filter restriction:
        reduce(
            &mut state,
            Action::Filter {
                query: Some("amm".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        state.selected.clear();
        reduce(&mut state, Action::SelectAll);
        assert_eq!(state.selected.len(), 1);
        assert!(state.selected.contains(&2), "only gamma should be selected");
    }

    #[test]
    fn invert_selection_toggles_visible_range() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a.txt", false),
                entry("b.txt", false),
                entry("c.txt", false),
            ],
        );
        state.selected.insert(0); // a selected
        reduce(&mut state, Action::InvertSelection);
        // a out now, b+c in.
        assert!(!state.selected.contains(&0));
        assert!(state.selected.contains(&1));
        assert!(state.selected.contains(&2));
        assert_eq!(state.selected.len(), 2);
    }

    #[test]
    fn commit_visual_copies_range_into_selected() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("aa", false),
                entry("ab", false),
                entry("ac", false),
                entry("xy", false),
            ],
        );
        // Cursor on 1 (ab), visual toggle, cursor on 2 (ac).
        state.select(1);
        reduce(&mut state, Action::VisualToggle);
        state.select(2);
        reduce(&mut state, Action::CommitVisual);
        // Visual mode off; ab+ac selected.
        assert!(!state.visual_active());
        assert!(state.selected.contains(&1));
        assert!(state.selected.contains(&2));
        assert!(!state.selected.contains(&0));
        assert!(!state.selected.contains(&3));
    }

    #[test]
    fn focused_paths_prefers_selected_over_visual() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a", false),
                entry("b", false),
                entry("c", false),
                entry("d", false),
            ],
        );
        // Persistent: a+d selected. Then visual active 1..2 (b+c).
        state.selected.insert(0);
        state.selected.insert(3);
        state.select(1);
        reduce(&mut state, Action::VisualToggle);
        state.select(2);
        // Yank/Remove: the persistent selection wins.
        let paths = state.focused_paths();
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().any(|p| p.ends_with("a")));
        assert!(paths.iter().any(|p| p.ends_with("d")));
        assert!(!paths.iter().any(|p| p.ends_with("b")));
        assert!(!paths.iter().any(|p| p.ends_with("c")));
    }

    #[test]
    fn shell_action_resolves_placeholders_into_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false), entry("sub", true)],
        );
        // Cursor on `b` (file) → CURRENT = b. No mark → SELECTED = cursor.
        state.select(1);
        let effects = reduce(
            &mut state,
            Action::Shell {
                command: "kitty".into(),
            },
        );
        assert_eq!(
            effects,
            vec![Effect::Shell {
                command: "kitty".into(),
                cwd: PathBuf::from("/work"),
                selected: vec![PathBuf::from("/work/b")],
                current: Some(PathBuf::from("/work/b")),
            }]
        );
        assert!(matches!(state.status, Status::Info(ref s) if s == "$ kitty"));
    }

    #[test]
    fn shell_action_with_marks_uses_selected_paths() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false), entry("sub", true)],
        );
        // Marks a+b, cursor on the directory `sub` → CURRENT stays empty.
        state.selected.insert(0);
        state.selected.insert(1);
        state.select(2);
        let effects = reduce(
            &mut state,
            Action::Shell {
                command: "ls".into(),
            },
        );
        assert_eq!(
            effects,
            vec![Effect::Shell {
                command: "ls".into(),
                cwd: PathBuf::from("/work"),
                selected: vec![PathBuf::from("/work/a"), PathBuf::from("/work/b")],
                current: None,
            }]
        );
    }

    #[test]
    fn shell_prompt_action_emits_prompt_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        let effects = reduce(&mut state, Action::ShellPrompt);
        assert_eq!(effects, vec![Effect::ShellPrompt]);
        assert!(matches!(state.status, Status::Info(ref s) if s == "shell"));
    }

    #[test]
    fn about_action_emits_about_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        let effects = reduce(&mut state, Action::About);
        assert_eq!(effects, vec![Effect::About]);
    }

    #[test]
    fn help_action_emits_help_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        let effects = reduce(&mut state, Action::Help);
        assert_eq!(effects, vec![Effect::Help]);
    }

    #[test]
    fn seek_action_emits_seek_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        let effects = reduce(&mut state, Action::Seek { amount: 5 });
        assert_eq!(effects, vec![Effect::Seek { amount: 5 }]);
        let effects = reduce(&mut state, Action::Seek { amount: -5 });
        assert_eq!(effects, vec![Effect::Seek { amount: -5 }]);
    }

    #[test]
    fn esc_clears_selection_before_filter() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple", false),
                entry("banana", false),
                entry("cherry", false),
            ],
        );
        state.selected.insert(0);
        state.selected.insert(2);
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        // First Esc: clear the selection (the filter stays!).
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.selected.is_empty());
        assert!(
            state.filter_query.is_some(),
            "the filter may survive the first Esc"
        );
        assert_eq!(effects.len(), 1, "refresh because of selection change");
        // Second Esc: clear the filter.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.filter_query.is_none());
        assert_eq!(effects.len(), 1);
        // Third Esc: nothing left.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(effects.is_empty());
    }

    #[test]
    fn selection_survives_filter_change() {
        // Yazi parity: changing the filter does NOT clear the persistent selection
        // — only reload/directory change does that.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("apple", false),
                entry("banana", false),
                entry("cherry", false),
            ],
        );
        state.selected.insert(0); // apple
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        // Apple invisible, but still selected.
        assert_eq!(state.visible_len(), 1);
        assert!(state.selected.contains(&0));
        // Release the filter → apple stays selected.
        reduce(&mut state, Action::Filter { query: None });
        assert!(state.selected.contains(&0));
    }

    // --- OpenInteractive (open with …) -------------------------------------

    #[test]
    fn open_interactive_emits_effect_for_file() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("readme.txt", false), entry("subdir", true)],
        );
        state.select(0);
        let effects = reduce(&mut state, Action::OpenInteractive);
        assert_eq!(
            effects,
            vec![Effect::OpenInteractive {
                path: PathBuf::from("/work/readme.txt"),
            }],
            "file: OpenInteractive effect with cursor path"
        );
    }

    #[test]
    fn open_interactive_rejects_folder() {
        // Yazi parity: `O` on a folder is a user-readable
        // hint message, not an action.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("readme.txt", false), entry("subdir", true)],
        );
        state.select(1); // subdir
        let effects = reduce(&mut state, Action::OpenInteractive);
        assert!(effects.is_empty(), "folders must not emit an effect");
        assert!(
            matches!(&state.status, Status::Info(s) if s.contains("folders")),
            "status should hint at Enter; was: {:?}",
            state.status
        );
    }

    #[test]
    fn open_interactive_noop_when_empty() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![]);
        let effects = reduce(&mut state, Action::OpenInteractive);
        assert!(effects.is_empty());
        assert!(
            matches!(&state.status, Status::Info(s) if s.contains("Nothing")),
            "status should report an empty list; was: {:?}",
            state.status
        );
    }

    #[test]
    fn open_interactive_works_in_filtered_view() {
        // The cursor points in the filter space to the visible entry, not to
        // the entries index. `O` must deliver the right path.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("alpha.txt", false),
                entry("banana.txt", false),
                entry("cherry.txt", false),
            ],
        );
        reduce(
            &mut state,
            Action::Filter {
                query: Some("an".into()),
            },
        );
        assert_eq!(state.visible_len(), 1);
        state.select(0);
        let effects = reduce(&mut state, Action::OpenInteractive);
        assert_eq!(
            effects,
            vec![Effect::OpenInteractive {
                path: PathBuf::from("/work/banana.txt"),
            }],
            "filtered view: cursor must deliver the visible path"
        );
    }

    #[test]
    fn cursor_keeps_position_when_current_entry_is_gone() {
        // Typical reload after deletion: the marked file has vanished.
        // Expectation: the cursor stays on its position, does not jump to 0.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a", false),
                entry("b", false),
                entry("c", false),
                entry("d", false),
            ],
        );
        state.select(2);
        // "c" was deleted → list without c.
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false), entry("d", false)],
        );
        assert_eq!(state.cursor, 2);
        assert_eq!(state.current().unwrap().name, "d");

        // Last element deleted → clamped to the new last element.
        state.select(2);
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false)],
        );
        assert_eq!(state.cursor, 1);
        assert_eq!(state.current().unwrap().name, "b");
    }

    #[test]
    fn remove_targets_visual_range_and_exits_visual() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a.txt", false),
                entry("b.txt", false),
                entry("c.txt", false),
            ],
        );
        state.select(0);
        reduce(&mut state, Action::VisualToggle);
        state.select(2);
        let paths: Vec<PathBuf> = state
            .entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        let effects = reduce(
            &mut state,
            Action::Remove {
                paths,
                permanently: true,
            },
        );
        assert_eq!(
            effects,
            [Effect::Remove {
                paths: vec![
                    PathBuf::from("/work/a.txt"),
                    PathBuf::from("/work/b.txt"),
                    PathBuf::from("/work/c.txt")
                ],
                permanently: true
            }]
        );
        assert!(!state.visual_active());
        assert!(state.status.text().contains("Permanently deleting 3 items"));
    }

    #[test]
    fn remove_request_only_sets_status() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        assert!(reduce(&mut state, Action::RemoveRequest { permanently: false }).is_empty());
    }

    #[test]
    fn trash_bin_emits_effect() {
        // The core stays path-agnostic: the UI resolves the trash
        // directory (env-based) and loads it.
        let mut state = AppState::new(PathBuf::from("/work"));
        assert_eq!(reduce(&mut state, Action::TrashBin), [Effect::TrashBin]);
    }

    #[test]
    fn restore_sets_status_and_emits_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        let paths = vec![PathBuf::from("/tmp/Trash/files/a.txt")];
        let effects = reduce(
            &mut state,
            Action::Restore {
                paths: paths.clone(),
            },
        );
        assert_eq!(effects, [Effect::Restore { paths }]);
        assert_eq!(state.status.text(), "Restoring 1 item …");
    }

    #[test]
    fn restore_with_multiple_items_counts_them() {
        let mut state = AppState::new(PathBuf::from("/work"));
        let paths = vec![
            PathBuf::from("/tmp/Trash/files/a"),
            PathBuf::from("/tmp/Trash/files/b"),
        ];
        let effects = reduce(
            &mut state,
            Action::Restore {
                paths: paths.clone(),
            },
        );
        assert_eq!(effects, [Effect::Restore { paths }]);
        assert_eq!(state.status.text(), "Restoring 2 items …");
    }

    #[test]
    fn restore_with_empty_paths_is_a_noop() {
        let mut state = AppState::new(PathBuf::from("/work"));
        assert!(reduce(&mut state, Action::Restore { paths: Vec::new() }).is_empty());
    }

    #[test]
    fn empty_trash_request_only_sets_status() {
        let mut state = AppState::new(PathBuf::from("/work"));
        assert!(reduce(&mut state, Action::EmptyTrashRequest).is_empty());
        assert_eq!(
            state.status.text(),
            "Emptying the trash requires confirmation"
        );
    }

    #[test]
    fn empty_trash_emits_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        assert_eq!(reduce(&mut state, Action::EmptyTrash), [Effect::EmptyTrash]);
    }

    #[test]
    fn tab_title_shows_trash_label_when_in_trash_view() {
        let mut state = AppState::new(PathBuf::from("/tmp/Trash/files"));
        state.trash = true;
        assert_eq!(state.title(), "Trash");
        // A custom name wins over the trash label.
        state.name = Some("custom".to_string());
        assert_eq!(state.title(), "custom");
        // Back to a normal directory → basename again.
        state.name = None;
        state.trash = false;
        assert_eq!(state.title(), "files");
    }

    #[test]
    fn quit_returns_quit_effect() {
        let mut state = AppState::new(PathBuf::from("/"));
        assert_eq!(reduce(&mut state, Action::Quit), [Effect::Quit]);
    }

    #[test]
    fn enter_on_file_emits_open_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("readme.md", false)]);
        assert_eq!(
            reduce(&mut state, Action::Enter),
            [Effect::Open {
                path: PathBuf::from("/work/readme.md")
            }]
        );
        assert!(state.status.text().contains("Opening"));
    }

    #[test]
    fn enter_on_archive_emits_extract_effect() {
        // Yazi parity: Enter on an archive (open table → extract)
        // extracts instead of "open with app".
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.zip", false), entry("b.md", false)],
        );
        assert_eq!(
            reduce(&mut state, Action::Enter),
            [Effect::Extract {
                src: PathBuf::from("/work/a.zip"),
                dst: PathBuf::from("/work"),
            }]
        );
        assert!(state.status.text().contains("Extracting"));
    }

    #[test]
    fn enter_on_plain_tar_double_ext_emits_extract() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("stuff.tar.xz", false)]);
        assert_eq!(
            reduce(&mut state, Action::Enter),
            [Effect::Extract {
                src: PathBuf::from("/work/stuff.tar.xz"),
                dst: PathBuf::from("/work"),
            }]
        );
    }

    #[test]
    fn extract_action_emits_extract_effect() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.tar.gz", false)]);
        assert_eq!(
            reduce(&mut state, Action::Extract),
            [Effect::Extract {
                src: PathBuf::from("/work/a.tar.gz"),
                dst: PathBuf::from("/work"),
            }]
        );
    }

    #[test]
    fn extract_action_on_non_archive_is_noop() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.md", false)]);
        assert_eq!(reduce(&mut state, Action::Extract), Vec::<Effect>::new());
        assert!(state.status.text().contains("Nothing to extract"));
    }

    #[test]
    fn fileinfo_action_single_cursor_entry() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.txt", false), entry("dir", true)],
        );
        state.select(0);
        assert_eq!(
            reduce(&mut state, Action::FileInfo),
            [Effect::FileInfo {
                paths: vec![PathBuf::from("/work/a.txt")]
            }]
        );
        assert!(state.status.text().contains("Info: a.txt"));
    }

    #[test]
    fn fileinfo_action_works_for_directories_too() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("dir", true)]);
        assert_eq!(
            reduce(&mut state, Action::FileInfo),
            [Effect::FileInfo {
                paths: vec![PathBuf::from("/work/dir")]
            }]
        );
    }

    #[test]
    fn fileinfo_action_collects_marked_entries() {
        // Marks (<space>) before visual — like Compress/Remove.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![
                entry("a", false),
                entry("b", false),
                entry("c", false),
                entry("d", false),
            ],
        );
        state.select(0);
        reduce(&mut state, Action::ToggleSelection);
        state.select(2);
        reduce(&mut state, Action::ToggleSelection);

        let effects = reduce(&mut state, Action::FileInfo);
        assert_eq!(
            effects,
            [Effect::FileInfo {
                paths: vec![PathBuf::from("/work/a"), PathBuf::from("/work/c")]
            }]
        );
        assert!(
            state.status.text().contains("Info: 2 entries"),
            "status: {:?}",
            state.status.text()
        );
    }

    #[test]
    fn fileinfo_action_without_entry_is_noop() {
        let mut state = AppState::new(PathBuf::from("/work"));
        assert_eq!(reduce(&mut state, Action::FileInfo), Vec::<Effect>::new());
    }

    #[test]
    fn copy_action_copies_cursor_path() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.txt", false), entry("dir", true)],
        );
        state.select(0);
        assert_eq!(
            reduce(&mut state, Action::Copy { ty: CopyType::Path }),
            [Effect::CopyText {
                text: "/work/a.txt".into(),
            }]
        );
        assert!(
            state.status.text().contains("Copied 1 entry"),
            "status: {:?}",
            state.status.text()
        );
    }

    #[test]
    fn copy_action_modes_build_the_right_text() {
        for (ty, expected) in [
            (CopyType::Path, "/work/a.txt"),
            (CopyType::Url, "file:///work/a.txt"),
            (CopyType::DirPath, "/work"),
            (CopyType::DirUrl, "file:///work"),
            (CopyType::Filename, "a.txt"),
            (CopyType::NameWithoutExt, "a"),
        ] {
            let mut state = AppState::new(PathBuf::from("/work"));
            loaded(&mut state, "/work", vec![entry("a.txt", false)]);
            state.select(0);
            assert_eq!(
                reduce(&mut state, Action::Copy { ty }),
                [Effect::CopyText {
                    text: expected.to_string(),
                }],
                "type {ty:?}"
            );
        }
    }

    #[test]
    fn copy_action_copies_marked_entries_as_lines() {
        // Marks (<space>) — like Compress/Remove/FileInfo.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b.txt", false), entry("c", false)],
        );
        state.select(0);
        reduce(&mut state, Action::ToggleSelection);
        state.select(1);
        reduce(&mut state, Action::ToggleSelection);
        state.select(2);
        assert_eq!(
            reduce(
                &mut state,
                Action::Copy {
                    ty: CopyType::Filename
                }
            ),
            [Effect::CopyText {
                text: "a\nb.txt".into(),
            }]
        );
        assert!(
            state.status.text().contains("Copied 2 entries"),
            "status: {:?}",
            state.status.text()
        );
    }

    #[test]
    fn copy_action_dirpath_falls_back_to_cwd_without_focus() {
        // Empty directory: yazi copies the CWD path for dir types.
        let mut state = AppState::new(PathBuf::from("/work"));
        assert_eq!(
            reduce(
                &mut state,
                Action::Copy {
                    ty: CopyType::DirPath
                }
            ),
            [Effect::CopyText {
                text: "/work".into(),
            }]
        );
        // The non-dir types have nothing to copy then.
        let mut state = AppState::new(PathBuf::from("/work"));
        assert_eq!(
            reduce(&mut state, Action::Copy { ty: CopyType::Path }),
            Vec::<Effect>::new()
        );
        assert!(
            state.status.text().contains("Nothing to copy"),
            "status: {:?}",
            state.status.text()
        );
    }

    #[test]
    fn compress_prompt_default_name_trims_archive_ext() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("photos.tar.gz", false)]);
        assert_eq!(
            reduce(&mut state, Action::CompressPrompt),
            [Effect::CompressPrompt {
                default_name: "photos".into(),
            }]
        );
    }

    #[test]
    fn compress_action_resolves_relative_archive_against_cwd() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.txt", false), entry("b.txt", false)],
        );
        state.select(0);
        assert_eq!(
            reduce(
                &mut state,
                Action::Compress {
                    archive: "out.zip".into()
                }
            ),
            [Effect::Compress {
                sources: vec![PathBuf::from("/work/a.txt")],
                dst: PathBuf::from("/work"),
                archive: PathBuf::from("/work/out.zip"),
            }]
        );
    }

    #[test]
    fn compress_action_keeps_absolute_archive() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        state.select(0);
        assert_eq!(
            reduce(
                &mut state,
                Action::Compress {
                    archive: "/tmp/out.zip".into()
                }
            ),
            [Effect::Compress {
                sources: vec![PathBuf::from("/work/a.txt")],
                dst: PathBuf::from("/work"),
                archive: PathBuf::from("/tmp/out.zip"),
            }]
        );
    }

    #[test]
    fn compress_action_with_no_selection_is_noop() {
        let mut state = AppState::new(PathBuf::from("/work"));
        // No entries → focused_paths empty → no effect.
        assert_eq!(
            reduce(
                &mut state,
                Action::Compress {
                    archive: "out.zip".into()
                }
            ),
            Vec::<Effect>::new()
        );
    }

    #[test]
    fn yank_emits_current_path() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("a.txt", false), entry("b.txt", false)],
        );
        state.select(1);
        assert_eq!(
            reduce(&mut state, Action::Yank),
            [Effect::Yank {
                paths: vec![PathBuf::from("/work/b.txt")]
            }]
        );
        assert_eq!(state.status.text(), "Yanked 1 item");
    }

    #[test]
    fn jump_query_emits_prompt_effect() {
        // `z`/`plugin fzf`: reducer mapped to `JumpPrompt` — the UI builds
        // the dialog and maintains the walker.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        let effects = reduce(&mut state, Action::JumpQuery);
        assert!(
            matches!(effects.as_slice(), [Effect::JumpPrompt]),
            "expected JumpPrompt, got {effects:?}"
        );
    }

    #[test]
    fn zoxide_query_emits_prompt_effect() {
        // UI case: the reducer emits the trigger, the UI then presents
        // the actual prompt with live query.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        let effects = reduce(&mut state, Action::ZoxideQuery);
        assert!(
            matches!(effects.as_slice(), [Effect::ZoxidePrompt]),
            "expected ZoxidePrompt, got {effects:?}"
        );
    }

    #[test]
    fn jump_to_dir_navigates_into_it() {
        // Directory hit: we land directly in the folder (yazi parity
        // with fzf: cd on dir).
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        let effects = reduce(
            &mut state,
            Action::JumpTo {
                path: PathBuf::from("/tmp/docs"),
                is_dir: true,
            },
        );
        assert!(
            matches!(effects.as_slice(), [Effect::LoadDirectory { path }] if path == &PathBuf::from("/tmp/docs")),
            "expected LoadDirectory(/tmp/docs), got {effects:?}"
        );
    }

    #[test]
    fn jump_to_file_loads_parent_with_select() {
        // File hit: we land in the parent directory and select
        // the file (yazi pattern: user presses Enter for the actual
        // opening). No immediate Effect::Open.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        let effects = reduce(
            &mut state,
            Action::JumpTo {
                path: PathBuf::from("/tmp/docs/note.md"),
                is_dir: false,
            },
        );
        assert!(
            matches!(effects.as_slice(), [Effect::LoadDirectory { path }] if path == &PathBuf::from("/tmp/docs")),
            "expected LoadDirectory(/tmp/docs), got {effects:?}"
        );
        // The pending reason must be "Select(note.md)".
        let pending = state.pending.as_ref().expect("pending should exist");
        assert!(matches!(&pending.reason, NavigationReason::Select(name) if name == "note.md"));
    }

    #[test]
    fn zoxide_jump_navigates_to_target_directory() {
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        let target = PathBuf::from("/tmp");
        let effects = reduce(&mut state, Action::ZoxideJump(target.clone()));
        assert!(
            matches!(effects.as_slice(), [Effect::LoadDirectory { path }] if path == &target),
            "expected LoadDirectory({target:?}), got {effects:?}"
        );
        assert!(state.loading);
    }

    #[test]
    fn directory_loaded_emits_zoxide_track_effect() {
        // Every successful navigation should tell zoxide the new cwd.
        // The UI catches the effect and feeds it into a background lane.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        reduce(&mut state, Action::Jump(PathBuf::from("/tmp")));
        let effects = apply_event(
            &mut state,
            CoreEvent::DirectoryLoaded {
                path: PathBuf::from("/tmp"),
                entries: vec![entry("x.txt", false)],
            },
        );
        assert!(
            effects.iter().any(
                |e| matches!(e, Effect::ZoxideTrack { path } if path == &PathBuf::from("/tmp"))
            ),
            "expected ZoxideTrack, got {effects:?}"
        );
    }

    #[test]
    fn stale_directory_loaded_is_dropped() {
        // A load result for a directory the user already left must not
        // replace cwd/entries or eat the pending navigation.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        reduce(&mut state, Action::Jump(PathBuf::from("/tmp")));
        assert!(state.loading);
        // The (slow) /work load finishes after the navigation to /tmp.
        let effects = apply_event(
            &mut state,
            CoreEvent::DirectoryLoaded {
                path: PathBuf::from("/work"),
                entries: vec![entry("stale", false)],
            },
        );
        assert!(
            effects.is_empty(),
            "stale load must not emit effects: {effects:?}"
        );
        assert_eq!(state.cwd, PathBuf::from("/work"));
        assert_eq!(state.current().unwrap().name, "a.txt");
        assert!(state.loading);
        let pending = state.pending.as_ref().expect("pending must be kept");
        assert_eq!(pending.path, PathBuf::from("/tmp"));
    }

    #[test]
    fn stale_directory_failed_is_dropped() {
        // A failure for a directory the user already left must not clear
        // the active navigation's pending/loading state or flash an error.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.txt", false)]);
        reduce(&mut state, Action::Jump(PathBuf::from("/tmp")));
        apply_event(
            &mut state,
            CoreEvent::DirectoryFailed {
                path: PathBuf::from("/work"),
                message: "denied".into(),
            },
        );
        assert_eq!(state.cwd, PathBuf::from("/work"));
        assert!(state.loading);
        assert!(!state.status.is_error());
        let pending = state.pending.as_ref().expect("pending must be kept");
        assert_eq!(pending.path, PathBuf::from("/tmp"));
    }
}
