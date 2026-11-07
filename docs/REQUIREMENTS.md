# Yazi GTK – Anforderungen

**Stand:** 2026-11-05  
**Arbeitstitel:** Yazi GTK (`yzg`)  
**Bezug:** Yazi 26.9.1 · [`PLAN.md`](./PLAN.md)  
**Status:** M1 – erste vertikale Scheibe implementiert; Anforderungen werden schrittweise abgehakt.

---

## 0. Zweck und Aufbau dieses Dokuments

Dieses Dokument definiert, **was** die Anwendung leisten muss. Der technische
**Wie**-Teil steht in [`PLAN.md`](./PLAN.md); bei Konflikten gilt für den
Funktionsumfang dieses Dokument, für Architektur und Technologie der Plan.

Die Anforderungen sind:

- **nummeriert** und einzeln testbar (Traceability in Tests und Parity-Harness),
- **priorisiert** nach MUSS / SOLL / KANN,
- **Meilensteinen** M0–M4 zugeordnet (siehe Plan, Abschnitt 4),
- **mit Abnahmekriterien** versehen, wo das Kriterium nicht selbsterklärend ist.

### 0.1 Prioritäten

| Priorität | Bedeutung |
|---|---|
| **MUSS** | Ohne diese Anforderung ist der jeweilige Meilenstein nicht erreicht. |
| **SOLL** | Sehr wünschenswert; Abweichung erfordert eine dokumentierte Begründung. |
| **KANN** | Optionale Erweiterung, darf verschoben werden. |

### 0.2 Paritätsstufen (Bezug zu Yazi)

| Stufe | Bedeutung | Ziel-Meilenstein |
|---|---|---|
| **P0 – Kern** | Yazi im Alltag als lokaler Dateimanager ersetzen | M1 |
| **P1 – Profi** | Yazi-typische Profi-Funktionen (Suche, Archive, VFS, Plugins, DDS) | M2 |
| **P2 – Ökosystem** | Erweiterbarkeit, Paketmanager, Systemintegration, Politur | M3 |
| **P3 – Terminal-spezifisch** | bewusst ersetzt, nicht nachgebaut | – |

„Gleicher Leistungsumfang“ heißt: **jede P0-/P1-/P2-Fähigkeit ist entweder
implementiert oder in `unsupported.toml` mit Begründung als nicht anwendbar
geführt.** Es heißt nicht, dass Terminal-Interna nachgebaut werden.

### 0.3 Legende der Anforderungs-IDs

`FR-<Bereich>-<Nummer>` funktional, `NFR-<Bereich>-<Nummer>` nicht funktional,
`INT-<Nummer>` Integration/Kompatibilität, `SEC-<Nummer>` Sicherheit,
`UX-<Nummer>` Bedienung/Barrierefreiheit.

---

## 1. Produktziel und Nutzer

**Ziel:** Ein nativer GTK4-/libadwaita-Dateimanager für Linux, der die
Arbeitsweise von Yazi (Tastatur-zentriert, drei Panels, Vorschau, Tabs,
Task-Manager, konfigurierbare Opener/Keymaps) mit einer echten
Desktop-Oberfläche verbindet.

**Primäre Nutzergruppen**

1. **Yazi-Erfahrene**, die ihre Keymap/Theme/Opener weiterverwenden wollen.
2. **Tastatur-orientierte Power-User**, die einen schnellen lokalen
   Dateimanager mit Vorschau und Stapeloperationen brauchen.
3. **GNOME-Nutzer**, die einen nativen Dateimanager mit Wayland-, DnD-,
   Clipboard- und Portal-Integration suchen.

**Nicht-Ziele (v1.0):** Terminal-Emulation als Hauptfunktion, Cloud-Sync,
eigene Dateisystem-Implementierung, Windows/macOS-Support, vollständige
1:1-Kompatibilität für Ratatui-zeichnende UI-Plugins.

---

## 2. Funktionale Anforderungen

### 2.1 Fenster, Tabs und Layout

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-WIN-001 | MUSS | M1 | Hauptfenster mit `AdwApplicationWindow`, Toolbar und Statusleiste. | Fenster startet, Toolbar und Status sichtbar. |
| FR-WIN-002 | MUSS | M1 | Dreipanel-Layout: Elternverzeichnis, aktuelles Verzeichnis, Vorschau. | Alle drei Panels gleichzeitig sichtbar; Breiten per `GtkPaned` veränderbar. |
| FR-WIN-003 | MUSS | M1 | Panels einzeln ein-/ausblendbar, Zustand wird persistiert. | Toggle per Keymap/Command Palette; Neustart stellt Zustand wieder her. |
| FR-WIN-004 | MUSS | M1 | Mehrere Tabs mit `AdwTabView`; neuer, schließbarer, umsortierbarer Tab. | Tabs per Tastatur und Maus bedienbar; Schließen fragt nicht unnötig. |
| FR-WIN-005 | MUSS | M1 | Jeder Tab hat eigenen CWD, Cursor, Auswahl, Sortierung, Filter und History. | Tab-Wechsel stellt exakt diesen Zustand wieder her. |
| FR-WIN-006 | SOLL | M2 | Responsives Layout: Eltern-Panel und Vorschau weichen bei schmalem Fenster. | Bei Unterschreiten der Mindestbreite bleibt die Dateiliste bedienbar. |
| FR-WIN-007 | SOLL | M2 | Mehrere Fenster (Multi-Window) mit je eigenem Tab-Set. | `--new-window` öffnet unabhängiges Fenster. |
| FR-WIN-008 | KANN | M3 | Grid-/Kachelansicht als Alternative zur Listenansicht. | Umschaltbar, Vorschau und Auswahl bleiben funktionsgleich. |

