# Yazi GTK – Architektur- und Umsetzungsplan

**Stand:** 2026-11-05  
**Arbeitstitel:** Yazi GTK (`yzg`)  
**Bezug:** Yazi 26.9.1 (Terminal-Dateimanager, MIT-Lizenz)  
**Status:** M1 – erste vertikale Scheibe implementiert (Workspace, Kern-Crates, GTK-Fenster); Rest von M1 in Arbeit.

---

## 0. Kurzfassung

Ziel ist ein **nativer GTK4-/libadwaita-Dateimanager**, der den funktionalen
Leistungsumfang von Yazi abbildet – ohne Terminal-Abhängigkeiten und ohne die
TUI in ein GTK-Fenster zu malen.

**Technologie-Stack (entschieden)**

| Baustein | Entscheidung |
|---|---|
| Sprache | Rust (Edition 2024) |
| UI | GTK 4 (gtk4-rs 0.11) + libadwaita |
| Async/IO | Tokio, `async-channel`, `glib::MainContext` |
| Konfiguration | `serde` + `toml` + `toml_edit` (kommentarerhaltend) |
| Plugins | `mlua` (Lua 5.5, wie Yazi) |
| Suche | `fd`, `rg`, `rga` als Subprozesse, interner Fallback |
| Preview | GtkSourceView 5, `GdkTexture`/`GdkPixbuf`, `resvg`, pdfium, GStreamer, libarchive |
| CLI | `clap` |
| Logging | `tracing` |
| Paketierung | Arch-PKGBUILD, Flatpak, `.deb` (später) |

**Grundsatzentscheidungen**

1. **Neue Codebasis statt TUI-Fork.** Yazi-Core, Plugin-System und Config
   sind eng an Ratatui, `yazi-tui` und `yazi-widgets` gekoppelt. Ein Fork würde
   Terminal-UI-Zustände und globale TUI-Initialisierung in die GTK-App ziehen.
   Einzelne Yazi-Crates (`yazi-fs`, `yazi-vfs`, `yazi-dds`) werden in einem
   Spike geprüft, sind aber keine Voraussetzung.
2. **Yazi-Kompatibilität bei Daten, nicht bei Interna.** Default-Keymap,
   Default-Theme, Icon-Regeln, Opener-Regeln und `yazi.toml`-Semantik werden
   weitgehend übernommen (MIT, mit Attribution). Die Laufzeit-Architektur ist
   eigenständig.
3. **Parität in Stufen.** Zuerst ein täglich nutzbarer lokaler Dateimanager
   (M1), dann Yazi-Kernparität inkl. Suche, VFS, Plugins und DDS (M2), danach
   Ökosystem und Politur (M3/M4). „Gleicher Leistungsumfang“ wird über eine
   messbare Parity-Matrix und einen automatisierten Parity-Harness geprüft.
4. **Native GTK-Erfahrung.** Tabs, Breadcrumb, Kontextmenüs, Command Palette,
   Drag & Drop, System-Clipboard und Barrierefreiheit sind keine nachgebauten
   Terminal-Komponenten, sondern echte GTK-Widgets.

---

## 1. Was bedeutet „gleicher Leistungsumfang“?

Yazi ist über Jahre gewachsen. Eine 1:1-Neuimplementierung „an einem Wochenende“
ist nicht realistisch. Deshalb wird Parität messbar definiert:

### 1.1 Paritätsstufen

| Stufe | Bedeutung | Beispiele |
|---|---|---|
| **P0 – Kern** | Täglicher lokaler Dateimanager, der Yazi im Alltag ersetzt | Navigation, Auswahl, Kopieren/Ausschneiden/Einfügen, Papierkorb, Umbenennen, Tabs, Vorschau, Sortieren, Filtern, Suchen, Tasks |
| **P1 – Profi** | Yazi-typische Profi-Funktionen | Bulk-Rename, Archive, Shell, Opener-Regeln, Theme/Flavors, Session-Restore, DDS, VFS, Git, Mounts |
| **P2 – Ökosystem** | Erweiterbarkeit und Integration | Lua-Plugins, Paketmanager, eigene Previewer, UI-Erweiterungen, Dateiauswahl-Portal, rclone |
| **P3 – Terminal-spezifisch** | Wird durch native GTK-Pendants ersetzt, nicht nachgebaut | Kitty/Sixel/Überzug-Bildprotokolle, OSC 52, CSI u, Terminal-DnD, `suspend` |

### 1.2 Terminal-Features und ihre GTK-Entsprechung

| Yazi/Terminal | GTK4-Umsetzung |
|---|---|
| Kitty/Sixel/iTerm/Überzug/Chafa-Bildprotokolle | `GdkTexture` + `GtkPicture`; keine Protokollerkennung nötig |
| Terminal-Clipboard (OSC 52, `xclip`, `wl-copy`) | GDK-Clipboard mit `text/uri-list` und GNOME-Copied-Files |
| Terminal-Drag-and-Drop-Protokoll | natives GDK-DnD (`GtkDragSource`/`GtkDropTarget`) |
| CSI-u-/Terminal-Tastaturprotokoll | GDK-Tastaturereignisse; volle Modifier-Unterstützung |
| `suspend` (Job-Control) | nicht anwendbar; externes Terminal oder eingebettetes VTE (optional) |
| Terminal-Theme (ANSI-Farben, Blink, Reverse) | GTK-CSS, Adwaita-Farben, Fokus-/Auswahlzustände |
| Ratatui-Widgets | `GtkListView`, `AdwTabView`, `GtkPopover`, `AdwDialog`, `AdwToast` |
| Yazi-UI-Plugins (zeichnen in Ratatui-Buffer) | deklarative GTK-UI-API; keine 1:1-Kompatibilität |
| `shell --block` im Terminal | externes Terminal oder optionales VTE-Widget |
| `--cwd-file`, `--chooser-file` | weiterhin unterstützt, zusätzlich GApplication-Integration |

### 1.3 Bewusste Nicht-Ziele (zunächst)

- Kein Nachbau der Terminal-UI oder der Bildprotokolle.
- Keine vollständige 1:1-Kompatibilität für Yazi-UI-Plugins, die den
  gesamten Ratatui-Buffer neu zeichnen. Diese erhalten eine neue,
  deklarative GTK-API; funktionale Plugins und Previewer werden weitgehend
  kompatibel gehalten.
- Kein Windows-/macOS-Support in M1. Die Architektur bleibt portabel, Linux
  (Wayland/X11) ist die primäre Zielplattform.
- Keine Cloud-Synchronisation, kein Secure-Erase, keine eigene
  Dateisystem-Implementierung.
- Kein Ersatz für `file(1)`, `fd`, `rg` oder `7z` – diese werden als optionale
  externe Werkzeuge für Shell-/Such-/Archiv-Tasks genutzt, mit klaren
  Fallbacks. Die Preview-Backends selbst sind nativ (GtkSourceView,
  `GdkTexture`, pdfium, libarchive, GStreamer).

---

## 2. Technologieentscheidung

### 2.1 Warum Rust?

- Yazi-Performance entsteht durch asynchrone I/O, Worker-Pools und
  Preloading. Rust + Tokio bildet das direkt ab.
- `mlua` ermöglicht eine große Schnittmenge mit dem Yazi-Plugin-Ökosystem.
- Native Integration in gtk4-rs, GIO/GVfs, GSettings und Flatpak.
- Gute Paketierbarkeit als einzelnes Binary; keine Runtime-Abhängigkeit.

