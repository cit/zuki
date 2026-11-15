//! AppState und deterministischer Reducer.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::action::{Action, Effect};
use crate::archive::{ArchiveKind, default_compress_name};
use crate::entry::FileEntry;

/// Wie eine Navigation in die History eingehängt wird.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationKind {
    Push,
    Back,
    Forward,
}

/// Warum ein Verzeichnis geladen wird; bestimmt, wohin der Cursor nach dem
/// Laden gesetzt wird. Öffentlich, weil `TabState::pending` diesen Typ
/// öffentlich trägt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigationReason {
    /// Kein spezielles Ziel (Reload, erster Load, …).
    Plain,
    /// Über h (parent) bzw. Back/Forward: der Ordner, aus dem wir kommen,
    /// soll im neuen Listing markiert werden.
    Select(OsString),
}

/// Laufende Navigation: wohin geht's, wie wurde sie ausgelöst und
/// was soll danach selektiert werden? Öffentlich, weil `TabState.pending`
/// es hält — die UI muss den Pfad lesen (für Generation-Vergleich).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingNavigation {
    pub path: PathBuf,
    pub kind: NavigationKind,
    pub reason: NavigationReason,
}

/// Sortierschlüssel für das Verzeichnis-Listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortBy {
    Alphabetical,
    Extension,
    Modified,
    Size,
}

/// Richtung der Sortierung.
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

/// Ergebnis eines Worker-Jobs.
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

/// Per-Tab-State. Alles, was pro Tab isoliert lebt, ist hier:
/// cwd, Listing, Cursor, Selection, Visual, Filter, History, Loading, Status.
/// Globale Sachen (Yank-Buffer, Sortier-Defaults, Keymap) bleiben in
/// [`AppState`] darüber.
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
    /// Visual-Mode-Anker (`None` = kein Visual Mode aktiv).
    pub visual_anchor: Option<usize>,
    /// Letzte Find-Query (`/`-/`?`-Suche), von `FindArrow` (n/N) genutzt.
    pub find_last: Option<(String, bool)>,
    /// Aktiver Filter (`f`).
    pub filter_query: Option<String>,
    /// Indizes in `entries`, die sichtbar sind. Immer aufsteigend sortiert.
    pub visible_indices: Vec<usize>,
    /// Persistent selektierte `entries`-Indizes.
    pub selected: std::collections::BTreeSet<usize>,
    /// Optionaler benutzerdefinierter Tab-Name (yazi `t r` / `tab_rename`).
    /// `None` heißt: Titel wird automatisch aus `cwd` abgeleitet.
    pub name: Option<String>,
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
            status: Status::Info("Ready".into()),
            pending: None,
            visual_anchor: None,
            find_last: None,
            filter_query: None,
            visible_indices: Vec::new(),
            selected: std::collections::BTreeSet::new(),
            name: None,
        }
    }

    /// Anzeige-Titel: benutzerdefinierter Name, sonst cwd-Basename
    /// (Fallback `/`). Kein Markup-Escaping — das ist Sache der UI.
    pub fn title(&self) -> String {
        if let Some(name) = &self.name
            && !name.is_empty()
        {
            return name.clone();
        }
        self.cwd
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("/")
            .to_string()
    }
}

/// Globaler App-State: eine Liste von Tabs plus aktiver Index. Alle per-Tab-
/// Felder leben in [`TabState`]; globale Felder sind hier direkt.
///
/// Für Rückwärtskompatibilität mit dem alten Single-Tab-Code implementiert
/// `AppState` `Deref`/`DerefMut` auf den aktiven Tab. Bestehender Code
/// (`state.entries`, `state.cursor`) funktioniert unverändert.
#[derive(Clone, Debug)]
pub struct AppState {
    /// Alle Tabs. Invariant: nie leer (`len() >= 1`).
    pub tabs: Vec<TabState>,
    /// Index des aktiven Tabs in `tabs`. Invariant: `< tabs.len()`.
    pub active_tab: usize,
    /// Yank-Buffer: Pfade + Cut-Flag. Global, weil Copy zwischen Tabs denkbar
    /// ist (Yazi-Parität).
    pub yank: Vec<PathBuf>,
    pub yank_cut: bool,
    /// Globale UI-Defaults (Sortierung, Hidden-Flag etc.). Werden beim
    /// `TabNew` auf den neuen Tab vererbt, danach pro Tab änderbar.
    pub show_hidden: bool,
    pub sort_by: SortBy,
    pub sort_order: SortOrder,
}