### 2.2 Navigation und Dateiliste

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-NAV-001 | MUSS | M1 | Verzeichnislisting asynchron, ohne blockierende I/O im Main-Thread. | UI bleibt bei 100k Einträgen und langsamen Mounts bedienbar. |
| FR-NAV-002 | MUSS | M1 | Navigation: hinein, hinaus, zum Home, zum Elternverzeichnis, zu einem beliebigen Pfad. | Alle Ziele per Tastatur und Breadcrumb erreichbar. |
| FR-NAV-003 | MUSS | M1 | History mit Vor/Zurück je Tab. | Verhalten entspricht Browser-History; kein Verlust bei Reload. |
| FR-NAV-004 | MUSS | M1 | Breadcrumb-Leiste und Pfad-Eingabe (Ctrl+L) mit Completion. | Ungültige Pfade erzeugen verständlichen Fehler, keinen Absturz. |
| FR-NAV-005 | MUSS | M1 | Versteckte Dateien ein-/ausblenden (Default: aus, wie Yazi). | Toggle wirkt sofort, Zustand pro Tab. |
| FR-NAV-006 | MUSS | M1 | Symlinks werden als solche erkannt und optional verfolgt; defekte Symlinks sind sichtbar und nicht klickbar-kaputt. | Defekter Link zeigt Ziel und Fehlerzustand. |
| FR-NAV-007 | MUSS | M1 | Cursor-Bewegung: hoch/runter, Seite, Anfang/Ende, erstes/letztes Element. | Konsistent mit Yazi-Default-Keymap. |
| FR-NAV-008 | MUSS | M1 | Verzeichnisse werden beim Betreten/Verlassen inkrementell nachgeladen (Streaming), nicht erst vollständig. | First Paint deutlich vor vollständigem Listing. |
| FR-NAV-009 | SOLL | M2 | Lesezeichen/Schnellzugriff (Home, Downloads, Papierkorb, Mounts, konfigurierbare Orte). | Seitenleiste und Command Palette greifen darauf zu. |
| FR-NAV-010 | SOLL | M2 | Verzeichnis-Watcher aktualisiert Listen bei externen Änderungen (debounced, ohne Cursor-Sprung). | Neue/gelöschte Datei erscheint binnen ~1 s; Cursor bleibt auf gleichem Eintrag. |
| FR-NAV-011 | KANN | M3 | „Zuletzt besucht“-Liste und Sprungliste. | – |

### 2.3 Auswahl, Visual Mode und Zwischenablage

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-SEL-001 | MUSS | M1 | Einzel- und Mehrfachauswahl (Ctrl/Shift, Toggle). | Auswahl bleibt bei Sortier-/Filterwechsel stabil (URL-basiert). |
| FR-SEL-002 | MUSS | M1 | Visual Mode mit Bereichsauswahl und Erweiterung. | Wie Yazi: Start, Bewegen, Ende, Aktion auf Bereich. |
| FR-SEL-003 | MUSS | M1 | „Alle auswählen“, „Auswahl aufheben“, „Auswahl umkehren“. | – |
| FR-SEL-004 | MUSS | M1 | Yank (Copy/Cut) mit sichtbarem Zustand in Statusleiste. | Copy/Cut mehrerer Dateien und Verzeichnisse möglich. |
| FR-SEL-005 | MUSS | M1 | Einfügen in aktuelles Verzeichnis inkl. Konfliktbehandlung. | Kein stilles Überschreiben. |
| FR-SEL-006 | MUSS | M1 | System-Clipboard-Integration: Text-URIs und GNOME-Copied-Files schreiben/lesen. | Paste in Nautilus/Files und umgekehrt funktioniert. |
| FR-SEL-007 | SOLL | M2 | Tab- und fensterübergreifendes Yank (Cross-Instance). | Copy in Instanz A, Paste in Instanz B. |
| FR-SEL-008 | SOLL | M2 | Drag & Drop innerhalb der App und aus/nach außen (GDK-DnD). | Interne Move-Semantik, externe Copy-Semantik, Modifier beachten. |
| FR-SEL-009 | KANN | M3 | Auswahl per Muster/Glob/Regex. | – |

### 2.4 Dateioperationen und Task-Manager

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-OPS-001 | MUSS | M1 | Kopieren von Dateien und Verzeichnissen rekursiv, mit Fortschritt und Cancel. | Abbruch hinterlässt keine halbe Zieldatei (Temp + atomisches Rename). |
| FR-OPS-002 | MUSS | M1 | Verschieben (rename auf gleichem FS, sonst Copy+Delete). | Kein Datenverlust bei Fehlern; Quelle bleibt bei Copy-Fehler erhalten. |
| FR-OPS-003 | MUSS | M1 | Löschen in den Freedesktop-Papierkorb; permanentes Löschen nur nach Bestätigung. | Trash-Datei erscheint im System-Papierkorb und ist wiederherstellbar. |
| FR-OPS-004 | MUSS | M1 | Erstellen: Datei, Verzeichnis (auch verschachtelt). | Namenskonflikte werden abgefangen. |
| FR-OPS-005 | MUSS | M1 | Umbenennen mit vollem Namen vorausgewählt; keine Endungs-Abschneidung. | Unicode und Leerzeichen bleiben erhalten. |
| FR-OPS-006 | MUSS | M1 | Konfliktdialog: Überspringen, Überschreiben, Umbenennen, „für alle“, Abbrechen. | Jede Option wirkt korrekt auf alle Folgekonflikte. |
| FR-OPS-007 | MUSS | M1 | Task-Manager: laufend/wartend/fehlgeschlagen/abgeschlossen, Fortschritt, Speed, ETA, aktueller Pfad, Log, Cancel, Retry. | Jeder Task ist abbrechbar; Cancel-Latenz < 200 ms. |
| FR-OPS-008 | MUSS | M1 | Warnung beim Beenden mit laufenden Tasks (warten/abbrechen/trotzdem beenden). | Kein stiller Abbruch laufender Schreibvorgänge. |
| FR-OPS-009 | MUSS | M1 | Fehler pro Datei werden gesammelt und im Task-Log angezeigt; ein Fehler stoppt den Gesamtjob nicht. | Teilweise fehlgeschlagene Jobs sind als solche erkennbar. |
| FR-OPS-010 | SOLL | M2 | Bulk-Rename (Muster, Nummerierung, Regex, Vorschau). | Vorschau zeigt alt → neu; Konflikte blockieren die Ausführung. |
| FR-OPS-011 | SOLL | M2 | Bulk-Create (mehrere Dateien/Ordner aus Liste/Muster). | – |
| FR-OPS-012 | SOLL | M2 | Symlink und Hardlink erstellen (relativ/absolut). | Zielauflösung korrekt; Fehler bei nicht unterstütztem FS. |
| FR-OPS-013 | SOLL | M2 | Rechte ändern (chmod) und Metadaten anzeigen (Größe, Zeiten, UID/GID, Inode, MIME). | Änderungen wirken sofort in der Liste. |
| FR-OPS-014 | SOLL | M2 | Metadaten (Zeiten, Rechte, xattrs wo möglich) bei Copy erhalten. | Vergleichstest mit `cp -a`-Erwartung. |
| FR-OPS-015 | KANN | M3 | Duplikat-Erkennung (Hash) und „Duplikate finden“. | – |