**Alternativen**

| Option | Vorteil | Nachteil |
|---|---|---|
| Python + PyGObject | schneller Prototyp, weniger Boilerplate | GIL/Async, Performance, Plugin-/Threading-Komplexität, Packaging |
| Vala | native GTK-Integration, C-Ebene | kleineres Ökosystem, weniger Bibliotheken für Async/Plugins |
| C++ + gtkmm | volle Kontrolle | hoher Aufwand, schwächere Speichersicherheit |
| Yazi-Fork mit GTK-Frontend | maximale Logik-Parität | enge Kopplung an Ratatui/TUI, schwierige Upstream-Pflege |

### 2.2 Warum GTK4 + libadwaita?

- Native GNOME-Optik und -Bedienung, gute Wayland-Unterstützung.
- `GtkListView` virtualisiert große Listen.
- `AdwTabView`, `AdwDialog`, `AdwToast`, `AdwToolbarView` liefern moderne
  Komponenten ohne Eigenbau.
- Barrierefreiheit, High-Contrast und adaptive Layouts sind Teil des Toolkits.
- GtkSourceView 5 für Code-Preview und Syntax-Highlighting.

**Mindestversionen**

- GTK **4.14+** (GNOME 46 / Ubuntu 24.04)
- libadwaita **1.5+**; neuere Widgets werden per Feature-Erkennung genutzt
- Rust **1.92+** (MSRV; von gtk4-rs 0.11 vorausgesetzt), entwickelt mit
  stabilem Toolchain
- Linux: Wayland und X11

### 2.3 Wiederverwendung von Yazi-Code?

**Nicht empfohlen für den Kern:**

- `yazi-core` hängt an `yazi-tui`, `yazi-widgets`, Ratatui und globalen
  TUI-Zuständen.
- `yazi-plugin` hängt an `yazi-core`, `yazi-widgets` und Ratatui; die
  Plugin-API zeichnet in Terminal-Buffer.
- `yazi-config` zieht `yazi-term`, `yazi-tty` und `yazi-widgets` mit.

**Prüfensworth im M0-Spike:**

- `yazi-fs` (Metadaten, Sortierung, Copy/Remove/Trash, Scanner)
- `yazi-vfs` (Local/SFTP, URL-Typen)
- `yazi-dds` (Pub/Sub, Instanz-Kommunikation)
- `yazi-shared` (Event-/URL-Typen)

Wenn diese Crates sauber als Bibliotheken nutzbar sind, können sie hinter
unseren Ports (`yzg-fs`, `yzg-vfs`, `yzg-dds`) eingesetzt werden. Die
Öffentlichkeit unserer API bleibt davon unabhängig.

**Sicher übernehmen (MIT):**

- Default-Keymap, Default-Theme, Icon-Regeln, Opener-/Previewer-Regeln
- `package.toml`-Format für den Plugin-/Flavor-Paketmanager
- Konfigurationssemantik (`prepend_*`, `append_*`, `for = "linux"`, …)

---

## 3. Architektur

### 3.1 Schichtenmodell

```
┌──────────────────────────────────────────────────────────────┐
│ yzg-ui (GTK4/libadwaita)                                     │
│ Widgets, ViewModels, Keymap-Controller, Dialoge, CSS         │
├──────────────────────────────────────────────────────────────┤
│ yzg-core (reines Rust, kein GTK)                             │
│ AppState, Actions, Reducer, Tabs, Selection, Yank, History   │
│ Sort/Filter/Find/Search-State, Task-View, Keymap-Modell      │
├──────────────────────────────────────────────────────────────┤
│ Services                                                     │
│ yzg-scheduler · yzg-preview · yzg-search · yzg-plugin        │
│ yzg-config · yzg-dds                                         │
├──────────────────────────────────────────────────────────────┤
│ Infrastruktur                                               │
│ yzg-fs · yzg-vfs · GIO/GVfs · SFTP · OS-Integration          │
└──────────────────────────────────────────────────────────────┘
```

**Regel:** `yzg-core` und alle Service-Crates kennen kein GTK. Die UI ist eine
Projektion des Zustands und sendet ausschließlich `Action`s. Dadurch ist die
Kernlogik ohne Display testbar.

### 3.2 Workspace-Struktur

```
yazi-gtk/
├── Cargo.toml                 # Workspace
├── crates/
│   ├── yzg-core/              # Zustand, Actions, Reducer, Keymap-Modell
│   ├── yzg-fs/                # Dateisystem, Metadaten, MIME, Trash, Watcher
│   ├── yzg-vfs/               # VFS-Trait, Local, GIO, SFTP, rclone
│   ├── yzg-config/            # yazi.toml/keymap/theme/vfs + App-Config
│   ├── yzg-scheduler/         # Tasks, Prioritäten, Worker, Fortschritt
│   ├── yzg-preview/           # Provider-Registry, Cache, Preloader
│   ├── yzg-search/            # fd/rg/rga + interner Walker
│   ├── yzg-plugin/            # Lua-Host, API, Paketmanager
│   ├── yzg-dds/               # Pub/Sub, IPC, Persistenz
│   ├── yzg-cli/               # `yz`-Kommandozeile
│   └── yzg-ui/                # GTK-Widgets und ViewModels
├── src/main.rs                # GApplication, Wiring
├── data/                      # .desktop, Icons, Metainfo, CSS, GSchema
├── docs/                      # PLAN.md, REQUIREMENTS.md, ADRs
├── tests/                     # Integration, Fixtures, UI-Smoke-Tests
├── benches/                   # Criterion-Benchmarks
└── flatpak/                   # Flatpak-Manifest
```

### 3.3 Zustands- und Ereignismodell

**Empfehlung:** Der `AppState` lebt auf dem GTK-Hauptthread. Alle teuren
Operationen laufen in Worker-Threads. Das vermeidet Locks für UI-Zustand und
macht den Reducer deterministisch testbar.

```
GTK-Eingabe (Key/Click/DnD)
        │
        ▼
   Action (yzg-core)
        │
        ▼
  Reducer / AppController  ──►  AppState (Main Thread, günstig)
        │
        ├──► Scheduler-Job (Tokio-Worker) ──► Fortschritt/Ergebnis
        │                                          │
        └──► Preview-/Search-/Plugin-Job           │
                                                   ▼
                                          CoreEvent / UiEvent
                                                   │
                                                   ▼
                                       ViewModel / GTK-Update
```

- **Action**: Benutzerabsicht, z. B. `Navigate`, `ToggleSelection`, `Paste`,
  `Rename`, `SetSort`, `Open`, `Search`, `TabCreate`.
- **CoreEvent**: Ergebnis aus einem Worker, z. B. `DirectoryLoaded`,
  `PreviewReady`, `TaskProgress`, `SearchHit`, `ConfigReloaded`.
- **UiEvent**: UI-nahe Effekte, z. B. `Toast`, `DialogOpen`, `FocusPane`.
- Der Reducer führt keine blockierenden I/O aus. Er darf höchstens
  In-Memory-Daten umsortieren; bei großen Verzeichnissen wird das an einen
  Worker delegiert und das Ergebnis als Snapshot zurückgegeben.
- Kein `Arc<Mutex<AppState>>` im UI-Code. Ein Zustand, ein Besitzer.

### 3.4 Threading und Async

