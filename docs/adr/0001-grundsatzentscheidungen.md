# ADR-0001: Grundsatzentscheidungen für Yazi GTK

- **Status:** Accepted
- **Datum:** 2026-11-05
- **Kontext:** Erstplanung, vor M0
- **Betroffene Dokumente:** [`PLAN.md`](../PLAN.md), [`REQUIREMENTS.md`](../REQUIREMENTS.md)

## Kontext

Ziel ist ein nativer GTK4-Dateimanager mit dem funktionalen Leistungsumfang
von Yazi 26.9.1. Vor dem ersten Produktcode müssen Stack, Kompatibilitätsgrad,
Plattformfokus und Lizenz feststehen, weil sie Architektur und Meilensteine
stark beeinflussen.

## Entscheidungen

### 1. Stack: Rust + gtk4-rs + libadwaita

Rust (Edition 2024) mit gtk4-rs 0.11, libadwaita, Tokio/`async-channel`,
`serde`/`toml`/`toml_edit`, `mlua` (Lua 5.5), `tracing` und `clap`.

**Begründung:** Yazi-Performance basiert auf asynchroner I/O und Worker-Pools;
Rust bildet das direkt ab. `mlua` ermöglicht Plugin-Kompatibilität, gtk4-rs
liefert native GIO/GVfs-/GSettings-/Flatpak-Integration und ein einzelnes
Binary ohne Runtime-Abhängigkeit.

**Alternativen:** Python/PyGObject (schnellerer Prototyp, aber GIL/Async-,
Performance- und Packaging-Nachteile), Vala (kleineres Ökosystem), C++/gtkmm
(höherer Aufwand, schwächere Speichersicherheit), Yazi-Fork mit GTK-Frontend
(enge Kopplung an Ratatui/TUI).

### 2. Name: Arbeitstitel „Yazi GTK“ (`yzg`)

Der Name bleibt Arbeitstitel. Eine Marken-/Namensprüfung erfolgt vor M3; bis
dahin sind Umbenennungen von Crates und Binary zulässig.

### 3. Konfiguration: eigenes Verzeichnis mit Import

Primär `$XDG_CONFIG_HOME/yazi-gtk/`; zusätzlich liest die App optional
`yazi.toml`, `keymap.toml`, `theme.toml`, `vfs.toml` und `init.lua` aus
`$XDG_CONFIG_HOME/yazi/`. Ein Import-Assistent übernimmt bestehende Configs
mit Vorschau. App-spezifische Optionen liegen in `yazi-gtk.toml`.

**Begründung:** Keine Schreibkonflikte mit einer parallel installierten
Yazi-Instanz; volle Kontrolle über App-Optionen; Kompatibilität bleibt
opt-in.

### 4. Plugin-Parität: funktional kompatibel + neue GTK-UI-API

Funktions-Plugins (`entry`), Previewer (`peek`/`seek`), Preloader (`preload`)
und `init.lua` werden weitgehend Yazi-kompatibel gehalten, inklusive eines
`ya.*`-Subsets. Ratatui-zeichnende UI-Plugins werden nicht 1:1 unterstützt;
stattdessen gibt es eine deklarative GTK-UI-API (`ui.box`, `ui.label`,
`ui.image`, `ui.list`, `ui.button`). Kein roher GTK-Zugriff aus Lua.

**Begründung:** Große praktische Schnittmenge bei deutlich geringerem Aufwand
und besserer Fehlerisolation. Nicht unterstützte APIs liefern klare Fehler.

### 5. Plattformen: Linux first

Primär Linux mit Wayland und X11. Windows/macOS sind nach 1.0 möglich; die
Architektur bleibt portabel, aber M1–M3 werden nicht durch Plattform-Portierung
belastet.

### 6. Yazi-Crates: Spike statt Vorab-Festlegung

Im M0-Spike wird geprüft, ob `yazi-fs`, `yazi-vfs` und `yazi-dds` sauber als
Bibliotheken nutzbar sind. Falls ja, werden sie hinter den eigenen Ports
(`yzg-fs`, `yzg-vfs`, `yzg-dds`) eingesetzt. Die öffentliche API bleibt
eigenständig; keine Kopplung an `yazi-core`, `yazi-tui` oder Ratatui.

**Ergebnis (2026-11-05):** Die Crates ziehen `yazi-term`/`yazi-tty`/Ratatui
und sind auf crates.io nur in 26.5.6 verfügbar. Entscheidung: clean-room
Ports, siehe [ADR-0003](0003-yazi-crates.md).

### 7. M1-Vorschau: Text/Bild/Ordner/JSON/Binär

PDF, Archiv und Video folgen in M2. M1 konzentriert sich auf einen schnellen,
zuverlässigen Daily Driver und vermeidet Backend-Risiken im MVP.

### 8. Lizenz: MIT mit Attribution

Das Projekt steht unter MIT. Übernommene Yazi-Daten (Default-Keymap, Theme-,
Icon- und Opener-Regeln) werden mit Copyright-/Lizenzhinweis attribuiert.

## Konsequenzen

- Der Cargo-Workspace wird um `yzg-*`-Crates herum aufgebaut; GTK bleibt aus
  `yzg-core` und den Service-Crates heraus.
- Der Parity-Harness lädt Yazi-Default-Configs; nicht umsetzbare Punkte landen
  begründet in `unsupported.toml`.
- UI-Plugins benötigen eine eigene Dokumentation und Beispiele; Yazi-UI-Plugins
  werden in der Kompatibilitätsmatrix als „nicht 1:1“ geführt.
- Die CI-Matrix startet mit Arch und Ubuntu 24.04 (GTK-Mindestversion), Wayland
  und X11.
- Vor 1.0 sind Namens- und Markenprüfung sowie die Festlegung der
  Flatpak-App-ID einzuplanen.

## Verbleibende Detailentscheidungen

- endgültiger Produktname und Markenprüfung,
- Flatpak-App-ID und Desktop-Dateiname,
- Cache-Quota und RAM-Budget im Detail,
- Feature-Gates für GTK-Versionen über 4.14 hinaus.