### 2.5 Sortieren, Filtern, Finden, Suchen

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-SORT-001 | MUSS | M1 | Sortierung nach Name, Größe, Änderungszeit, Typ/Endung; auf-/absteigend; Verzeichnisse zuerst (konfigurierbar). | Totale Ordnung, deterministisch, case-insensitiv konfigurierbar. |
| FR-SORT-002 | MUSS | M1 | Sortierung pro Tab, Default aus Config. | Neuer Tab übernimmt Default, bestehender behält eigene Wahl. |
| FR-FILT-001 | MUSS | M1 | Filter (Glob/Substring) auf sichtbare Einträge, ohne Verzeichnis neu zu lesen. | Filter ist idempotent und umkehrbar. |
| FR-FIND-001 | MUSS | M1 | Inkrementelles Finden in der Liste (nächster/vorheriger Treffer, Wrap-around optional). | Treffer werden hervorgehoben; Esc stellt Zustand wieder her. |
| FR-SRCH-001 | SOLL | M2 | Rekursive Suche im aktuellen Verzeichnis via `fd` (Default), mit Fallback auf internen Walker. | Erste Treffer < 300 ms bei 100k Dateien; Ergebnisliste streamt. |
| FR-SRCH-002 | SOLL | M2 | Inhaltssuche via `rg` (optional `rga` für Archive/PDF), konfigurierbare Argumente. | Treffer zeigen Datei, Zeile, Kontext; Sprung zur Zeile. |
| FR-SRCH-003 | SOLL | M2 | Flat-View der Suchtreffer mit Aktionen (öffnen, im Ordner zeigen, kopieren, löschen). | Aktionen wirken auf Treffer-URLs, nicht auf Liste. |
| FR-SRCH-004 | SOLL | M2 | Suche abbrechbar und mit Fortschrittsanzeige. | Cancel beendet Subprozess und räumt Zustand auf. |
| FR-SRCH-005 | KANN | M3 | Such-Historie und gespeicherte Suchen. | – |

### 2.6 Vorschau

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-PRV-001 | MUSS | M1 | Vorschau für Text/Code mit Syntax-Highlighting (GtkSourceView) und Größenlimit. | Große Dateien werden gekürzt und als gekürzt markiert. |
| FR-PRV-002 | MUSS | M1 | Vorschau für Bilder (PNG/JPEG/WebP/GIF/SVG), skaliert und seitenverhältnistreu. | Kein Flackern beim Hover-Wechsel; veraltete Ergebnisse werden verworfen. |
| FR-PRV-003 | MUSS | M1 | Vorschau für Verzeichnisse (kompakte Liste/Grid). | Zählt Einträge, zeigt Typen. |
| FR-PRV-004 | MUSS | M1 | Vorschau für JSON, Binärdateien (Hex) und unbekannte Typen (Metadaten + Icon). | Nie leere Fläche ohne Erklärung. |
| FR-PRV-005 | SOLL | M2 | PDF-Vorschau über `PdfRenderer`-Port (pdfium, Fallback `pdftoppm`), seitenweise. Poppler ist wegen GPL ausgeschlossen. | Erste Seite < 500 ms; Blättern möglich. |
| FR-PRV-006 | SOLL | M2 | Archiv-Vorschau (gestreamtes Listing via System-libarchive), ohne vollständiges Entpacken. | Einträge, Größen, verschachtelte Pfade sicher dargestellt; erste Einträge < 100 ms. |
| FR-PRV-007 | SOLL | M2 | Video-Vorschau (erster Frame, Dauer, Auflösung via GStreamer), Audio-Metadaten. | Fehlende GStreamer-Plugins führen zu sauberem Fallback. |
| FR-PRV-008 | MUSS | M1 | Preload der nächsten/vorherigen Dateien, abbrechbar, niedrige Priorität. | Kein Einfluss auf Tipp-/Scroll-Latenz. |
| FR-PRV-009 | MUSS | M1 | Persistenter Thumbnail-Cache mit Quota und `yz cache clear\|size`. | Cache-Key enthält URL, mtime, Größe, Config. |
| FR-PRV-010 | MUSS | M1 | Konfigurierbare Limits für Dateigröße, Pixel, Archiv-Einträge und Zeit. | Überschreitung erzeugt Hinweis, keinen Absturz. |
| FR-PRV-011 | SOLL | M2 | Eigene Previewer aus Lua und konfigurierbare Preview-Regeln. | Siehe FR-PLG-004. |
| FR-PRV-012 | KANN | M3 | Vorschau für Remote-Dateien mit Opt-in und Größenlimit. | – |