| Pool | Aufgabe | Default |
|---|---|---|
| Main | GTK, Reducer, ViewModels | 1 |
| File-Worker | Copy/Move/Delete/Trash/Extract | 4–8 |
| Listing-Worker | `read_dir`, Stat, MIME, Watcher | 2–4 |
| Preview-Worker | Decode, PDF, Archive, Video-Frame | 2–4 |
| Preload-Worker | nächste/vorherige Vorschauen | 2 |
| Search-Worker | fd/rg/rga + Parser | 1–2 |
| Plugin-Worker | Lua-Tasks, Custom Previewer | 2–4 |
| Process-Worker | Shell/Opener/Archive | 2 |

- Prioritäten: **User File Ops > Listing > sichtbare Preview > Suche >
  Preload > Hintergrund**. Priorität gilt innerhalb einer Lane.
- **Reservierte Lanes sind Pflicht** (ADR-0004): Ein geteilter Pool mit FIFO
  blockiert Dateioperationen unter Preview-Last bis zu 807 ms p99; mit Lanes
  bleiben es 8,3 ms.
- Jede Aufgabe hat ein `CancellationToken`. Hover-Wechsel, Tab-Wechsel,
  Verzeichniswechsel und Abbrechen im Task-Manager canceln die jeweiligen
  Jobs. Wartende Jobs werden sofort aus der Queue entfernt, nicht nur
  markiert.
- Laufende Arbeit prüft das Token zwischen **4–8-ms-Chunks**; monolithische
  Backend-Aufrufe brauchen Budgets vor dem Aufruf oder Prozessisolation.
- Pro Preview-Slot höchstens ein laufender und ein wartender Job; veraltete
  Anfragen werden gecancelt und über eine Generation verworfen.
- Fortschritte werden auf ~10 Hz gedrosselt, damit die UI nicht geflutet wird.
- Ergebnisse werden über `glib::MainContext::spawn_local` in die UI
  eingespielt.
- Keine blockierenden Dateisystemaufrufe auf dem Main-Thread.

### 3.5 Datenmodell (Auszug)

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
    visible: Vec<usize>,          // Indizes nach Filter/Sort
    cursor: usize,
    selection: IndexSet<Url>,     // tab-übergreifend innerhalb des Tabs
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
    meta: FileMeta,               // Größe, Zeiten, Rechte, UID/GID, Inode
    link_target: Option<PathBuf>,
    mime: OnceCell<Mime>,
    icon: IconRef,
    git: Option<GitStatus>,
}
```

`Url` ist ein eigener Typ (Scheme + Pfad), damit lokale Pfade, `sftp://`,
`smb://`, `trash://` und spätere VFS-Schemata einheitlich behandelt werden.
Dateinamen bleiben `OsString`; die Anzeige ist lossy, Operationen nie.

### 3.6 UI-Aufbau

```
┌──────────────────────────────────────────────────────────────────────────┐
│  [Tab 1 ×] [Tab 2 ×] [+]     ← → ↑    ~/Projekte/yazi-gtk     [🔍] [☰]  │
├───────────────────┬────────────────────────────────┬─────────────────────┤
│ ELTERNVERZEICHNIS │ AKTUELL                        │ VORSCHAU            │
│  ..               │  📁 src/                       │  <Code / Bild /     │
│  📁 docs/         │  📄 Cargo.toml                 │   PDF / Archiv /    │
│  📄 README.md     │  📄 README.md                  │   Ordner / Video>   │
│                   │  …                             │                     │
├───────────────────┴────────────────────────────────┴─────────────────────┤
│ NORMAL  3/42  ausgewählt 2  kopiert 1 │ ⠋ Kopieren 42 % 12,3 MB/s │ 644 │
└──────────────────────────────────────────────────────────────────────────┘
```

**Widget-Zuordnung**

| Bereich | GTK-Komponente |
|---|---|
| Fenster | `AdwApplicationWindow` + `AdwToolbarView` |
| Tabs | `AdwTabView` + `AdwTabBar` |
| Pfad/Breadcrumb | `GtkBreadcrumb`-artige `GtkBox` + `GtkEntry` (Ctrl+L) |
| Drei Panels | `GtkPaned` (horizontal), Ratio aus Config, Panels ausblendbar |
| Dateiliste | `GtkListView` + `Gio.ListStore` + `SignalListItemFactory` |
| Vorschau | `GtkStack` mit `GtkScrolledWindow`, `GtkSourceView`, `GtkPicture`, … |
| Statusleiste | `GtkBox` + `GtkLabel` + `GtkProgressBar` |
| Task-Manager | `AdwDialog` + `GtkColumnView` |
| Dialoge | `AdwDialog` / `AdwAlertDialog` |
| Benachrichtigungen | `AdwToastOverlay` + `GNotification` |
| Command Palette | `AdwDialog` + `GtkSearchEntry` + `GtkListView` |
| Which-Key | `GtkRevealer` (SlideUp) als Bottom-Overlay über der Statusleiste |
| Kontextmenü | `GtkPopoverMenu` / `GMenu` |
| Hilfe | `AdwShortcutsDialog` + durchsuchbare Aktionsliste |

**Responsives Verhalten**

- Ab einer konfigurierbaren Mindestbreite wird das Eltern-Panel ausgeblendet.
- Bei sehr schmalen Fenstern wird die Vorschau zum umschaltbaren Overlay.
- Die Statusleiste reduziert sich auf Position, Auswahl und Task-Fortschritt.
- Panels lassen sich per Tastatur und per Command Palette ein-/ausblenden.

### 3.7 Keymap-Engine

Yazi-Keymaps sind ein wichtiger Teil des Leistungsumfangs. Die Engine wird
daher eigenständig und vollständig umgesetzt:

- Parser für Yazi-Notation: `a`, `A`, `<C-a>`, `<S-Tab>`, `<Enter>`, `<F1>`,
  `<D-…>`, Sequenzen wie `[ "g", "g" ]` und `[ "c", "d" ]`.
- Kontexte: `mgr`, `tasks`, `spot`, `pick`, `input`, `confirm`, `cmp`, `help`.
- Aktionen mit Argumenten (`open --interactive`, `sort --by=size --reverse`,
  `search --via=rg --args='…'`).
- `prepend_keymap`, `append_keymap`, vollständiges Ersetzen, `noop`,
  `for = "linux" | "macos" | "windows" | "unix"`.
- Mehrfachbelegungen und Sequenzen; nach der ersten Taste klappt ein
  Which-Key-Menü am unteren Fensterrand mit den möglichen Fortsetzungen auf.
- Modale Eingabe: Normal/Insert/Visual im Input-Widget, inklusive
  Wortbewegungen, History-Recall, Undo/Redo und Completion.
- Der globale Keymap-Controller ist im Text-Input deaktiviert, außer für
  bewusst globale Shortcuts (Esc, Ctrl+…).
- Konfliktprüfung beim Laden der Config: doppelte Bindungen, unbekannte
  Aktionen und TUI-only-Aktionen werden gemeldet, nicht still ignoriert.
- Zusätzlich zur Yazi-Keymap gibt es eine GTK-übliche Bedienung:
  Kontextmenüs, Toolbar, Command Palette (`Ctrl+K`), Hilfe (`F1`/`?`).

### 3.8 Preview-Pipeline

