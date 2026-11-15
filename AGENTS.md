# AGENTS.md — Agenten-Relevante Projekt-Konventionen

`yzg` (yazi-gtk) ist ein GTK4/libadwaita-Dateimanager als Port des Rust-TUI-Dateimanagers
[yazi](https://github.com/sxyazi/yazi). Ziel: Verhaltens-Parität mit yazi, aber native
GNOME-Optik. Dieses Dokument sammelt Konventionen, die Agenten vor Änderungen kennen
sollten.

## Build & Run

```bash
cargo build              # dev-Binary
cargo test --workspace   # ~190 Tests sind der Gate
cargo clippy --workspace
./target/debug/yzg --path /irgendwo

# UI-Smoke-Test (xvfb-run):
xvfb-run ./target/debug/yzg --path /tmp/foo --smoke-ms 4000 --smoke-keys "s,h,e,l,l,o,<Enter>"  # schreibt yzg-smoke: … nach stderr
# Screenshot unter Xvfb: GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 (amdgpu-GPP blockiert Default-Renderer)
```

**Hard-Dependencies (Runtime):**
- `zoxide` (Yazi z)
- `fd` (Suche per `s`)
- `rg` (Suche per `S`)
- `pdftoppm` (PDF-Preview; yazi nutzt dasselbe via `pdf.lua`)

## Architektur (kurzes Inhaltsverzeichnis)

- **`src/main.rs`** — CLI-Parsing, `UiOptions`, Keymap-Load, App-Run.
- **`crates/yzg-core/`** — Reiner State + Actions + Reducer. KEIN GTK. Auf das kann man Unit-Tests schreiben.
- **`crates/yzg-ui/`** — Widgets, Dialoge, Controller, Smoke-Report. GTK-abhängig.
- **`crates/yzg-fs/`** — Filesystem-IO, Ops (copy/move/trash/...), Watcher-Hook. Async via Scheduler.
- **`crates/yzg-preview/`** — Text, JSON, Image (pixbuf), **PDF** (pdftoppm-Subprocess), Directory-Listing.
- **`crates/yzg-search/`** — fd-/rg-Wrapper, synchron aufrufbar.
- **`crates/yzg-scheduler/`** — Async-Job-Lanes & Cancel-Semantik.
- **`crates/yzg-jump/`** — cwd-Walk; wird vom Jump-Prompt (`z`) benutzt.
- **`crates/yzg-zoxide/`** — `zoxide query`-Wrapper.
- **`crates/yzg-config/`** — Keymap-Loading (`data/keymap-default.toml`), Key Parsing.

## Multi-Tab-Architektur (`since feat/tabs`)

`AppState { tabs: Vec<TabState>, active_tab: usize, … }` mit `Deref`/`DerefMut` auf den aktiven
Tab — alle `state.cwd`-Style-Zugriffe landen im aktiven. **Globale Felder** wie `yank`,
`show_hidden`, `sort_by`, `sort_order`, `status` leben oben in `AppState`. Tab-Titel:
`TabState.name: Option<String>` (custom > cwd-Basename > `/`), leerer Commit in `t r`
setzt Auto-Titel zurück.

**Doc-Update-Pflicht:** Wer Felder zwischen Tabs/global verschiebt, muss hier dokumentieren.

## UI-Konventionen

- **Modale Dialoge MÜSSEN `adw::Dialog` (oder AlertDialog) sein +** `present(Some(&window))`.
  Sonst dimt SwayFX den Dialog und er wirkt un-fokussiert. Bei `adw::Dialog` ist das Signal
  `connect_closed` statt `connect_close_request`.
- **`<C-n>`/`<C-p>`-Emacs-Keys** in ALLEN modalen Dialogen/Overlays (zoxide, Jump, Open-with,
  Tasks, Search) und global im `[mgr]`-Kontext als `arrow next/prev`.
- **Drag&Drop (Minimum):** `gtk::DragSource` + `gtk::DropTarget(gdk::FileList)` pro ListPage,
  installiert direkt nach Controller-Init in `build()`. Drag raus gibt `text/uri-list` mit
  dem Cursor-Path. Drop rein akzeptiert `FileList` und kopiert (std::fs::copy) ins cwd.
  Bei Erfolg `load_directory(cwd)`, sonst Toast. Multi-Selection ist bewusst NICHT drin —
  nur Cursor-Eintrag.
- **Externe Kommandos (`spawn`/`shell`):** Keymap-Aktionen `spawn <cmd>` und
  `shell [flags] <cmd>` laufen über den **ROHEN run-String** (`yzg_config::Action.raw`),
  weil der Tokenizer Quotes/`$VARS` entquott. `map_action` bekommt den rohen String
  NICHT (4-Args-Signatur, 9 Tests) — `spawn`/`shell` werden in `actions_from_binding`
  separat gehandhabt. Reducer löst Platzhalter auf (CWD/PWD, SELECTED, CURRENT),
  UI führt detached `sh -c` aus (`run_shell_command` + `shell_quote`). Flags
  `--orphan`/`--confirm`/`--block`/`--no-args`/`--interactive` werden gefiltert,
  v1 alles detached; bloßes `shell`/`--interactive` → `$`-Inline-Prompt
  (`PromptKind::Shell`, Enter=Commit, Esc=Cancel).
- **Compress/Extract (`ca`/`cx`):** Yazi-Parität: **Enter auf einem
  Archiv** (`.zip`/`.tar*`/`.7z`/`.rar`/`.gz`/`.xz`/`.zst`/`.bz2` — Erkennung
  per `yzg_core::ArchiveKind::detect`) macht `Effect::Extract`, nicht `Open`
  (Open-Table-Verhalten von yazi 26.x). `cx` löst dieselbe Aktion explizit
  aus; `ca` öffnet das Compress-Name-Prompt (`PromptKind::Compress`, Prefix
  `C`, Default = Cursor-Datei-Name **ohne** Extension via
  `default_compress_name`, vorselektiert). Compress-Quellen = `focused_paths`
  (Marks > Visual > Cursor) → **ein** Archiv im cwd, Format aus der
  Extension, ohne Extension wird `.zip` angehängt (`ensure_archive_ext`).
  Reine Dateikompression (`gz`/`xz`/`zst`/`bz2`) nur mit genau einer Datei,
  Verzeichnis wird verweigert. Extract nach yazi-`tidy`: erst in Temp-Ordner
  `.yzg-extract-<pid>`, einzelner Eintrag → rename (Kollision → `-1`, `-2`, …
  mit Extension), mehrere → Ordner `trim_archive_ext(archivname)`,
  verachtelte tar-Kompression (`a.tar.gz` → `a.tar`) rekursiv (max 8).
  Beide laufen als FileOps-Task (`run_compress`/`run_extract`), Reload via
  FS-Watcher + `ReloadDirectory`. Keymap-Aktionen: `compress` →
  `Action::CompressPrompt`, `extract` → `Action::Extract`.
- **Datei-Infos (`i`):** yzg-eigen (yazi 26.x hat kein fileinfo-Feature, nur
  `mediainfo` als Open-Action für Medien). `Effect::FileInfo { paths }` mit
  `focused_paths` (Marks > Visual > Cursor, wie Compress/Remove): **1 Eintrag**
  → Detail-Dialog (Type, MIME via gio, Mode rwx+oktal inkl. suid/sgid/sticky,
  Owner/Gruppe via /etc/passwd+group-Parse mit numerischem Fallback,
  Size bzw. Eintragszählung bei Dir, Modified/Created, Hard links >1, Inode,
  Pfad; Symlink-Ziel + Target-type/dangling). **>1 Einträge** → gemeinsame
  Infos (yazi-Parität: `Entries`, `Of which`-Art-Zerlegung, `Total size` nur
  reguläre Dateien, `Unreadable` bei Fehlern) via `common_rows` (eine
  `symlink_metadata` pro Pfad, kein Owner-Parse bei vielen Markierungen).
  Fakten asynchron in der FileOps-Lane (`WorkerMsg::FileInfo { paths, rows }`),
  Race-Guard auf dem ganzen Pfad-Vektor (Dialog weg/ersetzt → verworfen).
  Reine Formatierung (`format_mode`, `format_unix_time(_at)` via `time`-Crate —
  `format_description!` kennt nur Komponentennamen, keine %-Codes) in
  `yzg_core::fileinfo`.
- **FS-Auto-Reload:** `gio::FileMonitor::monitor_directory` auf das aktive cwd,
  installiert in `load_directory` (RAII: alter Monitor droppt bei Tab/Nav-Wechsel).
  Events → `WorkerMsg::WatchEvent` → 150ms Debounce via `watch_generation`
  (Event-Sturm-Guard gegen Tar-Extract o. äe.). Filter auf Create/Delete/Move/Renamed,
  nicht AttributeChanged (sonst chmod jede Frame). Stale-Guard ignoriert WatchEvents
  anderer Pfade — Rennen bei schneller Tab-/Nav-Wechsel.
- **Row-Position ohne Introspection:** Kein `widget.property("item")` auf `GtkListItemWidget` —
  das Item-Property ist in GTK4 intern bis 4.20 (siehe Crash-History 18f4f96/0216006). Statt-
  dessen: in `factory.connect_bind` wir per `unsafe { row.set_data(KEY, position) }` die
  Position qdata-mittig verankern, und Click-/Gesture-Handler lesen sie via
  `unsafe { row.data::<u32>(KEY) }`. Fuer die aktive-vs-Hintergrund-Page wird am
  `gtk::ListView` ein zusaetzlicher qdata-Tag-speicher gesetzt (PAGE_TAG_KEY "0"/"1").
- **Smoke-Report**: `yzg-smoke: cwd=…` am Ende des Runs auf stderr. Sämtliche Keys, die
  UI-Verhalten ändern, sollten sich im Report bemerkbar machen — sonst kann man sie nicht
  smoketesten. Zeigt u. a. `status=`, `tasks=`/`tasks_running=` und für Inline-Prompts
  `prompt=` (Art) + `prompt_text=` (Inhalt).
- **Smoke-Injector-Layout**: Wenn ein Dialog modale Eingabe braucht, muss der Injector
  die Taste direkt in den Dialog-Handles route (`active_search`, `active_remove` …). Das
  kombinierte `dialog_open && keyval==Enter`-Pattern funktioniert nur beim Remove-Confirm-
  Dialog sauber; für die anderen muss `is_active_remove` o.ä. zuerst ausgeschlossen werden.

## Borrow-Discipline (wichtig!)

Controller ist `Rc<RefCell<Controller>>`. Dialoge/Async-Callbacks kriegen nur
`Weak`-Referenzen (`self.myself_weak()`) und `try_borrow_mut()` **niemals `borrow_mut()`**.
Sonst Risk of RefCell-Panic.

**No-Go:** `handles.dialog.close()` synchron aufrufen, während man bereits `borrow_mut()` hält —
der `connect_closed`-Callback würde sonst `try_borrow_mut()` fehlschlagen und state hängen
bleiben (z. B. `open_dialogs -= 1` nie ausgeführt). Workaround: `glib::idle_add_local_once(move
|| dialog.close())`.

## Async-Deletion-Invasiv-Pattern (Subprocess → UI)

- Subprocess in `std::thread::spawn`, Ergebnis via `sync_channel`/`mpsc`.
- Poll via `glib::timeout_add_local(20ms)` (keine Closures im Subprocess-Thread auf GTK-Widgets).
- **Generation-Counter (`Rc<Cell<u64>>`)** als Race-Guard gegen verspätete Antworten nach
  Query-Wechseln (siehe `open_search_prompt`).
- **Debounce via `timeout_add_local_once`**: Achtung, diese entfernt die Source nach Feuern
  automatisch. `SourceId::remove()` auf eine gefeuerte Source-ID **panikt**. Pattern:
  Shared-Flag (`Rc<Cell<bool>>` `debounce_fired`), das die Closure selbst setzt; nur wenn
  noch nicht gefeuert, `src.remove()` aufrufen.

## Git-Konventionen

- Ein Branch pro Feature (`feat/<slug>`), Merge auf `main` **mit `--no-ff`** und nur nach
  expliziter User-Freigabe. Branch danach löschen.
- Commits mit Identity-Flag: `git -c user.name="yzg-dev" -c user.email="dev@localhost" commit …`
  (echte Identität später).
- Kein `git push`, `git reset --hard`, `git rebase` ohne explizite User-Anfrage.
- Commit-Messages auf Deutsch (Projektsprache Deutsch), Format: `type: kurz\n\nBody`.

## Tests

Jede Änderung MIT Unit-Tests. UI-Verhalten **immer** zusätzlich durch einen Smoke-Test
auf stderr verifizieren (`yzg-smoke:`-Zeile). Smoke nur unter `xvfb-run`, keine fremden
yzg-Prozesse des Users killen.

Test-Suite-Gate: `cargo test --workspace` muss **vor Merge** auf ~140+ laufen (aktuell 190).