### 2.7 Öffnen, Opener und Shell

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-OPEN-001 | MUSS | M1 | Öffnen mit System-Default (GAppInfo) und „Öffnen mit …“-Dialog. | Mehrfachauswahl öffnet mehrere Dateien korrekt. |
| FR-OPEN-002 | MUSS | M1 | Yazi-Opener-Regeln: `%s`, `%S`, `%d`, `%h`, `%sN`, `%%`, `block`, `orphan`, `desc`, `for`. | Template-Expansion ist quoting-sicher (SEC-003). |
| FR-OPEN-003 | MUSS | M1 | „Immer öffnen mit“ schreibt eine User-Regel, ohne die Systemdatei zu verändern. | Regel überlebt Neustart und ist editierbar. |
| FR-OPEN-004 | SOLL | M2 | Shell-Kommando im aktuellen Verzeichnis ausführen; blockierende Prozesse mit Cancel. | Ausgabe/Exit-Code werden angezeigt. |
| FR-OPEN-005 | SOLL | M2 | Externes Terminal für interaktive Shell/Kommandos (konfigurierbar). | Fehlendes Terminal erzeugt klaren Hinweis. |
| FR-OPEN-006 | KANN | M3 | Optionales eingebettetes VTE-Widget. | – |

### 2.8 Keymap und Bedienung

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-KEY-001 | MUSS | M1 | Parser für Yazi-Notation: `a`, `<C-a>`, `<S-Tab>`, `<Enter>`, `<F1>`, `<D-…>`, Sequenzen. | Roundtrip-Tests für alle Default-Bindings. |
| FR-KEY-002 | MUSS | M1 | Kontexte `mgr`, `tasks`, `spot`, `pick`, `input`, `confirm`, `cmp`, `help`. | Falscher Kontext löst nicht aus. |
| FR-KEY-003 | MUSS | M1 | Aktionen mit Argumenten (`open --interactive`, `sort --by=size --reverse`, …). | Unbekannte Aktion/Argument erzeugt Diagnose, keinen Crash. |
| FR-KEY-004 | MUSS | M1 | `prepend_keymap`, `append_keymap`, Ersetzen, `noop`, `for = "linux"\|…`. | Merge-Semantik identisch zu Yazi für Default-Daten. |
| FR-KEY-005 | MUSS | M1 | Sequenzen mit Which-Key-Popover nach erster Taste; Timeout konfigurierbar. | `g g`, `c d` funktionieren; Esc bricht ab. |
| FR-KEY-006 | MUSS | M1 | Modale Eingabe (Normal/Insert/Visual) in Input-Widgets inkl. Wortbewegung, History, Undo/Redo, Completion. | Keymap-Controller ist im Textfeld deaktiviert, außer globalen Shortcuts. |
| FR-KEY-007 | MUSS | M1 | Konfliktprüfung beim Laden: doppelte Bindings, unbekannte Aktionen, TUI-only-Aktionen. | Diagnostics-Dialog listet Datei, Zeile, Problem. |
| FR-KEY-008 | MUSS | M1 | GTK-übliche Bedienung parallel: Kontextmenü, Toolbar, Command Palette (Ctrl+K), Hilfe (F1/`?`). | Jede Keymap-Aktion ist auch über die Palette auffindbar. |
| FR-KEY-009 | SOLL | M2 | Vollständige Yazi-Default-Keymap aufgelöst oder in `unsupported.toml` begründet. | Parity-Harness grün. |

### 2.9 Konfiguration, Theme und Icons

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-CFG-001 | MUSS | M1 | Liest `yazi.toml`, `keymap.toml`, `theme.toml`, `vfs.toml` aus `$XDG_CONFIG_HOME/yazi-gtk/`; `YAZI_CONFIG_HOME` wird respektiert. | Fehlende Dateien → Defaults ohne Fehler. |
| FR-CFG-002 | MUSS | M1 | Import-Assistent für bestehende `~/.config/yazi/`-Configs mit Vorschau. | Import ist optional, idempotent und überschreibt nichts ungefragt. |
| FR-CFG-003 | MUSS | M1 | App-Optionen in `yazi-gtk.toml` (`[gtk]`, `[window]`, `[cache]`, `[preview]`, `[keys]`). | Yazi-Dateien bleiben unverändert. |
| FR-CFG-004 | MUSS | M1 | Hot-Reload für Keymap/Theme/Preview-Regeln; letzte gültige Config bleibt bei Fehlern aktiv. | Fehler zeigen Zeile/Spalte; App bleibt bedienbar. |
| FR-CFG-005 | MUSS | M1 | Unbekannte/TUI-only Felder erzeugen Warnungen, keinen Abbruch. | Diagnostics-Dialog sammelt sie. |
| FR-CFG-006 | MUSS | M1 | `theme.toml`/`flavor.toml` werden zu GTK-CSS-Variablen; Dark/Light und System-Dark-Mode. | Theme-Wechsel ohne Neustart. |
| FR-CFG-007 | SOLL | M2 | `tmtheme.xml` → GtkSourceView-Style-Scheme; nicht abbildbare Attribute dokumentiert. | Code-Preview folgt Theme. |
| FR-CFG-008 | MUSS | M1 | Icon-Modi: GTK Symbolic (Default), Nerd Font (mit Font-Erkennung), Emoji. | Fehlende Nerd Font fällt sauber auf Symbolic zurück. |
| FR-CFG-009 | SOLL | M2 | Filetype-Regeln (MIME/URL/`is`) für Icons und Darstellung. | Regel-Priorität wie Yazi. |
| FR-CFG-010 | SOLL | M2 | Flavors installieren/auswählen (auch via Paketmanager). | Aktiver Flavor ist sichtbar und persistent. |

### 2.10 Session, Persistenz und Wiederherstellung

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-SES-001 | MUSS | M1 | Persistenz von Fenstergröße, Panel-Ratio, Sichtbarkeit, letztem Verzeichnis. | Neustart stellt Zustand wieder her. |
| FR-SES-002 | SOLL | M2 | Vollständiger Session-Restore: Tabs, CWDs, Cursor, Sortierung, Auswahl. | Restore ist abschaltbar und fehlerrobust (gelöschte Pfade). |
| FR-SES-003 | SOLL | M2 | Absturz-Wiederherstellung: letzter konsistenter Zustand, Hinweis an Nutzer. | Kein Endlos-Crashloop durch defekte Session. |
| FR-SES-004 | KANN | M3 | Benannte Sessions/Workspaces. | – |