```
Hover/Tab-Wechsel
   │
   ▼
PreviewController (debounce ~40 ms, Priorität)
   │  Provider-Auswahl nach URL/MIME
   ▼
Cache (Memory-LRU + Disk-Cache)
   │  Hit ──► sofort rendern
   ▼
Worker: Text/Code · Bild · SVG · PDF · Video-Frame · Archiv · JSON · Ordner
   │
   ▼
PreviewData (Text, Bild-Bytes, Seiten, Einträge, Fehler)
   │
   ▼
GTK-Widget im Preview-Stack; Cancel verhindert veraltete Ergebnisse
```

**Provider**

| Typ | Backend | Fallback |
|---|---|---|
| Text/Code | GtkSourceView 5, Spracherkennung | reiner Text |
| Bild | `GdkTexture`, darüber `GdkPixbuf` mit Zielgröße | Datei-Icon + Metadaten |
| SVG | `resvg` | Bild-Backend / Text |
| PDF | pdfium (BSD-3) über `PdfRenderer`-Port | externer `pdftoppm`-Prozess |
| Video | GStreamer (erster Frame, Dauer/Auflösung) | Datei-Icon |
| Audio | Metadaten, Cover | Datei-Icon |
| Archiv | System-libarchive, gestreamtes Listing | Binär-/Hex-Ansicht |
| JSON | `serde_json` pretty | `jq` falls verfügbar |
| Ordner | kompakte Liste/Grid | leerer Ordner |
| Binär | Hex-Dump | – |
| Remote | Download in Cache mit Größenlimit | „Remote-Vorschau deaktiviert“ |

**Regeln**

- Harte Limits für Dateigröße, Pixel, Archiv-Einträge und Zeit; konfigurierbar.
- Preload der nächsten/vorherigen N Dateien, niedrige Priorität, abbrechbar.
- Persistenter Thumbnail-Cache unter `$XDG_CACHE_HOME/yazi-gtk/`, LRU mit
  Quota (Default 1 GB), `yz cache clear`.
- Cache-Key: URL + mtime + Größe + relevante Config.
- Bilder werden auf Widget-Größe und Device-Scale herunterskaliert; Filter
  und Qualität wie in Yazi konfigurierbar.
- Fehler werden als freundlicher Zustand mit „Öffnen mit …“ angezeigt, nicht
  als leere Fläche.

### 3.9 Scheduler und Dateioperationen

- Job-Typen: `Copy`, `Move`, `Delete`, `Trash`, `Extract`, `Archive`,
  `Link`, `Hardlink`, `Preview`, `Preload`, `Search`, `Plugin`, `Process`.
- Jeder Job: ID, Priorität, Status, Fortschritt (Dateien/Bytes/Geschwindigkeit/
  ETA), aktueller Pfad, Fehlerprotokoll, Cancel-Token.
- Konflikte: Überspringen, Überschreiben, Umbenennen, „für alle anwenden“,
  Abbrechen. Kein stilles Überschreiben.
- Copy: `copy_file_range`/Reflink/`clonefile` wo verfügbar, sonst gepufferter
  Stream; Temp-Datei + atomisches Rename, um halbe Zieldateien zu vermeiden.
  Verhalten bei Abbruch ist konfigurierbar (Temp löschen oder behalten).
- Move: `rename` auf demselben Dateisystem, sonst Copy+Delete mit
  Fehlerbehandlung; keine Teillöschung bei Copy-Fehler.
- Delete: Freedesktop-Trash-Spezifikation über GIO/`trash`; permanentes
  Löschen nur nach Bestätigung.
- Metadaten: Rechte, Zeiten und (wo möglich) xattrs erhalten; Follow-/No-Follow-
  Semantik für Symlinks explizit.
- Task-Manager: laufend/wartend/fehlgeschlagen/abgeschlossen, Inspector mit
  Log, Abbrechen, erneut versuchen, abgeschlossene aufräumen.
- Beim Beenden: Warnung bei laufenden Tasks; warten/abbrechen/„Trotzdem
  beenden“ mit klarer Datenwarnung.

### 3.10 Konfiguration und Themes

**Config-Verzeichnis**

- Primär: `$XDG_CONFIG_HOME/yazi-gtk/`
- Kompatibilitätsmodus: liest zusätzlich `yazi.toml`, `keymap.toml`,
  `theme.toml`, `vfs.toml` und `init.lua` aus `$XDG_CONFIG_HOME/yazi/`.
- `YAZI_CONFIG_HOME` wird respektiert.
- App-spezifische Optionen liegen in `yazi-gtk.toml` (z. B. `[gtk]`,
  `[window]`, `[cache]`), damit die Yazi-Configs unverändert bleiben.
- Beim ersten Start: Import-Assistent mit Vorschau der übernommenen
  Keybindings/Öffnungsregeln.

**Semantik**

- `prepend_*` / `append_*` / vollständiges Ersetzen wie bei Yazi.
- Per-OS-Regeln (`for`), Platzhalter in Openers (`%s`, `%S`, `%d`, `%h`,
  `%sN`, `%%`), `block`, `orphan`, `desc`.
- Hot-Reload für Keymap, Theme und Preview-Regeln; ungültige Configs werden
  mit Zeilen-/Spaltenfehler gemeldet, die letzte gültige Config bleibt aktiv.
- Unbekannte oder TUI-only Felder erzeugen Warnungen im Diagnostics-Dialog,
  keinen Crash.

**Theme/Flavors**

- `theme.toml` und `flavor.toml` werden in GTK-CSS-Variablen übersetzt.
- `flavor.dark` / `flavor.light` werden unterstützt; System-Dark-Mode hat
  Vorrang, sofern konfiguriert.
- `tmtheme.xml` wird für GtkSourceView in ein Style-Scheme konvertiert;
  nicht abbildbare Terminal-Attribute (Blink, Reverse, Hidden) werden
  ignoriert oder auf GTK-Pendants abgebildet und dokumentiert.
- Icon-Regeln: GTK-Icon-Theme als Default, optional Nerd-Font-Glyphen wie in
  Yazi (mit Font-Erkennung), Emoji als dritte Option.
- Filetype-Regeln (MIME/URL/`is`) werden auf Listenzeilen und Icons angewandt.

**Keymap-Kompatibilität**

- Alle Yazi-Default-Aktionen werden implementiert oder in einer
  `unsupported.toml` mit Begründung geführt.
- TUI-only-Aktionen (`suspend`) werden zu `noop` mit Warnung.
- Der Parity-Harness lädt die Yazi-Default-Keymap und prüft jede Bindung.

### 3.11 Plugins

**Ziel:** Funktions-Plugins, Previewer und Preloader weitgehend
Yazi-kompatibel halten; UI-Plugins über eine neue, deklarative GTK-API
ermöglichen.

- Lua 5.5 über `mlua`, ein Runtime-Kontext pro Worker-Thread.
- `init.lua` wird beim Start ausgeführt.
- Plugin-Verzeichnisse: `plugins/<name>.yazi/main.lua`, `flavors/<name>.yazi/`.
- Funktions-Plugins: `entry(self, job)` mit Argumenten; sync/async wie bei
  Yazi, inkl. `@sync`-Annotation.
- Previewer: `peek(job)`/`seek(job)`; Ausgabe als **Display-Liste**
  (Textzeilen mit Styles) oder als Bild-/Dateiverweis, die die GTK-UI rendert.
  Damit funktionieren viele Yazi-Previewer ohne Ratatui.
- Preloader: `preload(job)` mit Cache-Ergebnissen.
- Neue native API (Vorschlag): deklarative Tabellen wie
  `ui.box`, `ui.label`, `ui.image`, `ui.list`, `ui.button`; die UI baut
  daraus echte GTK-Widgets. Kein Zugriff auf rohe GTK-Objekte aus Lua.