impl std::ops::Deref for AppState {
    type Target = TabState;
    fn deref(&self) -> &TabState {
        // Invariante: active_tab < tabs.len() — panikfrei.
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

    /// Liefert den gerade aktiven Tab (lesend).
    pub fn active(&self) -> &TabState {
        &self.tabs[self.active_tab]
    }

    /// Liefert den gerade aktiven Tab (schreibend).
    pub fn active_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active_tab]
    }

    /// Neuen Tab am Ende anhängen. Startet mit dem cwd des Arguments —
    /// meist der cwd des bisherigen aktiven Tabs (Yazi-Verhalten).
    /// Gibt den neuen Tab-Index zurück.
    pub fn tab_new(&mut self, cwd: PathBuf) -> usize {
        self.tabs.push(TabState::new(cwd));
        self.tabs.len() - 1
    }

    /// Schließt den Tab an Index `idx`. Wenn das der aktive Tab war,
    /// wird der Nachbar aktiv. Letzter Tab (Liste würde leer) ist nicht
    /// schließbar — false.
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

    /// Wechselt zum Tab mit Index `idx`. Ungültige Indizes werden
    /// geclamped statt zu paniken (UI-Robustheit).
    pub fn tab_switch(&mut self, idx: usize) -> usize {
        self.active_tab = idx.min(self.tabs.len().saturating_sub(1));
        self.active_tab
    }

    /// Nächsten Tab aktivieren (wrap-around).
    pub fn tab_next(&mut self) -> usize {
        self.active_tab = (self.active_tab + 1) % self.tabs.len().max(1);
        self.active_tab
    }

    /// Vorherigen Tab aktivieren (wrap-around).
    pub fn tab_prev(&mut self) -> usize {
        let n = self.tabs.len();
        if n == 0 {
            self.active_tab = 0;
        } else {
            self.active_tab = (self.active_tab + n - 1) % n;
        }
        self.active_tab
    }

    /// Sichtbarmachen — öffentliche API. Anzahl sichtbarer Einträge.
    pub fn visible_len(&self) -> usize {
        self.visible_indices.len()
    }

    /// True, wenn nichts sichtbar ist (egal ob Verzeichnis leer oder Filter
    /// alle Einträge rauswirft).
    pub fn visible_is_empty(&self) -> bool {
        self.visible_indices.is_empty()
    }

    /// Übersetzt eine sichtbare Position (`cursor`-Raum) in den `entries`-Index.
    pub fn entry_index(&self, view_index: usize) -> Option<usize> {
        self.visible_indices.get(view_index).copied()
    }

    /// Übersetzung sichtbarer Position → Datei-Eintrag (wie `entries[i]`).
    pub fn visible_entry(&self, view_index: usize) -> Option<&FileEntry> {
        self.entry_index(view_index).map(|i| &self.entries[i])
    }

    pub fn current(&self) -> Option<&FileEntry> {
        self.visible_entry(self.cursor)
    }

    /// Visual-Mode aktiv?
    pub fn visual_active(&self) -> bool {
        self.visual_anchor.is_some()
    }

    /// Markierte Sicht-Positionen für die UI: entweder der Visual-Bereich
    /// (Anker..Cursor) oder nur der Cursor. Die UI nutzt das für die Merkung
    /// in der Liste.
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

    /// Setzt den Filter und berechnet `visible_indices` neu. Der Cursor wird
    /// — wenn möglich — auf den vormals markierten Eintrag belassen, sonst
    /// an dieselbe Sicht-Position geklemmt (Yazi-Verhalten beim Eintippen).
    pub fn set_filter(&mut self, query: Option<String>) {
        // Nächster Selektions-Kandidat: was gerade unter dem Cursor liegt.
        let current_path = self.current().map(|entry| entry.path.clone());
        self.filter_query = match query {
            Some(q) if q.is_empty() => None,
            other => other,
        };
        self.recompute_visible();
        if let Some(path) = current_path {
            // Cursor auf denselben Eintrag zurücksetzen, falls sichtbar.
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
        // Fallback: an Sichtlänge klemmen.
        self.cursor = self.cursor.min(self.visible_len().saturating_sub(1));
    }

    /// Baut `visible_indices` aus `entries` + `filter_query` neu auf.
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
    }

    pub fn can_go_back(&self) -> bool {
        self.history_pos > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_pos + 1 < self.history.len()
    }

    /// Effekt, um das aktuelle Verzeichnis (erneut) zu laden.
    pub fn reload_effect(&self) -> Effect {
        Effect::LoadDirectory {
            path: self.cwd.clone(),
        }
    }

    /// Wählt den sichtbaren Eintrag an `index`, geklemmt auf den gültigen
    /// Bereich (Sicht-Länge, nicht `entries.len()`).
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
        self.status = Status::Info(format!("Loading {} …", path.display()));
        self.pending = Some(PendingNavigation {
            path: path.clone(),
            kind,
            reason,
        });
        vec![Effect::LoadDirectory { path }]
    }

    /// Sammelt die Pfade, die zu einer Operation anstehen (für `y`, `d`,
    /// `D`, `r` etc.). Priorität (yazi-paritätisch):
    ///
    /// 1. **Persistente Selektion** (`selected`): enthält `entries`-Indizes;
    ///    wir liefern nur Einträge, die noch existieren.
    /// 2. **Visual-Bereich**: aktiver Anker+Cursor (Sicht-Positionen).
    /// 3. **Cursor-Eintrag** als Fallback.
    ///
    /// Leere Liste, wenn nichts sichtbar ist. Die Sicht wirkt als Filter:
    /// ein unsichtbarer, aber persistenter Treffer bleibt betroffen.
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