### 2.11 Plugins und Erweiterbarkeit

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-PLG-001 | SOLL | M2 | Lua-Runtime (5.5) mit `init.lua`, Plugin-Verzeichnissen `plugins/<name>.yazi/`, `flavors/<name>.yazi/`. | `init.lua` wird beim Start ausgeführt; Fehler isoliert. |
| FR-PLG-002 | SOLL | M2 | Funktions-Plugins `entry(self, job)` inkl. `@sync`, Argumenten und Fehlerrückgabe. | Beispiel-Plugin aus Yazi-Doku läuft. |
| FR-PLG-003 | SOLL | M2 | `ya.*`-Subset: `emit`, `sync`, `dbg`, `err`, `notify`, `confirm`, `input`, `pick`, `readable_size`, `target_family`, `user_name`, `group_name`, `host_name`, `highlight`, Cache-/Preview-Helfer. | Nicht unterstützte Funktion liefert klaren Fehler. |
| FR-PLG-004 | SOLL | M2 | Previewer `peek(job)`/`seek(job)` mit Display-Listen oder Bild-/Dateiverweis. | Einfacher Yazi-Previewer funktioniert ohne Ratatui. |
| FR-PLG-005 | SOLL | M2 | Preloader `preload(job)` mit Cache-Ergebnissen. | Ergebnisse erscheinen in der Vorschau. |
| FR-PLG-006 | KANN | M3 | Deklarative GTK-UI-API (`ui.box`, `ui.label`, `ui.image`, `ui.list`, `ui.button`). | Kein roher GTK-Zugriff aus Lua. |
| FR-PLG-007 | SOLL | M2 | Timeouts, Abbruch und Fehlerisolation für Plugins. | Fehlerhaftes Plugin crasht die App nicht. |
| FR-PLG-008 | SOLL | M3 | Paketmanager `yz pkg add\|delete\|list\|install\|upgrade` im Yazi-`package.toml`-Format. | Lockfile, Revision und Hash werden geprüft. |
| FR-PLG-009 | KANN | M3 | GUI-Verwaltung für Plugins und Flavors. | – |

### 2.12 VFS, Remote und Mounts

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-VFS-001 | MUSS | M1 | Einheitlicher `Url`-Typ für lokale Pfade und spätere Schemata (`sftp://`, `smb://`, `trash://`). | Operationen sind scheme-aware; Dateinamen bleiben `OsString`. |
| FR-VFS-002 | SOLL | M2 | `vfs.toml`-Format mit `[sftp.name]`; Credentials via Agent, Key oder Passwort-Prompt. | Passwörter erscheinen nie im Log. |
| FR-VFS-003 | SOLL | M2 | GVfs-Schemata (smb, ftp, webdav, mtp, …) über GIO. | Remote-Listing ist async und abbrechbar. |
| FR-VFS-004 | SOLL | M2 | SFTP über `russh`/`russh-sftp` mit Fortschritt, Retry, Offline-Zuständen. | Verbindungsabbruch erzeugt klaren Fehlerzustand. |
| FR-VFS-005 | SOLL | M2 | Mount-Manager über `GVolumeMonitor`/UDisks2: Mount, Unmount, Eject, Orte-Seitenleiste. | Mounts erscheinen/verschwinden live. |
| FR-VFS-006 | KANN | M3 | rclone-Integration für Cloud-Ziele. | – |
| FR-VFS-007 | SOLL | M2 | Remote-Preview nur on demand und mit Limit. | Ohne Opt-in keine großen Downloads. |

### 2.13 DDS, CLI und Systemintegration

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-DDS-001 | MUSS | M1 | Single-Instance über GApplication; CLI öffnet Pfad/Tab in laufender Instanz. | Zweiter Aufruf erzeugt kein zweites Fenster (außer `--new-window`). |
| FR-DDS-002 | SOLL | M2 | DDS-Server im App-Prozess, Unix-Socket `$XDG_RUNTIME_DIR/yazi-gtk/`, Rechte `0600`, versionierter Handshake. | Fremde Nutzer können nicht verbinden. |
| FR-DDS-003 | SOLL | M2 | Publish/Subscribe, persistente `@`-Topics, `yz pub`/`yz pub-to`, `yz emit`/`yz emit-to`. | Nachrichten erreichen nur autorisierte Instanzen. |
| FR-DDS-004 | SOLL | M2 | Eingebaute Events: `cd`, `hover`, `rename`, `bulk-rename`, `@yank`, `move`, `trash`, `delete`, `theme`. | Events sind dokumentiert und stabil. |
| FR-CLI-001 | MUSS | M1 | `yz [PATH]` öffnet die App; `--cwd-file`, `--chooser-file` werden geschrieben. | Dateien enthalten den erwarteten Pfad. |
| FR-CLI-002 | SOLL | M2 | `yz cache clear\|size`, `yz doctor` (Versionen, Backends, Config-Fehler). | `doctor` liefert ohne GUI verwertbare Diagnose. |
| FR-CLI-003 | SOLL | M2 | `--client-id`, `--local-events`, `--remote-events`, `--new-window`, `--debug`. | Optionen sind dokumentiert und getestet. |
| FR-SYS-001 | MUSS | M1 | `.desktop`-Datei, App-Icon, AppStream-Metainfo; öffnet Verzeichnisse via `inode/directory`. | App erscheint im GNOME-App-Grid. |
| FR-SYS-002 | SOLL | M2 | Kontextmenü-Eintrag „In Yazi GTK öffnen“ in anderen Dateimanagern. | – |
| FR-SYS-003 | KANN | M3 | XDG-Portal-Backend für `org.freedesktop.portal.FileChooser`. | – |
| FR-SYS-004 | SOLL | M2 | Git-Integration über `git`-CLI: Statusmarker, Stage/Unstage, Diff-Preview. | Kein libgit2 nötig; fehlendes Git → Feature aus. |
| FR-SYS-005 | KANN | M3 | Desktop-Benachrichtigung bei langen Tasks im Hintergrund. | – |