- API-Subset für `ya.*`: `emit`, `sync`, `dbg`, `err`, `notify`, `confirm`,
  `input`, `pick`, `readable_size`, `target_family`, `user_name`, `group_name`,
  `host_name`, `highlight`, Cache-/Preview-Helfer. Nicht unterstützte
  Funktionen liefern einen klaren Fehler.
- Fehlerisolation: Plugin-Fehler landen im Task-/Plugin-Log, crashen nicht
  die App; Timeouts und Abbruch sind möglich.
- Paketmanager `yz pkg`: `add`, `delete`, `list`, `install`, `upgrade` mit
  `package.toml`-Lock, Revision und Hash; kompatibel zum Yazi-Format.
- Sicherheit: Plugins laufen mit Benutzerrechten (wie bei Yazi). Dokumentation
  und Warnung beim Installieren; Flatpak grenzt zusätzlich ein.

### 3.12 VFS

- Trait `Vfs` mit async Methoden: `read_dir`, `metadata`, `read`, `write`,
  `copy`, `rename`, `remove`, `create_dir`, `symlink`, `read_link`,
  `set_permissions`, `watch`.
- Implementierungen:
  - `LocalVfs` (primär)
  - `GioVfs` für GVfs-Schemata (smb, ftp, webdav, mtp, …)
  - `SftpVfs` über `russh`/`russh-sftp` (Yazi-Parität)
  - `RcloneVfs` später über rclone-Subprozess (Cloud)
- `vfs.toml`-Format mit `[sftp.name]` wird gelesen; Credentials über
  SSH-Agent, Key-Datei oder Passwort-Prompt. Passwörter werden nicht geloggt;
  optionale Speicherung über libsecret.
- Remote-Operationen laufen als Tasks mit Fortschritt, Cancel, Retry und
  Offline-Fehlerzuständen. Preview lädt nur bei Bedarf und mit Limit.
- Mount-Manager: `GVolumeMonitor` + UDisks2 für Mount/Unmount/Eject,
  Seitenleiste „Orte“ und Statusanzeige.

### 3.13 DDS und CLI

- GApplication mit eindeutiger ID; CLI-Aufrufe öffnen Pfad/Tab in der
  laufenden Instanz (Single-Instance), optional neues Fenster.
- DDS-Server im App-Prozess (kein separater Daemon), Unix-Socket unter
  `$XDG_RUNTIME_DIR/yazi-gtk/`, Rechte `0600`.
- Nachrichten: JSON, versionierter Handshake, Publish/Subscribe,
  persistente `@`-Topics.
- Eingebaute Events: `cd`, `hover`, `rename`, `bulk-rename`, `@yank`, `move`,
  `trash`, `delete`, `theme`.
- CLI `yz`:
  - `yz [PATH]` öffnet die App
  - `yz pub <kind> …`, `yz pub-to <id> …`
  - `yz emit <action> …`, `yz emit-to <id> …`
  - `yz pkg add|delete|list|install|upgrade`
  - `yz cache clear|size`
  - `yz doctor` (Versionen, Backends, Config-Fehler)
  - `--cwd-file`, `--chooser-file`, `--client-id`, `--local-events`,
    `--remote-events`, `--new-window`, `--debug`
- `--chooser-file`/`--cwd-file` schreiben beim Beenden; zusätzlich gibt es
  einen Chooser-Modus für externe Programme.
- Persistenz: Session (Tabs, CWD, Cursor, Sortierung, ausgewählte Dateien)
  und Cross-Instance-Yank.

### 3.14 Dateiauswahl und Systemintegration

- `.desktop`-Datei, AppStream-Metainfo, Icons, MIME-Handler für
  `inode/directory` (optional als Standard-Dateimanager).
- „Öffnen mit“-Dialog über GAppInfo + Yazi-Opener-Regeln; „Immer öffnen mit“
  schreibt eine User-Regel.
- Kontextmenü im Dateimanager anderer Apps: „In Yazi GTK öffnen“.
- Langfristig: XDG-Desktop-Portal-Backend für `org.freedesktop.portal.FileChooser`
  (KANN, M3). Kurzfristig: `--chooser-file`-Modus.
- Git-Integration (SOLL, M2/M3): Statusmarker, Stage/Unstage, Diff-Preview
  über `git`-CLI; keine libgit2-Abhängigkeit nötig.
- Benachrichtigungen: In-App-Toast + optionale Desktop-Notification bei
  langen Tasks, wenn das Fenster nicht fokussiert ist.

---

## 4. Meilensteine

### M0 – Discovery & technischer Spike (ca. 1–2 Wochen)

**Ziel:** Risiken früh messen, Entscheidungen absichern.

**Fortschritt (2026-11-05):** Vier Spikes abgeschlossen.

- `GtkListView`: 500k Einträge laufen mit 60 fps, 227 ms bis First Paint und
  170 MiB RSS (Wayland, einfache Zeilen); 100k erreichen 123 ms und 124 MiB.
  Ergebnis: kein eigenes virtualisiertes Widget nötig, aber inkrementelles
  Listing ist Pflicht. Details:
  [`SPIKE-REPORT-listview.md`](./SPIKE-REPORT-listview.md).
- Keymap-Parser: alle 254 Yazi-Bindings (8 Kontexte, 35 Sequenzen) werden
  geparst; Merge-Regeln (`prepend`/`append`/`replace`, `noop`, `for`) sind
  gegen `yazi-config` v26.9.1 verifiziert. 289 Tastendrücke roundtrippen
  verlustfrei durch GDK-Keyvals, inkl. `ISO_Left_Tab` und Unicode. Laden
  kostet ~1 ms. Details:
  [`SPIKE-REPORT-keymap.md`](./SPIKE-REPORT-keymap.md).
- Preview-Backends: Text 1 MiB in 11 ms, JPEG 24 MP in 30 ms, PDF-Seite in
  8–13 ms, 20k-Archiv-Listing in 83 ms, erster Video-Frame in 58 ms. Kritisch
  sind 48-MP-PNG (1053 ms / 453 MiB) und 100-MiB-Text (849 ms / 359 MiB) –
  beide brauchen Worker, Budgets und Chunking. Poppler ist GPL und wird für
  die MIT-App durch pdfium ersetzt. Details:
  [`SPIKE-REPORT-preview.md`](./SPIKE-REPORT-preview.md),
  [ADR-0002](./adr/0002-preview-backends.md).
- Scheduler/Cancellation: Reservierte Lanes halten Dateioperationen unter
  Preview-Sturm bei 8,3 ms p99; ein geteilter FIFO-Pool bricht auf 807 ms ein.
  Abbruch mit 4-ms-Chunks liegt bei 3,3 ms p99, mit 64-ms-Chunks bei 44 ms.
  Wartende Jobs werden in ~2 µs aus der Queue entfernt. Details:
  [`SPIKE-REPORT-scheduler.md`](./SPIKE-REPORT-scheduler.md),
  [ADR-0004](./adr/0004-scheduler-cancellation.md).

- ~~Wireframes und UX-Flows (Hauptfenster, Dialoge, Task-Manager, Command
  Palette).~~ **abgeschlossen**; siehe [`WIREFRAMES.md`](./WIREFRAMES.md).