/// Führt eine Action aus und liefert die nötigen Effekte.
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
                // Yazi-Parität: Die Open-Table macht aus „Enter auf
                // Archiv" ein Extract (extract → Elternverzeichnis).
                // `cx` löst dieselbe Aktion explizit aus.
                let cwd = state.cwd.clone();
                state.status = Status::Info(format!("Extracting {name} …"));
                vec![Effect::Extract {
                    src: path,
                    dst: cwd,
                }]
            } else {
                state.status = Status::Info(format!("Opening {name} …"));
                vec![Effect::Open { path }]
            }
        }
        Action::OpenInteractive => {
            // Wir schalten hier nur auf „UI übernimm bitte“ — das
            // Auflisten der registrierten Apps liegt in GTK-Hand (GIO).
            // Der Reducer validiert nur, dass wir eine Datei unter dem
            // Cursor haben (kein Ordner, keine leere Liste).
            let Some(entry) = state.current() else {
                state.status = Status::Info("Nothing to open".into());
                return Vec::new();
            };
            if entry.is_dir() {
                state.status = Status::Info("Use Enter to open folders".into());
                return Vec::new();
            }
            let name = entry.name.clone();
            let path = entry.path.clone();
            state.status = Status::Info(format!("Open {name} with …"));
            vec![Effect::OpenInteractive { path }]
        }
        Action::Shell { command } => {
            // Yazi-`spawn`-Semantik: Platzhalter (PWD, SELECTED, CURRENT)
            // werden hier aufgelöst, die eigentliche Ausführung (sh -c,
            // detached) ist eine UI-Effect — yzg-core bleibt rein.
            // SELECTED: markierte Pfade (marks/Visual/Cursor — focused_paths).
            // CURRENT: Cursor-Datei, wenn der Cursor auf einer Datei
            // steht (yazi: `$CURRENT` ist leer bei Verzeichnis-Cursor).
            let cwd = state.cwd.clone();
            let selected = state.focused_paths();
            let current = state.current().filter(|e| !e.is_dir()).map(|e| e.path.clone());
            state.status = Status::Info(format!("$ {command}"));
            vec![Effect::Shell {
                command,
                cwd,
                selected,
                current,
            }]
        }
        Action::ShellPrompt => {
            // Yazi `;`/`shell --interactive`: die UI öffnet den
            // `>`-Inline-Prompt; Enter committet den eingegebenen Text
            // als `Action::Shell` (siehe UI-Effect).
            state.status = Status::Info("shell".to_string());
            vec![Effect::ShellPrompt]
        }
        Action::CompressPrompt => {
            // `ca`: Archiv-Namen-Prompt. Default = Cursor-Datei-Name
            // ohne Extension (`a.txt` → `a`; die UI hängt ohne Extension
            // `.zip` an). Ohne Cursor-Datei → leer.
            let default_name = state
                .current()
                .filter(|e| !e.is_dir())
                .map(|e| default_compress_name(&e.name))
                .unwrap_or_default();
            state.status = Status::Info("Compress".to_string());
            vec![Effect::CompressPrompt { default_name }]
        }
        Action::Compress { archive } => {
            // Auswahl → EINES Archivs im cwd. sources = focused_paths
            // (Marks > Visual > Cursor). `archive` relativ → absolut
            // gegen cwd; das Format kommt aus der Extension (UI).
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
            state.status = Status::Info(format!(
                "Compressing {} item{} → {}",
                sources.len(),
                if sources.len() == 1 { "" } else { "s" },
                archive_path.display()
            ));
            vec![Effect::Compress {
                sources,
                dst,
                archive: archive_path,
            }]
        }
        Action::Extract => {
            // `cx` bzw. Enter auf Archiv: Cursor-Eintrag in seinem
            // Elternverzeichnis (== cwd) entpacken. Wie Enter-Arm —
            // hier ohne „Open“-Alternativen.
            let Some(entry) = state.current() else {
                return Vec::new();
            };
            if entry.is_dir() || !ArchiveKind::detect(&entry.name).is_extractable() {
                state.status = Status::Info("Nothing to extract".into());
                return Vec::new();
            }
            let src = entry.path.clone();
            let dst = state.cwd.clone();
            state.status = Status::Info(format!("Extracting {} …", entry.name));
            vec![Effect::Extract { src, dst }]
        }
        Action::FileInfo => {
            // `i`: Datei-Infos für `focused_paths` — dieselbe
            // Marks > Visual > Cursor-Semantik wie Compress/Remove.
            // Einzel-Eintrag → Details, mehrere → gemeinsame Infos
            // (Anzahl + Gesamtgröße, yazi-Parität).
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
                    format!("Info: {name}")
                }
                n => format!("Info: {n} entries"),
            };
            state.status = Status::Info(status);
            vec![Effect::FileInfo { paths }]
        }
        Action::Quit => vec![Effect::Quit],
        Action::Leave => match state.parent() {
            // Beim Verlassen (h) soll im Elternverzeichnis genau der Ordner
            // markiert werden, aus dem wir kommen (Yazi-Verhalten).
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
                // Im Ziel das Verzeichnis markieren, aus dem wir zurückgehen.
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
                "Hidden files shown".into()
            } else {
                "Hidden files hidden".into()
            });
            vec![state.reload_effect()]
        }
        Action::Reload => vec![state.reload_effect()],
        Action::Jump(path) => state.navigate(path, NavigationKind::Push),
        Action::SetSort(by, order) => {
            state.sort_by = by;
            state.sort_order = order;
            state.status = Status::Info(format!(
                "Sorted by {} ({})",
                match by {
                    SortBy::Alphabetical => "name",
                    SortBy::Extension => "extension",
                    SortBy::Modified => "modified",
                    SortBy::Size => "size",
                },
                if order.is_descending() {
                    "descending"
                } else {
                    "ascending"
                }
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
            state.status = Status::Info(format!(
                "Yanked {count} item{}",
                if count == 1 { "" } else { "s" }
            ));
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
            state.status = Status::Info(format!(
                "Cut {count} item{}",
                if count == 1 { "" } else { "s" }
            ));
            Vec::new()
        }
        Action::Paste { force } => {
            if state.yank.is_empty() {
                state.status = Status::Info("Nothing to paste".into());
                return Vec::new();
            }
            let sources = state.yank.clone();
            let cut = state.yank_cut;
            let dst = state.cwd.clone();
            let count = sources.len();
            state.status = Status::Info(format!(
                "{} {count} item{} → {}",
                if cut { "Moving" } else { "Copying" },
                if count == 1 { "" } else { "s" },
                dst.display()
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
                state.status = Status::Error("Root has no parent".into());
                return Vec::new();
            };
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed.contains(std::path::MAIN_SEPARATOR) {
                state.status = Status::Error("Invalid name".into());
                return Vec::new();
            }
            let from = entry.path.clone();
            let to = parent.join(trimmed);
            state.status = Status::Info(format!("Renaming to {trimmed} …"));
            vec![Effect::Rename { from, to }]
        }
        Action::Create { path, is_dir } => vec![Effect::Create { path, is_dir }],
        Action::RemoveRequest { .. } => {
            // Wird UI-seitig abgefangen (Bestätigungsdialog), dort wird
            // `Action::Remove` nachgeliefert.
            state.status = Status::Info("Remove requires confirmation".into());
            Vec::new()
        }
        Action::Remove { paths, permanently } => {
            if paths.is_empty() {
                return Vec::new();
            }
            state.visual_anchor = None;
            let count = paths.len();
            state.status = Status::Info(format!(
                "{} {count} item{} …",
                if permanently {
                    "Permanently deleting"
                } else {
                    "Trashing"
                },
                if count == 1 { "" } else { "s" }
            ));
            vec![Effect::Remove { paths, permanently }]
        }
        Action::VisualToggle => {
            if state.visual_active() {
                state.visual_anchor = None;
                state.status = Status::Info("Normal mode".into());
            } else {
                if state.visible_is_empty() {
                    state.status = Status::Info("Empty directory".into());
                    return Vec::new();
                }
                state.visual_anchor = Some(state.cursor);
                state.status = Status::Info("Visual mode".into());
            }
            Vec::new()
        }
        Action::ExitVisual => {
            // Yazi-Parität: `Esc` im Normalmodus geht die Kaskade durch:
            // 1. Visual-Mode beenden, 2. persistente Selektion löschen,
            // 3. aktiven Filter löschen. Jeder Schritt verhindert den
            // nächsten — der Nutzer löscht Stück für Stück.
            if state.visual_active() {
                state.visual_anchor = None;
                state.status = Status::Info("Normal mode".into());
                return Vec::new();
            }
            if !state.selected.is_empty() {
                state.selected.clear();
                state.status = Status::Info("Selection cleared".into());
                return vec![Effect::RefreshList];
            }
            if state.filter_query.take().is_some() {
                state.recompute_visible();
                // Cursor auf aktuellen Eintrag halten, wenn noch sichtbar;
                // sonst an Sichtlänge klemmen.
                if state.cursor >= state.visible_len() {
                    state.cursor = state.visible_len().saturating_sub(1);
                }
                state.status = Status::Info(format!("{} entries", state.entries.len()));
                return vec![Effect::RefreshList];
            }
            Vec::new()
        }
        Action::Find { query, previous } => {
            if query.is_empty() || state.visible_is_empty() {
                // Leeres Query: nichts tun — `find_last` bleibt bestehen,
                // damit ein versehentliches Öffnen + Schließen des Prompts
                // die bisherige Suche nicht kaputtmacht. Gelöscht wird
                // explizit bei Esc (siehe UI).
                return Vec::new();
            }
            // Find arbeitet im *sichtbaren* Bereich: aktive Filter schränken
            // den Springraum ein.
            let target = find_match(state, &query, state.cursor, previous);
            if let Some(view_index) = target {
                state.cursor = view_index;
                state.find_last = Some((query.clone(), previous));
                let name = &state.visible_entry(view_index).expect("in-bounds").name;
                state.status = Status::Info(format!("Found: {name}"));
            } else {
                state.status = Status::Error(format!("Not found: {query}"));
            }
            Vec::new()
        }
        Action::FindArrow { previous } => {
            let Some((last_query, _)) = state.find_last.clone() else {
                state.status = Status::Info("No active find".into());
                return Vec::new();
            };
            let target = find_match(state, &last_query, state.cursor, previous);
            if let Some(view_index) = target {
                state.cursor = view_index;
                let name = &state.visible_entry(view_index).expect("in-bounds").name;
                state.status = Status::Info(format!("Found: {name}"));
            } else {
                state.status = Status::Info(format!("No more matches for: {last_query}"));
            }
            Vec::new()
        }
        Action::FilterRequest => {
            // UI fängt dies ab und öffnet den Prompt; der Reducer meldet
            // nur zurück, dass die UI zuständig ist.
            Vec::new()
        }
        Action::Filter { query } => {
            state.set_filter(query);
            let visible = state.visible_len();
            let total = state.entries.len();
            state.status = if state.filter_query.is_some() {
                Status::Info(format!("{} of {} entries (filtered)", visible, total))
            } else {
                Status::Info(format!("{} entries", total))
            };
            Vec::new()
        }
        Action::ToggleSelection => {
            // Space: cursor-Eintrag togglen. Cursor ist eine Sicht-Position,
            // `selected` speichert `entries`-Indizes — erst übersetzen.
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
            // C-a: alle *sichtbaren* Einträge selektieren (bei aktivem
            // Filter nur die gefilterten Treffer, nicht das volle Set).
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
            // Visual-Mode beenden und Bereich als persistente Selektion
            // sichern (Yazis `V` bzw. Enter im Visual Mode).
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
            // UI öffnet den fzf-artigen Jump-Dialog. Walk im Hintergrund
            // via yzg_jump::JumpWalker; Filtern clientseitig.
            vec![Effect::JumpPrompt]
        }
        Action::ZoxideQuery => {
            // UI-Fall: öffnet den zoxide-Prompt. Der Reducer emittiert den
            // Trigger-Effect — der Dialog lebt in der UI, die Query geht
            // per Subprocess.
            vec![Effect::ZoxidePrompt]
        }
        Action::TabNew => {
            // Neuen Tab mit der cwd des bisherigen aktiven anlegen und
            // sofort aktivieren (Yazi-Verhalten).
            let cwd = state.cwd.clone();
            let idx = state.tab_new(cwd);
            state.tab_switch(idx);
            // Der neue Tab hat noch kein Listing — load-Effect anfordern.
            vec![
                Effect::RefreshList,
                Effect::LoadDirectory {
                    path: state.cwd.clone(),
                },
            ]
        }
        Action::TabClose => {
            // Wenn nur noch ein Tab uebrig: Quit. Sonst: entfernen.
            if state.tabs.len() <= 1 {
                vec![Effect::Quit]
            } else {
                state.tab_close(state.active_tab);
                // Aktiver Tab hat jetzt ggf. eine andere cwd/cursor —
                // UI muss Liste + Preview neu aufbauen.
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
            state.status = Status::Info(format!("Tab {}", new + 1));
            vec![Effect::RefreshList]
        }
        Action::TabSwitchRelative(delta) => {
            let new = if delta >= 0 {
                state.tab_next()
            } else {
                state.tab_prev()
            };
            state.status = Status::Info(format!("Tab {}", new + 1));
            vec![Effect::RefreshList]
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
            vec![Effect::RefreshList]
        }
        Action::TabRenamePrompt => {
            // UI oeffnet Inline-Prompt, mit aktuellem Titel vorbefüllt.
            vec![Effect::TabRenamePrompt]
        }
        Action::TasksShow => vec![Effect::TasksOverlay],
        Action::SearchPrompt { by_content } => {
            vec![Effect::SearchOverlay { by_content }]
        }
        Action::SearchSelect { path, is_dir } => {
            // Gleiche Semantik wie JumpTo: Dir → cd; File → parent-cd +
            // Selektion nach dem Load. Wir delegieren.
            reduce(state, Action::JumpTo { path, is_dir })
        }
        Action::TaskCancel(_) => {
            // Cancel an sich ist UI-Sache (JobHandle lebt dort); der
            // Reducer markiert nichts im State. Vollstaendig transparent.
            Vec::new()
        }
        Action::TabRenameCommit(name) => {
            let trimmed = name.trim();
            // Leer = Custom-Name löschen → automatischer cwd-Titel
            // (Yazi-Verhalten bei leerem Input im Rename-Dialog).
            state.active_mut().name = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
            // Tab-Leiste muss neu — RefreshList reicht, weil das
            // sync_ui ohnehin die Tabs neu aufbaut.
            vec![Effect::RefreshList]
        }
        Action::ZoxideJump(path) => {
            // cd zu einem zoxide-Treffer. Existiert der Pfad nicht mehr,
            // liefert der Reload einen sauberen Fehler — wir müssen hier
            // nichts prüfen.
            state.navigate(path, NavigationKind::Push)
        }
        Action::JumpTo { path, is_dir } => {
            if is_dir {
                state.navigate(path, NavigationKind::Push)
            } else {
                // Datei öffnen + in ihrem Ordner das Eltern-Verzeichnis
                // laden und die Datei selektieren. Das ist das yazi-
                // Verhalten bei fzf-Treffern.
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

/// Statuszeile nach Selektionsänderung: Anzahl plus Kontext.
fn status_selected(state: &AppState) -> Status {
    let n = state.selected.len();
    match n {
        0 => Status::Info("Selection cleared".into()),
        1 => Status::Info("1 selected".into()),
        _ => Status::Info(format!("{n} selected")),
    }
}

/// Smart-Case-Matching wie yazi: solange der Query nur Kleinbuchstaben
/// enthält, ist die Suche case-insensitiv; sonst case-sensitive.
fn matches(haystack: &str, needle: &str) -> bool {
    if needle.chars().all(|c| !c.is_uppercase()) {
        haystack.to_lowercase().contains(&needle.to_lowercase())
    } else {
        haystack.contains(needle)
    }
}

/// Sucht ab Sichtposition `from_index` den nächsten sichtbaren Treffer für
/// `query`. Bei aktivem Filter springt Find nur innerhalb des Sichtbaren
/// (Yazi-Parität). Zirkulär: geht einmal durch alle sichtbaren Einträge.
/// Rückgabewert ist eine Sichtposition, kein `entries`-Index.
fn find_match(state: &AppState, query: &str, from: usize, previous: bool) -> Option<usize> {
    let total = state.visible_len();
    if total == 0 {
        return None;
    }
    // Start eine Position neben dem Cursor (sonst bliebe „n“ auf demselben).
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

/// Verarbeitet ein Worker-Ergebnis. Liefert ggf. Folgeeffekte.
pub fn apply_event(state: &mut AppState, event: CoreEvent) -> Vec<Effect> {
    match event {
        CoreEvent::DirectoryLoaded { path, entries } => {
            let previous = state.current().map(|entry| entry.name.clone());
            let pending = state.pending.take();
            let matched = pending.as_ref().is_some_and(|pending| pending.path == path);
            // Explizites Cursorziel (z. B. betretener Ordner für Back/Leave)
            // hat Vorrang vor dem letzten Eintragsnamen.
            let wanted = pending.as_ref().and_then(|pending| match &pending.reason {
                NavigationReason::Select(name) if pending.path == path => Some(name.clone()),
                _ => None,
            });

            let old_cursor = state.cursor;
            state.cwd = path;
            state.entries = entries;
            // Reload/Wechsel: Filter und persistente Selektion sind an das
            // bisherige Listing gebunden — werden zurückgesetzt
            // (Yazi-Parität), dann neu berechnet.
            state.filter_query = None;
            state.selected.clear();
            state.recompute_visible();
            state.cursor = wanted
                .as_ref()
                .and_then(|name| {
                    // Zuordnung im sichtbaren Raum: Position in
                    // `visible_indices`, nicht in `entries`.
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
                // Name weg (gelöscht/umbenannt): alte Position halten statt
                // nach vorn zu springen; clamp passiert unten.
                .unwrap_or(old_cursor);
            state.cursor = state.cursor.min(state.visible_len().saturating_sub(1));
            state.loading = false;
            state.status = Status::Info(format!("{} entries", state.entries.len()));
            // zoxide lernt aktives Verzeichnis. Der Aufrufer (UI) speist
            // `ZoxideTrack` in eine Background-Task — nicht blockierend.
            let track_effect = Effect::ZoxideTrack {
                path: state.cwd.clone(),
            };

            if matched && let Some(pending) = pending {
                state.commit_history(&state.cwd.clone(), pending.kind);
            }
            // Erfolgreicher Directory-Load: Verzeichnis in zoxide eintragen.
            // Die UI fängt `ZoxideTrack` ab und startet die Add-Anfrage auf
            // einer Background-Lane. Bei Fehlern (zoxide nicht im $PATH o. ä.)
            // bleibt das unbemerkbar für den Flow.
            vec![track_effect]
        }
        CoreEvent::DirectoryFailed { path, message } => {
            state.loading = false;
            state.pending = None;
            state.status = Status::Error(format!("{}: {message}", path.display()));
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::EntryKind;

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
    fn tab_rename_sets_custom_title() {
        let mut state = AppState::new(PathBuf::from("/work"));
        // Automatischer Titel aus cwd.
        assert_eq!(state.tabs[0].title(), "work");
        let effects = reduce(&mut state, Action::TabRenameCommit("  build  ".into()));
        assert_eq!(state.tabs[0].name.as_deref(), Some("build"));
        assert_eq!(state.tabs[0].title(), "build");
        assert_eq!(effects, vec![Effect::RefreshList]);
    }

    #[test]
    fn tab_rename_empty_resets_to_cwd_title() {
        let mut state = AppState::new(PathBuf::from("/work"));
        reduce(&mut state, Action::TabRenameCommit("build".into()));
        assert_eq!(state.tabs[0].title(), "build");
        // Leerer/ge-Whitespace Input = Custom-Name loeschen.
        reduce(&mut state, Action::TabRenameCommit("   ".into()));
        assert_eq!(state.tabs[0].name, None);
        assert_eq!(state.tabs[0].title(), "work");
    }

    #[test]
    fn tab_rename_is_per_tab_not_global() {
        let mut state = AppState::new(PathBuf::from("/a"));
        reduce(&mut state, Action::TabNew); // jetzt 2 Tabs, aktiv = 1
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
        // --interactive öffnet den Prompt.
        assert_eq!(
            map_action("tab_rename", &arg("--interactive"), cwd, None),
            Some(A::TabRenamePrompt)
        );
        // Direktes Setzen ohne --interactive.
        assert_eq!(
            map_action("tab_rename", &arg("work"), cwd, None),
            Some(A::TabRenameCommit("work".into()))
        );
    }

    #[test]
    fn actions_from_binding_w_key_end_to_end() {
        // End-to-End: Binding wie in data/keymap-default.toml für `w`.
        // Wenn das hier [] liefert, ist `actions_from_binding` kaputt.
        let binding = yzg_config::Binding {
            chord: vec![],
            actions: vec![yzg_config::Action {
                name: "tasks:show".to_string(),
                args: vec![],
                raw: "tasks:show".to_string(),
            }],
            desc: None,
            source: yzg_config::BindingSource::Preset,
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
        // Default ohne --via ist fd (Yazi-Verhalten).
        assert_eq!(
            map_action("search", &[], cwd, None),
            Some(Action::SearchPrompt { by_content: false })
        );
        // Unbekannte Engine → None (nicht Panic).
        assert_eq!(map_action("search", &arg("--via=locate"), cwd, None), None);
    }

    #[test]
    fn map_action_tasks_show_variants() {
        use crate::action::map_action;
        let cwd = Path::new("/x");
        // Aktuelle yazi-Syntax.
        assert_eq!(
            map_action("tasks:show", &[], cwd, None),
            Some(Action::TasksShow)
        );
        // Ältere Syntax mit show --tasks.
        let arg = |s: &str| vec![s.to_string()];
        assert_eq!(
            map_action("show", &arg("--tasks"), cwd, None),
            Some(Action::TasksShow)
        );
        // Preset-Alternativen.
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
        // Vor dem Load bleibt die Position unverändert.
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

        // l: in "sub" wechseln (Cursor stand zuvor auf "aaa" – irrelevant).
        state.select(1);
        reduce(&mut state, Action::Enter);
        loaded(&mut state, "/work/sub", vec![entry("inner", false)]);
        // Cursor innerhalb von sub bewegen, um sicherzustellen, dass beim
        // Zurückgehen nicht dieser Name ("inner") gesucht wird.
        state.select(0);

        // h: zurück nach /work → "sub" muss markiert sein, nicht "aaa"/"inner".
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

        // Über Jump in sub navigieren (statt Enter) — Cursor in /work stand
        // dabei NICHT auf "sub".
        reduce(&mut state, Action::Jump(PathBuf::from("/work/sub")));
        loaded(&mut state, "/work/sub", vec![entry("inner", false)]);
        state.select(0);

        // H (Back) → /work: "sub" soll gewählt sein, nicht der letzte
        // Cursor-Eintrag "inner" (existiert hier ohnehin nicht) oder 0.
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

    // --- Find-/FindArrow-Tests ------------------------------------------------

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
        // Find-State ist gespeichert.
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
        // "a" liegt vor Cursor; ohne Wrap gäbe es keinen Treffer.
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
        // Nur Kleinbuchstaben = insensitive: "cargo" matcht "Cargo.lock".
        // Mit Großbuchstaben sensibel: "Cargo" matcht nicht "cargo.lock".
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
        // Smart-case off (kein Großbuchstabe) → insensitive → erstes Match.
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
        // Wraps zu aa.txt zurück.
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
        assert_eq!(state.cursor, 0); // unverändert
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

    // --- Filter-Tests --------------------------------------------------------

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
        // Gesamtzahl bleibt in `entries`.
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
        // Sichtbar: apple, cherry. Cherry ist Index 1 im Sichtbaren.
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
        state.select(3); // avocado.txt — wird rausgefiltert.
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
        // Filter löschen → volle Liste, Cursor ist noch auf banana.txt
        // (das in der sichtbaren Sicht jetzt an Index 1 steht).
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
        // Lowercase-Query = case-insensitiv.
        reduce(
            &mut state,
            Action::Filter {
                query: Some("readme".into()),
            },
        );
        assert_eq!(state.visible_len(), 3);
        // Mit Großbuchstaben = case-sensitiv.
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
        // Cursor auf Index 0, v + jj → Visual 0..2 (aa, ab, ac).
        state.select(0);
        reduce(&mut state, Action::VisualToggle);
        state.select(2);
        // Filtere alles außer den drei a-Dateien weg.
        reduce(
            &mut state,
            Action::Filter {
                query: Some("a".into()),
            },
        );
        assert_eq!(state.visible_len(), 3);
        assert!(state.visual_active());
        // Selection 0..=2 im Sichtbaren.
        let paths = state.focused_paths();
        assert_eq!(paths.len(), 3);
        assert!(paths.iter().all(|p| p.to_string_lossy().contains("/a")));
    }

    #[test]
    fn filter_reset_on_reload() {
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
        loaded(
            &mut state,
            "/other",
            vec![entry("x.txt", false), entry("y.txt", false)],
        );
        // Filter ist nach Verzeichniswechsel zurückgesetzt.
        assert!(state.filter_query.is_none());
        assert_eq!(state.visible_len(), 2);
    }

    #[test]
    fn esc_clears_active_filter_and_emits_refresh() {
        // Yazi-Parität: Esc im Normalmodus löscht einen aktiven Filter.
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
        // Cursor war auf cherry (Index 2) — wurde durch Filter auf
        // banana.txt geklemmt. Nach Esc muss die volle Liste zurück sein.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.filter_query.is_none());
        assert_eq!(state.visible_len(), 3);
        assert_eq!(
            effects,
            vec![Effect::RefreshList],
            "Filter-Löschen muss einen Refresh-Effect für die UI emittieren"
        );
    }

    #[test]
    fn esc_prefers_visual_exit_over_filter_clear() {
        // Ist Visual Mode aktiv UND ein Filter gesetzt, gewinnt Visual Exit —
        // das Filter-Clearen braucht dann ein weiteres Esc.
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
        // Erste Esc: Visual beenden, Filter bleibt.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(!state.visual_active());
        assert!(
            state.filter_query.is_some(),
            "Filter darf von Esc nur gelöscht werden, wenn kein Visual aktiv war"
        );
        assert!(
            effects.is_empty(),
            "Visual-Exit emittiert keinen RefreshList"
        );
        // Zweite Esc: jetzt Filter löschen.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.filter_query.is_none());
        assert_eq!(
            effects,
            vec![Effect::RefreshList],
            "Filter-Löschen emittiert RefreshList"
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
        assert!(effects.is_empty(), "Untätiges Esc darf nichts emittieren");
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
        // Erste Space auf a.txt → einfügen.
        reduce(&mut state, Action::ToggleSelection);
        assert_eq!(state.selected.len(), 1);
        assert!(state.selected.contains(&0));
        // Zweite Space auf a.txt → wieder raus.
        reduce(&mut state, Action::ToggleSelection);
        assert!(state.selected.is_empty());
    }

    #[test]
    fn space_toggles_then_moves_next_via_binding() {
        // Yazi-Binding: `[ "toggle", "arrow 1" ]` — aus actions_from_binding
        // kommen zwei Actions nacheinander.
        let cwd = Path::new("/work");
        let binding = yzg_config::Binding {
            chord: Vec::new(),
            actions: vec![
                yzg_config::Action {
                    name: "toggle".into(),
                    args: Vec::new(),
                    raw: "toggle".into(),
                },
                yzg_config::Action {
                    name: "arrow".into(),
                    args: vec!["1".into()],
                    raw: "arrow 1".into(),
                },
            ],
            desc: None,
            source: yzg_config::BindingSource::Preset,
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
        // a.txt selektiert, Cursor auf b.txt.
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
        // Filter "a" matcht alpha, beta, gamma — alle drei sichtbar.
        assert_eq!(state.visible_len(), 3);
        reduce(&mut state, Action::SelectAll);
        assert_eq!(state.selected.len(), 3);
        // Nochmal mit echtem Filter-Eingrenzung:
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
        assert!(
            state.selected.contains(&2),
            "nur gamma sollte selektiert sein"
        );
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
        state.selected.insert(0); // a selektiert
        reduce(&mut state, Action::InvertSelection);
        // a jetzt raus, b+c rein.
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
        // Cursor auf 1 (ab), Visual Toggle, Cursor auf 2 (ac).
        state.select(1);
        reduce(&mut state, Action::VisualToggle);
        state.select(2);
        reduce(&mut state, Action::CommitVisual);
        // Visual-Mode aus; ab+ac selektiert.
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
        // Persistent: a+d selektiert. Dann Visual aktiv 1..2 (b+c).
        state.selected.insert(0);
        state.selected.insert(3);
        state.select(1);
        reduce(&mut state, Action::VisualToggle);
        state.select(2);
        // Yank/Remove: persistente Selektion gewinnt.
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
        // Cursor auf `b` (Datei) → CURRENT = b. Kein Mark → SELECTED = Cursor.
        state.select(1);
        let effects = reduce(&mut state, Action::Shell { command: "kitty".into() });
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
        // Marks a+b, Cursor auf dem Verzeichnis `sub` → CURRENT bleibt leer.
        state.selected.insert(0);
        state.selected.insert(1);
        state.select(2);
        let effects = reduce(&mut state, Action::Shell { command: "ls".into() });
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
        // Erste Esc: Selektion löschen (Filter bleibt!).
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.selected.is_empty());
        assert!(
            state.filter_query.is_some(),
            "Filter darf erste Esc überleben"
        );
        assert_eq!(effects.len(), 1, "Refresh wegen Selection-Change");
        // Zweite Esc: Filter löschen.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(state.filter_query.is_none());
        assert_eq!(effects.len(), 1);
        // Dritte Esc: nichts mehr da.
        let effects = reduce(&mut state, Action::ExitVisual);
        assert!(effects.is_empty());
    }

    #[test]
    fn selection_survives_filter_change() {
        // Yazi-Parität: Filter ändern löscht die persistente Selektion
        // NICHT — nur Reload/Verzeichniswechsel tut das.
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
        // Apple unsichtbar, aber noch selected.
        assert_eq!(state.visible_len(), 1);
        assert!(state.selected.contains(&0));
        // Filtern lösen → apple bleibt selektiert.
        reduce(&mut state, Action::Filter { query: None });
        assert!(state.selected.contains(&0));
    }

    // --- OpenInteractive (Öffnen mit …) -------------------------------------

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
            "Datei: OpenInteractive-Effect mit Cursor-Pfad"
        );
    }

    #[test]
    fn open_interactive_rejects_folder() {
        // Yazi-Parität: `O` auf einen Ordner ist eine nutzerlesbare
        // Hinweis-Meldung, keine Aktion.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(
            &mut state,
            "/work",
            vec![entry("readme.txt", false), entry("subdir", true)],
        );
        state.select(1); // subdir
        let effects = reduce(&mut state, Action::OpenInteractive);
        assert!(effects.is_empty(), "Ordner dürfen keinen Effect emittieren");
        assert!(
            matches!(&state.status, Status::Info(s) if s.contains("folders")),
            "Status sollte auf Enter hinweisen; war: {:?}",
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
            "Status sollte leere Liste melden; war: {:?}",
            state.status
        );
    }

    #[test]
    fn open_interactive_works_in_filtered_view() {
        // Cursor zeigt im Filterraum auf den sichtbaren Eintrag, nicht auf
        // den entries-Index. `O` muss den richtigen Pfad liefern.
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
            "Gefilterte Sicht: Cursor muss den sichtbaren Pfad liefern"
        );
    }

    #[test]
    fn cursor_keeps_position_when_current_entry_is_gone() {
        // Typischer Reload nach Löschen: markierte Datei ist verschwunden.
        // Erwartung: Cursor bleibt auf der Position, springt nicht nach 0.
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
        // "c" wurde gelöscht → Liste ohne c.
        loaded(
            &mut state,
            "/work",
            vec![entry("a", false), entry("b", false), entry("d", false)],
        );
        assert_eq!(state.cursor, 2);
        assert_eq!(state.current().unwrap().name, "d");

        // Letztes Element gelöscht → auf neues letztes Element geklemmt.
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
        // Yazi-Parität: Enter auf einem Archiv (Open-Table → extract)
        // entpackt statt „mit App öffnen“.
        let mut state = AppState::new(PathBuf::from("/work"));
        loaded(&mut state, "/work", vec![entry("a.zip", false), entry("b.md", false)]);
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
        loaded(&mut state, "/work", vec![entry("a.txt", false), entry("dir", true)]);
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
        // Marks (<space>) vor Visual — wie Compress/Remove.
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
                paths: vec![
                    PathBuf::from("/work/a"),
                    PathBuf::from("/work/c")
                ]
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
        loaded(&mut state, "/work", vec![entry("a.txt", false), entry("b.txt", false)]);
        state.select(0);
        assert_eq!(
            reduce(&mut state, Action::Compress { archive: "out.zip".into() }),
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
            reduce(&mut state, Action::Compress { archive: "/tmp/out.zip".into() }),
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
        // Keine Einträge → focused_paths leer → kein Effect.
        assert_eq!(
            reduce(&mut state, Action::Compress { archive: "out.zip".into() }),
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
        // `z`/`plugin fzf`: Reducer mapped auf `JumpPrompt` — die UI baut
        // den Dialog und pflegt den Walker.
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
        // UI-Fall: der Reducer emittiert den Trigger, die UI präsentiert dann
        // den eigentlichen Prompt mit Live-Query.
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
        // Verzeichnis-Treffer: wir landen direkt im Ordner (yazi-Parität
        // mit fzf: cd bei Dir).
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
        // Datei-Treffer: wir landen im Eltern-Verzeichnis und selektieren
        // die Datei (yazi-Pattern: user drückt Enter zum tatsächlichen
        // Öffnen). Kein sofortiges Effect::Open.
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
        // Pending-Reason muss „Select(note.md)" sein.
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
        // Jede erfolgreiche Navigation soll zoxide die neue cwd mitteilen.
        // UI fängt den Effect ab und speist ihn in eine Background-Lane.
        let mut state = AppState::new(PathBuf::from("/work"));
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
}