### 2.14 Archive

| ID | Prio | Ms | Anforderung | Abnahme |
|---|---|---|---|---|
| FR-ARC-001 | SOLL | M2 | Archive extrahieren (zip, tar, 7z, …) über 7-Zip mit Fortschritt/Cancel. | Zip-Slip und absolute Pfade werden abgewiesen. |
| FR-ARC-002 | SOLL | M2 | Archiv erstellen aus Auswahl (Format konfigurierbar). | Ergebnis ist mit `7z t`/`tar tf` prüfbar. |
| FR-ARC-003 | SOLL | M2 | Passwortgeschützte Archive: Prompt, kein Logging des Passworts. | Falsches Passwort → klarer Fehler. |

---

## 3. Nichtfunktionale Anforderungen

### 3.1 Performance

| ID | Prio | Anforderung | Abnahme |
|---|---|---|---|
| NFR-PERF-001 | MUSS | Kaltstart bis sichtbares Fenster < 500 ms (SSD), warm < 250 ms. | Messung im CI-Smoke, Median über 10 Läufe. |
| NFR-PERF-002 | MUSS | 10k Einträge bis First Paint < 100 ms; 100k < 400 ms, danach inkrementell. | Benchmark-Fixture. |
| NFR-PERF-003 | MUSS | Scrollen bei 100k Einträgen mit 60 fps, keine Ruckler > 16 ms. | Frame-Zeiten im Profiling. |
| NFR-PERF-004 | MUSS | Keine blockierende I/O und keine Dateisystem-Stat-Serien auf dem Main-Thread. | Code-Review + `tracing`-Warnungen im Debug-Build. |
| NFR-PERF-005 | MUSS | Main-Thread-Arbeit pro Frame < 8 ms. | Profiling. |
| NFR-PERF-006 | SOLL | Copy-Durchsatz ≥ 90 % von `cp` auf demselben FS. | Benchmark. |
| NFR-PERF-007 | SOLL | Cancel-Latenz < 200 ms. | Automatisierter Test mit großem Copy. |
| NFR-PERF-008 | SOLL | Idle-Speicher < 150 MB; bei 100k Einträgen < 300 MB. | heaptrack/Massif. |
| NFR-PERF-009 | SOLL | Text-Preview < 50 ms (Cache-Miss, kleine Datei), Bild < 250 ms, PDF-Seite < 500 ms. | Benchmark. |
| NFR-PERF-010 | SOLL | Erste Suchtreffer < 300 ms bei 100k Dateien. | Benchmark mit `fd`. |
| NFR-PERF-011 | MUSS | Fortschritts-Updates auf ~10 Hz gedrosselt. | Kein UI-Flooding bei Massenoperationen. |

### 3.2 Zuverlässigkeit und Datenintegrität

| ID | Prio | Anforderung | Abnahme |
|---|---|---|---|
| NFR-REL-001 | MUSS | Keine Datenverlust-Bugs: Copy über Temp+rename, Move ohne Teillöschung, Delete nur nach Bestätigung. | Integrationstests inkl. Abbruch/Fehler-Injection. |
| NFR-REL-002 | MUSS | Abstürze oder Plugin-Fehler beschädigen weder Nutzerdaten noch Config. | Config wird atomisch geschrieben; letzte gültige Config bleibt. |
| NFR-REL-003 | MUSS | Fehler werden dem Nutzer verständlich angezeigt (Toast/Dialog/Log), nie still verschluckt. | Fehler-Injection-Tests. |
| NFR-REL-004 | SOLL | Wiederaufnahme nach Absturz ohne Datenverlust; Session-Restore fehlerrobust. | – |
| NFR-REL-005 | SOLL | Verhalten bei vollem Datenträger, fehlenden Rechten, Offline-Remote und defekten Symlinks ist definiert und getestet. | – |

### 3.3 Sicherheit

| ID | Prio | Anforderung | Abnahme |
|---|---|---|---|
| SEC-001 | MUSS | Keine Shell-Injection über Dateinamen, URLs oder Plugin-Argumente; korrektes Quoting und `--`-Trennung. | Tests mit `$(…)`, `;`, Backticks, Newlines, Unicode. |
| SEC-002 | MUSS | Archiv-Extraktion verhindert Zip-Slip, absolute Pfade, Symlink-Escapes. | Fuzzing + gezielte Fixtures. |
| SEC-003 | MUSS | Template-Expansion in Openers ist quoting-sicher und dokumentiert. | Property-/Unit-Tests. |
| SEC-004 | MUSS | DDS-Socket nur für den Besitzer (`0600`), keine Remote-Binds, Peer-Credentials prüfen. | Integrationstest mit zweitem Nutzer. |
| SEC-005 | MUSS | Passwörter/Secrets werden nie geloggt; optionale Speicherung nur via libsecret. | Log-Scan im Test. |
| SEC-006 | MUSS | Parser für Bilder/PDF/Archive laufen in Workern mit Limits, Timeouts und Fehlerisolation. | Fuzzing, Crash-Freiheit bei korrupten Dateien. |
| SEC-007 | SOLL | Plugins laufen mit Nutzerrechten; Installation zeigt Warnung; Flatpak grenzt zusätzlich ein. | Dokumentiert und im UI sichtbar. |
| SEC-008 | SOLL | `cargo audit`/`cargo deny` ohne kritische Findings im Release. | CI. |

### 3.4 Bedienbarkeit und Barrierefreiheit

