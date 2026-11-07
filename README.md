# Yazi GTK (`yzg`)

Ein nativer **GTK4-/libadwaita-Dateimanager** für Linux, der den funktionalen
Leistungsumfang von [Yazi](https://yazi-rs.github.io/) abbildet – ohne
Terminal-Abhängigkeiten und ohne die TUI in ein GTK-Fenster zu malen.

> **Status: M1 – weit fortgeschritten.** Der Workspace baut, ~143 Tests sind
> grün, und die Anwendung deckt den yazi-Kernumfang weitgehend ab:
> Miller-Columns-Layout, Navigation/History, Hidden-Dateien, Tabs (inkl. umbenennen
> per `t r`), Which-Key-Menü, Find/Filter (`/`, `?`, `f`), Visual-Mode mit
> Multi-Selection, Datei-Ops (yank/paste/delete/rename/create), Open-With-Dialog,
> zoxide (`z`/`Z`), Jump (`z`→cwd-Walk mit `Ctrl-Space`), Task-Manager (`w`),
> Shell-Suche (`s` via fd, `S` via rg), Preview für Text/JSON/Bild/**PDF**/
> Verzeichnis/Binär. Was noch fehlt: Bulk-Rename, Compress/Extract, Trash,
> Watch-basiertes Auto-Reload ausserhalb des aktiven Ordners.

## Dokumentation

| Dokument | Inhalt |
|---|---|
| [`docs/PLAN.md`](docs/PLAN.md) | Architektur, Technologie-Stack, Meilensteine M0–M4, Risiken, Entscheidungen |
| [`docs/REQUIREMENTS.md`](docs/REQUIREMENTS.md) | Priorisierte Anforderungen (MUSS/SOLL/KANN), Parity-Matrix, Abnahmekriterien |
| [`docs/WIREFRAMES.md`](docs/WIREFRAMES.md) | Wireframes, Zustände, Dialoge, UX-Flows, Barrierefreiheit |
| [`docs/adr/0001-grundsatzentscheidungen.md`](docs/adr/0001-grundsatzentscheidungen.md) | Bestätigte Grundsatzentscheidungen (Stack, Config, Plugins, Lizenz, …) |
| [`docs/adr/0002-preview-backends.md`](docs/adr/0002-preview-backends.md) | Preview-Backends, Budgets und Lizenzgrenzen (Poppler/GPL, pdfium, libarchive) |
| [`docs/adr/0003-yazi-crates.md`](docs/adr/0003-yazi-crates.md) | Clean-room-Ports statt Einbindung der Yazi-Crates |
| [`docs/adr/0004-scheduler-cancellation.md`](docs/adr/0004-scheduler-cancellation.md) | Reservierte Lanes, Prioritäten und kooperativer Abbruch |
| [`docs/SPIKE-REPORT-listview.md`](docs/SPIKE-REPORT-listview.md) | M0-Messbericht: `GtkListView` mit 10k/100k/500k Einträgen |
| [`docs/SPIKE-REPORT-keymap.md`](docs/SPIKE-REPORT-keymap.md) | M0-Bericht: Yazi-Keymap-Parser, Merge-Regeln, Which-Key, GDK-Keyvals |
| [`docs/SPIKE-REPORT-preview.md`](docs/SPIKE-REPORT-preview.md) | M0-Messbericht: Text, Bild, PDF, Archiv, Video unter Wayland und X11 |
| [`docs/SPIKE-REPORT-scheduler.md`](docs/SPIKE-REPORT-scheduler.md) | M0-Messbericht: Lanes, Prioritäten, Abbruch-Latenz, Preview-Sturm |
| [`data/NOTICE.md`](data/NOTICE.md) | Herkunft und Lizenz übernommener Yazi-Daten |

## Kurzüberblick

- **Stack:** Rust (Edition 2024), gtk4-rs 0.11, libadwaita 0.9, Tokio,
  `mlua` (Lua 5.5; Plugin-Host folgt in M2)
- **Zielplattform:** Linux (Wayland/X11), GTK 4.12+, libadwaita 1.6+,
  Rust 1.92+ (MSRV)
- **Parität:** messbar über die Stufen P0 (Kern) bis P2 (Ökosystem); bewusst
  nicht nachgebaut werden Terminal-Interna wie Kitty/Sixel, OSC 52 oder CSI u
  – dafür gibt es native GTK-Pendants.

## Workspace

```
crates/
  yzg-config/    Keymap-Parser, Merge-Regeln, XDG-Pfade, Default-Keymap
  yzg-scheduler/ Sechs reservierte Lanes, Prioritäten, kooperativer Abbruch
  yzg-core/      GTK-freier Zustand, Actions, Reducer, History, Tab-State
  yzg-fs/        Verzeichnis-Listing, Sortierung, Größenformatierung, Ops
  yzg-preview/   Text/JSON/Verzeichnis/Binär/Bild + PDF via pdftoppm
  yzg-jump/      Rekursiver cwd-Walker mit Substring-Filter (z)
  yzg-search/    fd-/rg-Subprocess-Wrapper (s / S)
  yzg-zoxide/    zoxide query-Wrapper (Z)
  yzg-ui/        GTK4-/libadwaita-Fenster, Miller Columns, Tabs, Dialoge, Smoke
src/main.rs      GApplication, Argumente, Konfiguration, Fensteraufbau
data/            Eingebettete Yazi-Default-Keymap (MIT, attributiert)
spikes/          M0-Wegwerf-Spikes, nicht Teil des Produkts
```

## Bauen und starten

Voraussetzungen (Arch):

```sh
sudo pacman -S --needed base-devel rust gtk4 libadwaita gdk-pixbuf2 pkgconf \
                        zoxide fd ripgrep poppler   # poppler liefert pdftoppm
```

Entwickeln und starten:

```sh
cargo build
cargo run -- --path ~/Dokumente
```

Konfiguration liegt unter `$XDG_CONFIG_HOME/yazi-gtk/` (Fallback
`~/.config/yazi-gtk/`). Eine vorhandene `keymap.toml` aus
`$XDG_CONFIG_HOME/yazi/` wird importiert; die eigene Keymap gewinnt.

### UI-Smoke-Test

Der Smoke-Modus beendet die Anwendung nach einer festen Zeit und gibt eine
kompakte Zustandszusammenfassung auf `stderr` aus. Mit `--smoke-keys` lassen
sich Tastenfolgen automatisch senden (Beispielverzeichnis: `/tmp/yzg-smoke`):

```sh
xvfb-run -a --server-args='-screen 0 1400x900x24' env GDK_BACKEND=x11 \
  cargo run -- --path /tmp/yzg-smoke --smoke-keys 'j,j,y,j,j,j' --smoke-ms 2200
```

Beispielausgabe (Elternspalte, mittlere Spalte, Preview und Which-Key-Status):

```
yzg-smoke: cwd=/tmp/yzg-smoke parent_entries=47 parent_cursor=yzg-smoke columns=220/560/380 entries=7 cursor=5 selected=sample.png hidden=false status="Yanked 1 item" which_key=false which_key_entries=8 preview="sample.png" (PNG · 640×360 · 3.2 KiB) page=Some("image") chars=0
```

Das Which-Key-Menü lässt sich separat prüfen; `g` zeigt die Fortsetzungen,
`g,h` springt ins Home-Verzeichnis, `<Esc>` bricht ab:

```sh
xvfb-run -a --server-args='-screen 0 1400x900x24' env GDK_BACKEND=x11 \
  cargo run -- --path /tmp/yzg-smoke --smoke-keys 'g' --smoke-ms 800
# erwartet: status="… …" which_key=true which_key_entries=8
```

## Qualitätssicherung

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
```

Die CI (`.github/workflows/ci.yml`) führt dieselben Schritte in einem
Arch-Container aus und startet zusätzlich den Xvfb-Smoke-Test.

## Lizenz

**MIT** (entschieden, siehe [ADR-0001](docs/adr/0001-grundsatzentscheidungen.md)).
Der Lizenztext liegt in [`LICENSE`](LICENSE). Übernommene Yazi-Daten
(Default-Keymap, Theme-, Icon- und Opener-Regeln) werden mit
Copyright-/Lizenzhinweis in [`data/NOTICE.md`](data/NOTICE.md) attributiert.