- ~~Spike: `GtkListView` mit 10k/100k/500k Einträgen.~~ **abgeschlossen**
- ~~Spike: GtkSourceView mit großen Dateien, Bild-Decode, PDF-Seite,
  Archiv-Liste, Video-Frame.~~ **abgeschlossen** (Werte und Lizenzbefund im
  Preview-Bericht; pdfium-Evaluierung vor M2)
- ~~Spike: Keymap-Parser inkl. Sequenzen, Which-Key, modale Eingabe.~~
  **abgeschlossen** (Parser + Which-Key-Daten + GDK-Keyval-Mapping; modale
  Eingabe folgt in M1)
- ~~Spike: Scheduler/Cancellation mit Copy/Preview.~~ **abgeschlossen**
  (Lanes, Prioritäten, Chunk-Abbruch; siehe Scheduler-Bericht und ADR-0004)
- ~~Entscheidung: Yazi-Crates wiederverwenden oder clean-room.~~
  **entschieden:** clean-room Ports, siehe [ADR-0003](./adr/0003-yazi-crates.md)
- ~~Entscheidung: Name, Lizenz, Mindest-GTK-Versionen, Config-Pfad.~~
  **entschieden** (ADR-0001); Arbeitstitel `yzg`, Markenprüfung vor M3 offen.
- **Exit:** Spike-Report mit Messwerten, aktualisierter Plan, klickbarer
  Prototyp (optional).

### M1 – MVP „Daily Driver“ (ca. 6–8 Wochen)

**Ziel:** Lokaler Dateimanager, der Yazi im Alltag ersetzt.

- Dreipanel-Layout, Tabs, Navigation, History, Breadcrumb, Hidden-Dateien.
- Auswahl, Visual Mode, Copy/Cut/Paste, Trash/Delete, Create, Rename.
- Task-Manager mit Fortschritt/Cancel.
- Preview: Text/Code, Bild, Ordner, JSON, Binär; PDF/Archiv als SOLL.
- Sortieren, Filtern, inkrementelles Finden.
- System-Clipboard, Drag & Drop, Kontextmenüs.
- Opener-Regeln + „Öffnen mit“.
- Config: `yazi.toml`/`keymap.toml`/`theme.toml` (Kernfelder), Hot-Reload.
- Statusleiste, Toasts, Hilfe, Command Palette.
- `yz`-Basis: App öffnen, `--cwd-file`, `--chooser-file`.
- **Exit:** Alle MUSS-Anforderungen aus `REQUIREMENTS.md` erfüllt; 50k-Dateien
  flüssig; keine Datenverlust-Bugs in Integrationstests; Paket für Arch
  installierbar.

**Fortschritt (2026-11-05):** Erste vertikale Scheibe steht.

- Cargo-Workspace mit `yzg-config`, `yzg-scheduler`, `yzg-core`, `yzg-fs`,
  `yzg-preview`, `yzg-ui` und Root-Binary `yzg`; Edition 2024, MSRV 1.92.
- Keymap-Parser aus dem Spike portiert (17 Tests), inklusive eingebetteter
  Yazi-Default-Keymap und Import aus `~/.config/yazi/keymap.toml`.
- Scheduler mit sechs Lanes, Prioritäten, FIFO und kooperativem Abbruch
  portiert (6 Integrationstests).
- GTK-Fenster: Miller Columns mit `GtkPaned` (Elternverzeichnis |
  aktuelles Verzeichnis | Preview), `GtkListView` mit `SingleSelection`,
  HeaderBar (Back/Forward/Reload/Hidden), Statusleiste und
  Keymap-Controller mit Sequenz-Timeout.
- Wiederverwendbares Bottom-Overlay (`GtkRevealer`) zeigt die
  Which-Key-Fortsetzungen als 460-px-Karte mit Taste + Beschreibung; es
  schließt bei exakter Bindung, `Esc` oder nach 3 s Timeout.
- Elternspalte lädt im Listing-Lane-Worker, hebt das aktuelle `cwd` hervor
  und springt per Klick in ein anderes Verzeichnis (Generationen/Cancel
  gegen veraltete Ergebnisse).
- Preview im Worker: Text (16 MiB), JSON (8 MiB, pretty), Verzeichnis
  (500 Einträge), Binär-Hexdump (4 KiB) und Bilder über GdkPixbuf
  (64 MiB Datei-, 2560-px-Kanten- und 40-MP-Pixelbudget).
- Datei öffnen über `Gio.AppInfo` in der Process-Lane; `y` legt den Pfad
  in die System-Zwischenablage.
- UI-Smoke-Test über `--smoke-ms`/`--smoke-keys` inklusive Which-Key-Status;
  CI-Grundgerüst mit Arch-Container, fmt, clippy, Tests und Xvfb-Smoke.
- **Animationen:** Der Verzeichniswechsel blendet die mittlere Spalte per
  Crossfade über (`GtkStack` mit zwei Listenflächen, 140 ms). Das respektiert
  `gtk-enable-animations` bzw. `prefers-reduced-motion`; Finder-Zoom bleibt
  wegen Snapshot-/Overlay-Aufwand und Konflikten mit inkrementellem Listing
  bewusst außen vor.
- **Sortieren:** `SortBy::Alphabetical|Extension|Modified|Size` + `SortOrder`
  im `AppState`; Yazis `,`-Sequenzen (`,m`, `,e`, `,s`, `,a`, `,M/E/S/A`)
  dispatchen `Action::SetSort`, Reload folgt unmittelbar.
- **Inkrementelles Listing:** `read_directory_incremental` streamt Batches à
  300 Einträge; die UI verarbeitet sie ohne Pfadfilter (alte Jobs sterben per
  Job-Cancellation beim Reload).
- **Dateioperationen (M1-Stand):** `y`/`x` (Copy/Cut), `p`/`P` (Paste),
  `r` (Rename) und `a` (Create) funktionieren e2e. Rename/Create gehen über
  modale `AdwDialog`-Prompts; FS-Ops laufen in der FileOps-Lane des Schedulers.
  Rename/Cut/Paste beenden mit automatischem Reload des cwd-Verzeichnisses.
- **„Öffnen mit …“ (`O` / `Shift+Enter`):** `open --interactive` öffnet ein
  modales Auswahlmenü aller Apps, die GIO für den MIME-Typ registriert hat
  (Icon, Name, Subtitle); Default ist markiert. Auswahl startet die App
  asynchron per `launch_uris_async`. Ordner werden abgelehnt mit Hinweis
  „Use Enter to open folders“. 4 Kern-Tests: Datei-Fall, Ordner-Ablehnung,
  leere Liste, Gefilterte Sicht.
- **Visual Mode:** Kern-State mit Anker/Cursor; `v` togglet, `Esc` beendet.
  Die Statusleiste zeigt `[VISUAL lo..hi]` und hebt den Modus in Akzentfarbe
  hervor.
- **Multi-Selection:** Persistentes `selected: BTreeSet<usize>` im AppState
  (`entries`-Indizes, filterstabil). `<Space>` togglet (Yazis
  `[ "toggle", "arrow 1" ]`-Kette), `<C-a>`/`toggle_all --state=on`
  selektiert alle sichtbaren, `<C-r>` invertiert. Visual-Mode lässt sich
  via `CommitVisual` in die persistente Menge überführen. `Esc` läuft die
  Kaskade Visual-Exit → Selection-Clear → Filter-Clear. Ops (`y`, `d`,
  `D`, `r`) nutzen `focused_paths()`: persistent > Visual > Cursor. UI
  hebt selektierte Zeilen mit `.yzg-selected` (Akzentfarbe-Hintergrund,
  3-px-Akzentrand, fettere Schrift) ab und präfigiert zusätzlich „●“ im
  Namen; die Statusleiste zeigt `[SELECTED n]`. Reload/Verzeichniswechsel
  löscht die Selektion, Filter-Wechsel nicht. 8 Unit-Tests decken
  Toggle/C-a/C-r/Invert/Commit/Esc-Kaskade/Priorität ab.