| ID | Prio | Anforderung | Abnahme |
|---|---|---|---|
| UX-001 | MUSS | Alle Kernfunktionen sind ohne Maus erreichbar; jede Aktion über Command Palette auffindbar. | Tastatur-only-Durchlauf. |
| UX-002 | MUSS | Sichtbarer Fokus, ausreichende Kontraste, High-Contrast-Unterstützung. | Screenshot-Golden-Tests Hell/Dunkel/HC. |
| UX-003 | MUSS | Screenreader-freundliche Namen/Rollen für Liste, Panels, Dialoge, Status. | AT-SPI-Prüfung. |
| UX-004 | MUSS | Destruktive Aktionen sind klar als solche erkennbar und bestätigungspflichtig, wenn nicht rückgängig. | – |
| UX-005 | SOLL | Undo für Rename/Create/Trash (soweit sicher möglich), mindestens Rückgängig-Hinweis. | – |
| UX-006 | SOLL | Fortschritt und Fehler sind auch bei langen Operationen sichtbar, ohne den Arbeitsfluss zu blockieren. | – |
| UX-007 | SOLL | UI-Sprache Deutsch und Englisch, RTL-Vorbereitung (KANN). | i18n-Katalog, keine hartkodierten Strings. |
| UX-008 | SOLL | Reduzierte Bewegung/Animationen respektieren Systemeinstellung. | – |

### 3.5 Portabilität, Build und Wartbarkeit

| ID | Prio | Anforderung | Abnahme |
|---|---|---|---|
| NFR-PORT-001 | MUSS | Linux primär; Wayland und X11 werden getestet. | CI-/Smoke-Matrix. |
| NFR-PORT-002 | MUSS | GTK **4.14+**, libadwaita **1.5+**, Rust **1.92+** (MSRV, via rustup). | Build auf Ubuntu 24.04 (GTK 4.14) und Arch. |
| NFR-PORT-003 | SOLL | Arch-PKGBUILD und Flatpak-Manifest in M3; `.deb` optional. | Installierbar und startbar. |
| NFR-PORT-004 | SOLL | Reproduzierbare Builds; dokumentierte Build-Abhängigkeiten. | – |
| NFR-MAINT-001 | MUSS | `cargo fmt --check`, `clippy -D warnings`, Tests, Docs in CI grün. | CI. |
| NFR-MAINT-002 | MUSS | Kernlogik (`yzg-core`) ohne GTK testbar; UI ist Projektion des Zustands. | Unit-Tests ohne Display. |
| NFR-MAINT-003 | MUSS | Öffentliche APIs dokumentiert; ADRs für Architekturentscheidungen. | `cargo doc` ohne Warnungen. |
| NFR-MAINT-004 | SOLL | Yazi-Version gepinnt; Kompatibilitätsgrenzen dokumentiert. | `COMPATIBILITY.md`. |

### 3.6 Internationalisierung und Lokalisierung

| ID | Prio | Anforderung | Abnahme |
|---|---|---|---|
| NFR-I18N-001 | MUSS | Keine hartkodierten nutzersichtbaren Strings; gettext-Katalog. | `msgfmt --check`. |
| NFR-I18N-002 | MUSS | Unicode inkl. NFC/NFD, Emoji, RTL-Dateinamen korrekt anzeigen und unverändert operieren. | Fixture-Tests. |
| NFR-I18N-003 | SOLL | Datums-/Größenformat nach Locale; Größen binär/dezimal konfigurierbar. | – |

---

## 4. Parity-Matrix (Yazi → Yazi GTK)

Status: **geplant** für alle Zeilen; wird ab M1 durch den Parity-Harness
maschinell geprüft. „Ersatz“ = bewusst andere, native Umsetzung (P3).

| Yazi-Fähigkeit | Stufe | Status | Umsetzung / Anforderung |
|---|---|---|---|
| Verzeichnisnavigation, History, Tabs | P0 | geplant | FR-NAV-*, FR-WIN-* |
| Auswahl, Visual Mode, Yank | P0 | geplant | FR-SEL-* |
| Copy/Move/Delete/Trash/Rename/Create | P0 | geplant | FR-OPS-* |
| Task-Manager mit Fortschritt/Cancel | P0 | geplant | FR-OPS-007/008 |
| Sortieren/Filter/inkrementelles Finden | P0 | geplant | FR-SORT-*, FR-FILT-*, FR-FIND-* |
| Vorschau Text/Bild/Ordner/JSON/Binär | P0 | geplant | FR-PRV-001…004 |
| Opener-Regeln, „Öffnen mit“ | P0 | geplant | FR-OPEN-* |
| Keymap inkl. Sequenzen/Which-Key | P0 | geplant | FR-KEY-* |
| Yazi-Configs, Theme, Icons | P0 | geplant | FR-CFG-* |
| System-Clipboard, DnD | P0 | geplant | FR-SEL-006/008 |
| Suche (`fd`/`rg`/`rga`), Flat-View | P1 | geplant | FR-SRCH-* |
| Bulk-Rename, Bulk-Create | P1 | geplant | FR-OPS-010/011 |
| Archive extrahieren/erstellen | P1 | geplant | FR-ARC-* |
| Shell/Prozesse | P1 | geplant | FR-OPEN-004/005 |
| PDF/Video/Audio-Vorschau | P1 | geplant | FR-PRV-005/007 |
| Session-Restore | P1 | geplant | FR-SES-002 |
| DDS, `yz pub`/`emit` | P1 | geplant | FR-DDS-* |
| VFS: GVfs/SFTP, Mounts | P1 | geplant | FR-VFS-* |
| Lua: Funktion/Previewer/Preloader | P1 | geplant | FR-PLG-001…005 |
| Git-Integration | P1 | geplant | FR-SYS-004 |
| Flavors, tmTheme | P1 | geplant | FR-CFG-007/010 |
| Plugin-/Flavor-Paketmanager | P2 | geplant | FR-PLG-008 |
| UI-Plugins | P2 | geplant | FR-PLG-006 (neue GTK-API) |
| rclone/Cloud | P2 | geplant | FR-VFS-006 |
| Dateiauswahl-Portal | P2 | geplant | FR-SYS-003 |
| i18n, Flatpak/Pakete, A11y-Politur | P2 | geplant | NFR-*, UX-* |
| Kitty/Sixel/Überzug/Chafa | P3 | **Ersatz** | `GdkTexture`/`GtkPicture` |
| OSC 52 / xclip / wl-copy | P3 | **Ersatz** | GDK-Clipboard |
| Terminal-DnD-Protokoll | P3 | **Ersatz** | GDK-DnD |
| CSI u / Terminal-Tastatur | P3 | **Ersatz** | GDK-Events |
| `suspend` / Job-Control | P3 | **Ersatz** | externes Terminal / VTE optional |
| Ratatui-UI-Plugins (roher Buffer) | P3 | **Ersatz** | deklarative GTK-UI-API |

**Nicht unterstützte Aktionen** werden in `unsupported.toml` geführt:

```toml
# Beispiel
[[item]]
id = "suspend"
kind = "action"
reason = "Job-Control ist im Terminal sinnvoll, in einer GTK-App nicht anwendbar."
replacement = "Fenster minimieren / externes Terminal"
```

---

## 5. Globale Abnahmekriterien (Definition of Done)

Eine Anforderung gilt als erfüllt, wenn **alle** Punkte zutreffen:

1. Implementierung vorhanden und durch Unit-/Integrationstest abgedeckt.
2. Abnahmekriterium dieser Anforderung nachweisbar erfüllt.
3. Keine blockierende I/O auf dem Main-Thread.
4. Fehlerfälle erzeugen eine verständliche Meldung und keinen Absturz.
5. Tastatur- **und** Mausbedienung funktionieren (sofern anwendbar).
6. Keymap-Hilfe/Command Palette und Doku sind aktualisiert.
7. Bei Yazi-Bezug: im Parity-Harness vorhanden oder in `unsupported.toml`
   begründet.

### 5.1 Meilenstein-Exit-Kriterien

| Meilenstein | Exit |
|---|---|
| **M0** | Spike-Report mit Messwerten (GtkListView 10k/100k/500k, Preview-Backends, Keymap-Parser, Scheduler); Entscheidungen aus Plan §8 bestätigt; Wireframes. |
| **M1** | Alle **MUSS/M1**-Anforderungen erfüllt; 50k-Dateien flüssig; keine Datenverlust-Bugs in Integrationstests; Arch-Paket installierbar; Tastatur-only-Durchlauf besteht. |
| **M2** | Alle **SOLL/M2**-Anforderungen erfüllt oder begründet verschoben; Parity-Harness: alle Yazi-Default-Keybindings aufgelöst, alle Default-Opener/Previewer vorhanden. |
| **M3** | 1.0-Kriterien: alle verbleibenden SOLL erfüllt, Flatpak/Pakete, i18n, A11y-Audit, Security-Audit, reproduzierbare Builds, dokumentierte Kompatibilitätsgrenzen. |
| **M4** | Stabilisierung und Wartungsprozess; optional Windows/macOS/Cloud. |

---

## 6. Teststrategie (Bezug)

Die vollständige Strategie steht in [`PLAN.md`](./PLAN.md), Abschnitt 5.
Anforderungsrelevant sind insbesondere:

- **Unit:** Reducer, Keymap-Parser, Sortierung, Filter, Config-Merge, Templates.
- **Integration:** Copy/Move/Trash/Symlink/Rechte/Unicode/Konflikte, Scheduler-Cancel.
- **Property:** totale Ordnung, Filter-Idempotenz, Template-/Parser-Roundtrips.
- **UI-Smoke:** Xvfb/Weston-Headless, Tastaturnavigation, Golden-Screenshots.
- **Parity-Harness:** Yazi-Default-Configs gegen Implementierung + `unsupported.toml`.
- **Performance:** Criterion, Startup, heaptrack, CI-Budgets.
- **Fuzzing/Security:** Configs, Keymap, Templates, Archivpfade, Bild-/PDF-Eingaben, IPC.

---

## 7. Entscheidungen

**Bestätigt am 2026-11-05** (Details und Konsequenzen:
[ADR-0001](./adr/0001-grundsatzentscheidungen.md)):

| # | Frage | Entscheidung |
|---|---|---|
| 1 | Stack | Rust + gtk4-rs 0.11 + libadwaita |
| 2 | Name | Arbeitstitel „Yazi GTK“ (`yzg`), Markenprüfung vor M3 |
| 3 | Config | Eigenes Verzeichnis + Import aus `~/.config/yazi/` |
| 4 | Plugin-Parität | Funktional kompatibel + neue deklarative GTK-UI-API |
| 5 | Plattformen | Linux first (Wayland/X11) |
| 6 | Yazi-Crates | M0-Spike für `yazi-fs`/`yazi-vfs`/`yazi-dds` |
| 7 | M1-Preview | Text/Bild/Ordner/JSON/Binär; PDF/Archiv/Video in M2 |
| 8 | Lizenz | MIT mit Attribution |

Noch offen (nicht M1-blockierend): endgültiger Produktname, Flatpak-App-ID,
Cache-Quota im Detail, Feature-Gates für GTK-Versionen über 4.14.

---

## 8. Glossar

| Begriff | Bedeutung |
|---|---|
| **Yank** | Kopieren/Ausschneiden von Dateien in der App (nicht das System-Clipboard allein). |
| **Opener** | Regel, die festlegt, womit eine Datei geöffnet wird. |
| **Previewer / Preloader** | Plugin bzw. Provider, der Vorschau erzeugt bzw. vorlädt. |
| **DDS** | Yazis Inter-Instanz-Nachrichtensystem (Publish/Subscribe). |
| **VFS** | Virtuelles Dateisystem, das lokale und Remote-Schemata vereinheitlicht. |
| **Parity-Harness** | Automatisierter Test, der Yazi-Defaults gegen die Implementierung prüft. |
| **`unsupported.toml`** | Begründete Liste bewusst nicht umgesetzter Yazi-Fähigkeiten. |
| **P0–P3** | Paritätsstufen (Kern, Profi, Ökosystem, Terminal-spezifisch). |