- **Papierkorb/Löschen:** `d` trasht via `gio::File::trash` mit Permanent-
  Fallback; `D` löscht unwiderruflich. Beide Wege mit `AdwAlertDialog`-
  Bestätigung und FileOps-Worker. Visual-Range oder Cursor werden genommen.
- **Find (`/`, `?`, `n`, `N`):** Inkrementelle Suche im Inline-Prompt unten.
  Smart-Case (alles lowercase → insensitive, sonst sensitiv). Rückwärtssuche
  über `?`. `n`/`N` wiederholen die letzte Suche vorwärts/rückwärts; der
  Find-State (`find_last`) überlebt Enter. Cursor-Sprung aktualisiert auch
  die Preview. 7 Unit-Tests im Reducer decken Wrap, Richtung, Smart-Case,
  Arrow-State und Fehlermeldungen ab.
- **Filter (`f`):** Inline-Prompt am unteren Rand, Live-Filterung beim
  Tippen (Smart-Case wie Find). Das Filtermodell hält `entries` vollständig
  und pflegt eine abgeleitete Sicht (`visible_indices`); Cursor, Bewegung,
  Visual-Mode, Find und Remove arbeiten im sichtbaren Raum. Reload/
  Verzeichniswechsel setzt den Filter zurück (Yazi-Parität). Enter schließt
  den Prompt und behält die Filterung; Esc im Prompt bricht ab und stellt
  die volle Liste wieder her. Zusätzlich löscht `Esc` im Normalmodus einen
  aktiven Filter (Kaskade: Visual-Exit → Filter-Clear, wie Yazis
  `escape`-Bindung). Status: „N of M entries (filtered)“. 11 Unit-Tests
  decken Cursor-Erhalt, Clamp, Smart-Case, leere Treffer, Visual-Mode,
  Reload-Reset und die Esc-Kaskade ab.
- **Single-Instance:** Normal-Modus ist GApplication-Single-Instance; Smoke-
  Tests setzen `ApplicationFlags::NON_UNIQUE`, damit parallele Xvfb-Runs
  nicht an eine evtl. laufende Nutzer-Instanz andocken.
- **Offen in M1:** Tabs, Task-Manager, Kontextmenüs/DnD, Hot-Reload,
  `yz`-CLI, Command Palette, 50k-Abnahme, Arch-Paket, Suchen (`s`/`S` via
  fd/rg).

### M2 – Yazi-Kernparität (ca. 8–12 Wochen)

**Ziel:** Die typischen Yazi-Profi-Funktionen und Integrationen.

- Suche mit `fd`/`rg`/`rga`, Flat-View, Ergebnisaktionen.
- Bulk-Rename, Bulk-Create, Archive extrahieren/erzeugen.
- Shell-Kommandos, blockierende Prozesse, Terminal-Integration.
- Vollständige Opener-/Previewer-/Preloader-Regeln.
- Theme/Flavors inkl. tmTheme-Konvertierung; Icon-Modi.
- Session-Restore, Multi-Instance-DDS, `yz pub`/`emit`.
- VFS: GVfs + SFTP; Mount-Manager.
- Lua: Funktions-Plugins, Previewer, Preloader, `init.lua`.
- Git-Integration (Status/Stage/Diff).
- Responsive Layout, Barrierefreiheit, Feinschliff.
- **Exit:** Parity-Harness: alle Yazi-Default-Keybindings aufgelöst, alle
  Default-Opener/Previewer vorhanden, SHOULD-Anforderungen erfüllt.

### M3 – Ökosystem & Politur (ca. 6–10 Wochen)

**Ziel:** 1.0-Kandidat.

- Native deklarative UI-Plugin-API.
- Plugin-/Flavor-Paketmanager inkl. GUI-Verwaltung.
- rclone-Integration.
- Dateiauswahl-Portal-Backend (optional).
- i18n (Deutsch/Englisch), RTL-Vorbereitung.
- Flatpak, Arch-PKGBUILD, Debian-Paket, AppStream, Manpage/Completions.
- Performance-, Speicher- und Security-Audit.
- Crash-Recovery, Diagnose-Export, `yz doctor`.
- **Exit:** 1.0-Releasekriterien; reproduzierbare Builds; dokumentierte
  Kompatibilitätsgrenzen.

### M4 – 1.0 und darüber hinaus

- Stabilisierung, Bugfixes, Upstream-Beobachtung (Yazi-Versionen).
- Optional: Windows/macOS, Cloud-VFS, weitere Plugins.
- Langfristig: Prüfen, ob Teile der Yazi-Crates als gepflegte Bibliotheken
  übernommen werden können.

---

## 5. Test- und Qualitätsstrategie

### 5.1 Testarten

- **Unit:** Reducer/Actions, Keymap-Parser, Sortier-/Filterlogik, Config-Merge,
  URL-/Pfadlogik, Template-Expansion, Preview-Auswahl.
- **Integration:** Tempdir-Fixtures für Copy/Move/Trash/Symlink/Rechte/
  Unicode/NFC-NFD/defekte Symlinks/Konflikte; Scheduler-Cancel; Config-Reload.
- **Property-Tests:** totale Ordnung der Sortierungen, Filter-Idempotenz,
  Quote-/Template-Roundtrips, Parser-Roundtrips.
- **UI-Smoke:** Start unter Xvfb/Weston-Headless, Fensteraufbau, Dialoge,
  Tastaturnavigation, Screenshot-Golden-Tests für Hell/Dunkel/High-Contrast.
- **Parity-Harness:** Yazi-Default-Configs laden; jede Aktion, jeder Opener,
  jeder Previewer wird gegen die Implementierung geprüft. Fehlende Einträge
  müssen in `unsupported.toml` begründet sein.
- **Performance:** Criterion für Listing/Sort/Filter/Preview; Startup-Zeit;
  Speicherprofile mit heaptrack; optional CI-Budgets.
- **Fuzzing:** TOML-Configs, Keymap, Shell-Templates, Archivpfade,
  Preview-Eingaben (Bilder/PDF/Archive).
- **Sicherheit:** Shell-Injection über Dateinamen, Zip-Slip, Symlink-
  Traversal, IPC-Rechte, Plugin-Timeouts, Secret-Leaks in Logs.

### 5.2 CI

- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`,
  `cargo doc`, `cargo deny`, `cargo audit`.
- Builds auf Arch (aktuell), Ubuntu 24.04 (GTK-Minimum), Fedora (aktuell).
- Flatpak-Build.
- Nightly: Parity-Harness + Performance-Smoke.

### 5.3 Definition of Done (globale Kriterien)

Eine Anforderung gilt als erfüllt, wenn:

1. Implementierung + Tests vorhanden sind,
2. die Abnahme in `REQUIREMENTS.md` erfüllt ist,
3. keine blockierende I/O auf dem Main-Thread stattfindet,
4. Fehlerfälle eine verständliche UI-Meldung erzeugen,
5. Tastatur- und Mausbedienung funktionieren,
6. die Dokumentation/Keymap-Hilfe aktualisiert ist.

---

## 6. Performance-Budgets (Zielwerte)

| Metrik | Ziel |
|---|---|
| Kaltstart bis Fenster sichtbar | < 500 ms (SSD), warm < 250 ms |
| 10k-Dateien-Verzeichnis bis First Paint | < 100 ms |
| 100k-Dateien bis First Paint | < 400 ms, danach inkrementell |
| Scrollen bei 100k Einträgen | 60 fps, keine Ruckler > 16 ms |
| Text-Preview First Paint | < 50 ms (kleine Datei) |
| Bild-Preview (Cache-Hit) | < 50 ms |
| Bild-Preview (Decode) | < 250 ms bei typischen Fotos |
| PDF-Seite | < 500 ms |
| Erste Suchtreffer (100k Dateien) | < 300 ms |
| Copy-Durchsatz | ≥ 90 % von `cp` auf demselben FS |
| Cancel-Latenz sichtbare Preview | < 16 ms (4–8-ms-Chunks) |
| Cancel-Latenz Dateioperationen | < 200 ms |
| Idle-Speicher | < 150 MB |
| Speicher bei 100k Einträgen | < 300 MB |
| Standard-Cache | 1 GB Disk, 256 MB RAM (konfigurierbar) |
| Main-Thread-Arbeit pro Frame | < 8 ms |

---

## 7. Risiken und Gegenmaßnahmen

| Risiko | Auswirkung | Gegenmaßnahme |
|---|---|---|
| Scope-Explosion (Yazi = Jahre Arbeit) | Projekt wird nie fertig | Paritätsstufen, MVP zuerst, Parity-Matrix, bewusste Nicht-Ziele |
| `GtkListView` skaliert nicht auf 500k | Ruckler, Speicher | M0-Spike; Fallback: eigenes virtualisiertes Widget hinter `FileListView`-Interface |
| Plugin-API nicht 1:1 abbildbar | Yazi-Plugins laufen nicht | Display-List-Adapter + neue deklarative API; Kompatibilitätsmatrix; klare Fehler |
| Config-Semantik weicht ab | Nutzer überrascht | Yazi-Defaults als Testdaten, Hot-Reload, Warnungen, Parity-Harness |
| Datenverlust bei Copy/Move/Delete | Vertrauensverlust | Temp+rename, Konflikt-Dialoge, Integrationstests, keine stillen Overwrites, Quit-Warnung |
| Parser-Sicherheit (Bilder/PDF/Archive) | Crash/Exploit | Worker-Isolation, Limits, Timeouts, Flatpak, Fuzzing |
| GPL-/AGPL-Backend | Lizenzkonflikt mit MIT | M0-Lizenzprüfung; pdfium/pdftoppm statt Poppler, GStreamer statt ffmpeg (ADR-0002) |
| Speicherspitzen bei Preview | OOM, Ruckler | Pixel-/Byte-Budgets, Downscale, Text-Limit, Worker (ADR-0002) |
| Nicht abbrechbare Backend-Aufrufe | sichtbare Hänger trotz Cancel | Budgets vor dem Decode, Chunking, ggf. Prozessisolation (ADR-0004) |
| Geteilter Worker-Pool | Head-of-Line-Blocking | Reservierte Lanes für FileOps/Listing/Preview (ADR-0004) |
| libarchive-Bundling | Builds brechen, Distributionskonflikt | System-libarchive mit eigener Streaming-FFI; kein `libarchive2` |
| Shell-Injection über Dateinamen | Codeausführung | Template-Expansion mit korrektem Quoting, `--`-Support, Tests mit bösartigen Namen |
| IPC-Rechte | lokale Angriffe | Socket `0600`, Peer-Credentials, keine Remote-Binds, Actions nur lokal |
| GTK-Versionsfragmentierung | Builds brechen | Mindestversionen, CI-Matrix, Feature-Gates |
| Yazi-Upstream-Änderungen | Kompatibilität driftet | Version pinnen, Daten importieren, kein Dependency auf Interna |
| Wayland/X11-Unterschiede (DnD, Clipboard) | Features defekt | Testmatrix beide Backends, Fallbacks |
| inotify-Limits | Watcher verpasst Änderungen | Per-Directory-Watcher, Debounce, manuelles Refresh, Fallback |
| Nerd-Fonts fehlen | kaputte Icons | Icon-Modus „GTK Symbolic“ als Default, Font-Erkennung |
| Remote-VFS-Latenz | hängende UI | Async, Cancel, Cache, Limits, Offline-Zustände |

---

## 8. Entschiedene Grundsatzfragen

**Bestätigt am 2026-11-05.** Diese Entscheidungen sind für M0/M1 bindend und
als [ADR-0001](./adr/0001-grundsatzentscheidungen.md) dokumentiert.

| # | Frage | Entscheidung | Begründung |
|---|---|---|---|
| 1 | **Stack** | Rust + gtk4-rs 0.11 + libadwaita | Performance, tokio-basierte I/O, `mlua`-Plugin-Host, gutes Packaging |
| 2 | **Name** | Arbeitstitel „Yazi GTK“ (`yzg`); Markenprüfung vor M3 | Wiedererkennbarkeit; Umbenennung bleibt bis vor 1.0 möglich |
| 3 | **Config** | Eigenes `$XDG_CONFIG_HOME/yazi-gtk/` + Import aus `$XDG_CONFIG_HOME/yazi/` | Keine Schreibkonflikte mit Yazi; Import-Assistent erhält Kompatibilität |
| 4 | **Plugin-Parität** | Funktions-/Previewer-/Preloader-Plugins weitgehend kompatibel; UI-Plugins über neue deklarative GTK-API | Große Schnittmenge ohne Ratatui-Abhängigkeit |
| 5 | **Plattformen** | Linux first (Wayland + X11); Windows/macOS nach 1.0 | Fokus auf GTK-/GNOME-Integration und testbare Qualität |
| 6 | **Yazi-Crates** | M0-Spike prüft `yazi-fs`, `yazi-vfs`, `yazi-dds` hinter eigenen Ports | Wiederverwendung möglich, ohne Kopplung an TUI-Interna |
| 7 | **M1-Umfang** | Preview: Text/Bild/Ordner/JSON/Binär; PDF/Archiv/Video in M2 | Schneller Daily Driver, geringeres Backend-Risiko im MVP |
| 8 | **Lizenz** | MIT mit Attribution für übernommene Yazi-Daten | Kompatibel mit Yazi und dem Ökosystem |

**Verbleibende Detailentscheidungen** (nicht M1-blockierend): endgültiger
Produktname und Markenprüfung, Flatpak-App-ID, Cache-Quota im Detail,
Feature-Gates für GTK-Versionen über 4.14 hinaus.

---

## 9. Nächster Schritt nach Freigabe

1. ~~Entscheidungen aus Abschnitt 8 bestätigen.~~ **Erledigt am 2026-11-05.**
2. M0-Spikes als Wegwerf-Code in `spikes/` (nicht Teil des Produkts).
3. Wireframes/UX-Flows finalisieren.
4. Cargo-Workspace und CI-Grundgerüst anlegen.
5. Erste vertikale Scheibe: Fenster → Verzeichnisliste → Auswahl → Preview →
   Copy/Trash → Task-Manager.

Die detaillierten Anforderungen stehen in
[`REQUIREMENTS.md`](./REQUIREMENTS.md).
