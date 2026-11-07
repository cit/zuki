# Wireframes und UX-Flows

- **Status:** Entwurf für M0/M1
- **Datum:** 2026-11-05
- **Bezug:** [`PLAN.md`](PLAN.md) §3.6–3.8, [`REQUIREMENTS.md`](REQUIREMENTS.md),
  [`ADR-0001`](adr/0001-grundsatzentscheidungen.md)

## 1. Grundsätze

1. **Tastatur-first, Maus gleichwertig.** Jede Aktion ist per Tastatur
   erreichbar; jede per Maus erreichbare Aktion hat ein sichtbares Gegenstück
   in Kontextmenü, Toolbar oder Command Palette.
2. **Ein aktiver Fokus.** Es gibt immer genau eine aktive Fläche: Eltern-,
   aktuelles Panel, Vorschau, ein Dialog oder ein Overlay. Die Statusleiste
   zeigt den Modus, der Fokusring ist deutlich sichtbar.
3. **Keine unsichtbaren Modi.** Jeder Zustand (Visual, Find, Search, Task,
   Which-Key) hat eine sichtbare Anzeige und eine definierte Esc-Stufe.
4. **Yazi-Semantik bleibt erhalten.** Tasten, Sequenzen, Kontexte und
   Aktionen folgen der Yazi-Keymap (siehe
   [`SPIKE-REPORT-keymap.md`](SPIKE-REPORT-keymap.md)). GTK-übliche Shortcuts
   kommen nur dort hinzu, wo Yazi keine Entsprechung hat.
5. **Sofortiges Feedback.** Jede Eingabe erzeugt innerhalb eines Frames eine
   sichtbare Reaktion: Cursor bewegen, Auswahl markieren, Spinner erst nach
   150 ms, Fehler als Banner/Toast statt stillem Nichtstun.
6. **Nichts blockiert.** Listing, Preview, Suche und Dateioperationen laufen
   außerhalb des UI-Threads und sind abbrechbar.

## 2. Fensterregionen

```
┌────────────────────────────────────────────────────────────────────────────┐
│ A  Tabs: [yazi-gtk ×] [Downloads ×] [+]           B  Pfad / Suche  C  ⋮  │
├──────────────────┬──────────────────────────────────┬──────────────────────┤
│ D  Eltern         │ E  Aktuelles Verzeichnis         │ F  Vorschau          │
│                   │                                  │                      │
│  📁 src/          │  📁 src/                         │  ┌────────────────┐  │
│  📄 Cargo.toml    │  📄 Cargo.toml                   │  │ Code / Bild /  │  │
│▸ 📁 docs/         │▸ 📄 README.md                   │  │ PDF / Archiv / │  │
│  📄 README.md     │  📄 LICENSE                      │  │ Video / Ordner │  │
│                   │  …                               │  └────────────────┘  │
│                   │                                  │  Metadaten           │
├──────────────────┴──────────────────────────────────┴──────────────────────┤
│ G  NORMAL  3/42  ausgewählt 2  kopiert 1  │ ⠋ Kopieren 42 % 12,3 MB/s │ 644 │
├─────────────────────────────────────────────────────────────────────────────┤
│ H  (optional) Which-Key-Popover, Banner, Filterzeile, Suchtreffer            │
└─────────────────────────────────────────────────────────────────────────────┘
```

| Region | Inhalt | GTK-Komponente |
|---|---|---|
| A | Tabs, neuer Tab, Tab-Übersicht | `AdwTabView` + `AdwTabBar` |
| B | Breadcrumb, umschaltbar zur Pfadeingabe, Suchfeld | `GtkBox` + `GtkEntry`, `GtkSearchEntry` |
| C | Hauptmenü, Ansicht, Einstellungen | `GtkMenuButton` + `GMenu` |
| D | Elternverzeichnis, aktueller Ordner hervorgehoben; Klick springt in ein Verzeichnis | `GtkListView` + `SingleSelection` |
| E | Aktuelles Verzeichnis (Cursor, Auswahl, Visual) | `GtkListView` |
| F | Vorschau + Metadaten + Aktionen | `GtkStack`, `GtkScrolledWindow`, `GtkPicture`, `GtkSourceView` |
| G | Modus, Position, Auswahl, Yank, Task, Rechte | `GtkBox` + `GtkLabel` + `GtkProgressBar` |
| H | Kontextabhängige Overlays | `GtkPopover`, `AdwBanner`, `AdwToastOverlay` |

**Fokusreihenfolge:** D → E → F → B → A → G. `Tab`/`Shift+Tab` wechselt nur
zwischen Panels, wenn keine Sequenz aktiv ist; in Yazi-Kontexten bleibt `Tab`
für `spot` reserviert. Panels werden primär mit `h`/`l` und den
Panel-Aktionen gewechselt.

## 3. Wireframe: Hauptfenster (breit, ≥ 1200 px)

```
┌────────────────────────────────────────────────────────────────────────────┐
│ [yazi-gtk ×] [Downloads ×] [+]                    ~/Projekte/yazi-gtk  🔍 ⋮ │
├──────────────────┬──────────────────────────────────┬──────────────────────┤
│ ~/Projekte       │ ~/Projekte/yazi-gtk              │ README.md            │
│                  │                                  │ ──────────────────── │
│  📁 Standard…    │  📁 .github/                     │ # Yazi GTK           │
│  📁 docs/        │  📁 docs/                        │                      │
│  📁 yazi-gtk   ▸ │  📁 spikes/                      │ Ein nativer GTK4-    │
│  📁 zola         │  📄 .gitignore                   │ Dateimanager …       │
│                  │▸ 📄 Cargo.toml                   │                      │
│                  │  📄 README.md                    │ ──────────────────── │
│                  │  📄 LICENSE                      │ 4,2 KiB · 2026-11-05 │
│                  │                                  │ Text · UTF-8 · LF   │
├──────────────────┴──────────────────────────────────┴──────────────────────┤
│ NORMAL  8/42  ausgewählt 0  kopiert 0                    │ 644  cit users   │
└────────────────────────────────────────────────────────────────────────────┘
```

**Visuelle Semantik**

| Zustand | Darstellung |
|---|---|
| Cursor | gefüllte Zeile in Akzentfarbe, Text kontrastreich |
| Auswahl | zusätzliche Checkbox/Fläche + Zähler in der Statusleiste |
| Hover | dezente Hintergrundaufhellung, kein Cursor-Sprung |
| Fokus | 2-px-Ring um das aktive Panel, nie nur Farbe allein |
| Verzeichnis | Icon + Name, Größe als „–“, Zähler optional |
| Symlink | Name + `→ Ziel`, broken link rot |
| Fehlende Rechte | Schloss-Icon, Aktionen im Kontextmenü deaktiviert |

**Live-Verhalten:** Hover über einer Zeile setzt den Preview-Kandidaten nach
40 ms Debounce; Cursor-Bewegung per Tastatur lädt sofort (kein Debounce).
Veraltete Ergebnisse werden verworfen, sobald der Cursor weiterwandert.

## 4. Wireframe: schmale Fenster

**800–1199 px:** Eltern-Panel wird eingeklappt; ein Breadcrumb zeigt den
Elternpfad. `H`/`L` wechselt weiterhin logisch, die Animation entfällt.

```
┌──────────────────────────────────────────────────────────────┐
│ [yazi-gtk ×] [+]                        ~/Projekte/…     🔍 ⋮ │
├──────────────────────────────┬───────────────────────────────┤
│ AKTUELL                      │ VORSCHAU                      │
│  📁 .github/                 │  README.md                    │
│  📁 docs/                    │  # Yazi GTK                   │
│▸ 📁 spikes/                  │  Ein nativer GTK4-…           │
│  📄 Cargo.toml               │                               │
├──────────────────────────────┴───────────────────────────────┤
│ NORMAL  3/42  ausgewählt 0                     │ 644  cit users │
└──────────────────────────────────────────────────────────────┘
```

**< 800 px:** Vorschau wird zum Overlay (`F` oder `Tab`-Aktion „Vorschau“).
Das Overlay schließt mit `Esc`, `F` oder Klick außerhalb. Die Dateiliste
behält den Fokus; das Overlay ist nicht modal für Tastatur-Navigation.

## 5. Wireframe: Which-Key

Nach der ersten Taste einer Sequenz klappt am unteren Fensterrand eine Karte
auf (460 px breit, `GtkRevealer`, `SlideUp`, 140 ms). Sie liegt über der
Statusleiste, blockiert keine Eingabe und verschwindet bei Timeout
(M1: 3 s) oder `Esc`.
Dieselbe Fläche wird später von Command Palette und Kontextaktionen genutzt.

```
┌──────────────────────────────────────────────────────────────┐
│                                                              │
│  Dateiliste                                                  │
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

- Quelle der Einträge: `Keymap::resolve()` aus dem Keymap-Spike, in
  Bindungsreihenfolge (erster Treffer gewinnt); die eigene
  `~/.config/yazi/keymap.toml` ist bereits eingemischt.
- Anzeige: nächste Taste und Beschreibung (`desc`, sonst die Aktion).
  Mehrzeilige Sequenzen werden in M1 auf die jeweils nächste Taste reduziert.
- Bei mehr als ca. 8 Fortsetzungen scrollt die Liste (max. 300 px hoch).
- `noop`-Slots erscheinen nicht; bei exakter Bindung oder Fehleingabe wird
  die Karte sofort ausgeblendet.

## 6. Wireframe: Command Palette

Aufruf: `Ctrl+K` (GTK-Ebene, in allen Kontexten frei) oder Menü „Befehl
ausführen“. Die Palette durchsucht Aktionen, Konfigurationseinträge,
Verzeichnisse und Tabs; sie ersetzt keine Yazi-Aktionen, sondern macht sie
auffindbar.

```
┌──────────────────────────────────────────────────────────────┐
│  > _                                                         │
│  ─────────────────────────────────────────────────────────── │
│  Aktionen                                                    │
│  ⇥ Neuen Tab öffnen                              Ctrl+T      │
│  ⇥ Verzeichnis wechseln…                         Ctrl+L      │
│  ⇥ Vorschau ein-/ausblenden                      F            │
│  ⇥ Task-Manager öffnen                           Ctrl+Shift+T │
│  Orte                                                        │
│  ⇥ ~/Downloads                                               │
│  ⇥ ~/Projekte/yazi-gtk                                       │
└──────────────────────────────────────────────────────────────┘
```

- Fuzzy-Suche über Titel, Aliase und Tastenbelegung; Tastenkürzel werden
  rechts angezeigt.
- `Enter` führt aus, `Shift+Enter` führt aus und schließt nicht (für
  wiederholte Aktionen), `Esc` schließt.
- Nicht verfügbare Aktionen (fehlende Rechte, kein Plugin, TUI-only) werden
  ausgegraut mit Grund im Tooltip angezeigt.
- Die Palette listet auch deaktivierte/überschriebene Yazi-Bindings mit
  Herkunft, damit Konfigurationsfehler sichtbar werden.

## 7. Wireframe: Task-Manager

Aufruf: `Ctrl+Shift+T`, Klick auf die Task-Anzeige in der Statusleiste oder
Menü. Nicht modal für das Hauptfenster; Dateioperationen laufen weiter.

```
┌────────────────────────────────────────────────────────────────────┐
│  Aufgaben                                                    [×]  │
│  ──────────────────────────────────────────────────────────────── │
│  ⠋ Kopieren  42 %   12,3 MB/s   0:07 verbleibend      [Abbrechen] │
│     ~/Downloads/… → ~/Projekte/… (1.234 Dateien)                   │
│  ⠋ Suchen   „foo“   3.412 Treffer                     [Abbrechen] │
│  ✓ Entpacken   archive.zip → ~/tmp        vor 2 Min.   [Details]  │
│  ✗ Löschen  3 Dateien                     Fehler       [Details]  │
├────────────────────────────────────────────────────────────────────┤
│  [Alle abbrechen]                         [Abgeschlossene leeren] │
└────────────────────────────────────────────────────────────────────┘
```

- Gruppierung: laufend, wartend, abgeschlossen, fehlgeschlagen.
- Fortschritt mit determinate/indeterminate `GtkProgressBar`; Text nennt
  Quelle, Ziel und Anzahl.
- Abbrechen ist kooperativ: laufende Datei wird zu Ende geschrieben, dann
  sauber gestoppt; Teilergebnisse werden berichtet.
- Fehler öffnen einen Detaildialog mit Pfad, Fehlercode und „Im Terminal
  öffnen“/„Erneut versuchen“.
- Task-Einträge verschwinden nicht sofort, damit Fehler lesbar bleiben.

## 8. Dialoge

### 8.1 Umbenennen / Erstellen / Suchen

```
┌──────────────────────────────────────────────────────┐
│  Umbenennen                                          │
│  ──────────────────────────────────────────────────  │
│  Neuer Name:                                         │
│  ┌────────────────────────────────────────────────┐  │
│  │ README.md                                     │  │
│  └────────────────────────────────────────────────┘  │
│  ⚠ Der Name ist bereits vergeben.                    │
│                                                      │
│                          [Abbrechen]  [Umbenennen]  │
└──────────────────────────────────────────────────────┘
```

- Eingabefeld startet mit markiertem Basisnamen ohne Endung.
- Live-Validierung: leer, ungültige Zeichen, Namenskonflikt, zu langer Name.
- `Enter` bestätigt, `Esc` bricht ab; Fehler verschieben den Fokus nicht.
- Bulk-Rename nutzt einen eigenen Editor mit Vorschau (M2).

### 8.2 Löschen / Überschreiben

```
┌──────────────────────────────────────────────────────┐
│  3 Dateien in den Papierkorb verschieben?            │
│  ──────────────────────────────────────────────────  │
│  • report.pdf                                        │
│  • bild.png                                          │
│  • und 1 weiteres Element                            │
│                                                      │
│  ☐ Endgültig löschen (nicht wiederherstellbar)       │
│                                                      │
│                            [Abbrechen]  [Löschen]    │
└──────────────────────────────────────────────────────┘
```

- Standard ist Papierkorb; endgültiges Löschen erfordert eine zusätzliche
  Bestätigung (Checkbox + Button-Text „Endgültig löschen“).
- Bei Konflikten (Copy/Move): „Überschreiben“, „Überspringen“, „Umbenennen“,
  „Für alle“, „Abbrechen“. Standardfokus liegt auf „Abbrechen“.
- Gefährliche Aktionen sind nie der Default-Button.

### 8.3 Passwortgeschütztes Archiv

- Dialog nennt Archivname und Anzahl verschlüsselter Einträge.
- Passwortfeld mit „Anzeigen“-Toggle; Passwort wird nie geloggt.
- Falsches Passwort: Fehler im Dialog, erneuter Versuch ohne Verlust der
  Eingabe.

### 8.4 Konfigurationsdiagnose

```
┌──────────────────────────────────────────────────────────────────┐
│  Konfiguration geladen – 2 Warnungen                        [×]  │
│  ─────────────────────────────────────────────────────────────── │
│  ⚠ keymap.toml: unbekannte Aktion „shell --blok“        [Öffnen] │
│  ⚠ theme.toml: Farbe „fg.activ“ unbekannt              [Öffnen] │
│                                                                  │
│  Die App läuft mit den übrigen Einstellungen weiter.             │
│                                            [Diagnose kopieren]   │
└──────────────────────────────────────────────────────────────────┘
```

- Warnungen erscheinen als `AdwBanner` über der Dateiliste, nicht als
  blockierender Dialog; Details im Dialog.
- Fehler beim Hot-Reload lassen die alte Konfiguration aktiv.

## 9. Kontextmenü

Rechtsklick auf eine Datei:

```
┌──────────────────────────────┐
│ Öffnen                  Enter│
│ Öffnen mit…                  │
│ ──────────────────────────── │
│ Ausschneiden             x   │
│ Kopieren                 y   │
│ Einfügen                 p   │
│ Verknüpfung erstellen    -   │
│ ──────────────────────────── │
│ Umbenennen               r   │
│ In den Papierkorb        d   │
│ ──────────────────────────── │
│ Pfad kopieren            c p │
│ Im Terminal öffnen       t   │
│ Eigenschaften            :   │
└──────────────────────────────┘
```

- Einträge sind deaktiviert, wenn die Aktion nicht anwendbar ist, mit Grund
  im Tooltip.
- Das Menü zeigt dieselben Tastenkürzel wie die Keymap; Änderungen an der
  Keymap aktualisieren das Menü.
- Rechtsklick auf einen nicht ausgewählten Eintrag setzt zuerst Cursor und
  Auswahl auf diesen Eintrag.

## 10. UX-Flows

### F1 – Navigation mit Live-Vorschau

1. Nutzer startet in `~/`; die Liste zeigt das Verzeichnis, Cursor auf dem
   ersten Eintrag. Die linke Spalte zeigt den Inhalt des Elternverzeichnisses
   mit `~/` hervorgehoben.
2. `j`/`k` oder Pfeiltasten bewegen den Cursor; die Vorschau wird nach
   40 ms Debounce aktualisiert.
3. `l`/`Enter` betritt ein Verzeichnis, `h` geht zum Elternverzeichnis.
   History wird pro Tab geführt; `H`/`L` springt in der History.
4. Während des Ladens zeigt die Vorschau einen Platzhalter mit Dateiname und
   Abbrechen-Hinweis; nach 150 ms erscheint ein Spinner.
5. Ein schneller Wechsel verwirft alte Ergebnisse; es gibt kein Flackern und
   keinen falschen Dateiinhalt.

**Fehler:** Nicht lesbares Verzeichnis → Zeile mit Schloss + Banner
„Keine Berechtigung“; Vorschau zeigt Metadaten statt leerer Fläche.

### F2 – Kopieren und Einfügen mit Konflikt

1. `Space` markiert Dateien (Auswahl bleibt beim Scrollen erhalten).
2. `y` kopiert, `x` schneidet aus; die Statusleiste zeigt „kopiert 2“.
3. Zielverzeichnis öffnen, `p` fügt ein.
4. Existiert der Zielname, erscheint der Konfliktdialog mit „Überschreiben /
   Überspringen / Umbenennen / Für alle / Abbrechen“.
5. Der Task erscheint in der Statusleiste; der Task-Manager ist per
   `Ctrl+Shift+T` erreichbar.
6. Nach Abschluss: Toast „3 Dateien kopiert“ mit „Rückgängig“ (nur wenn
   sicher) und „Im Ziel anzeigen“.

**Abbruch:** `Esc` im Task-Manager oder „Abbrechen“ stoppt nach der aktuellen
Datei; bereits kopierte Dateien bleiben, der Bericht nennt die Grenze.

### F3 – Umbenennen

1. `r` öffnet den Inline-Editor über der Zeile (nicht modal), Basisname
   markiert.
2. `Enter` bestätigt, `Esc` verwirft, `Tab` springt zur nächsten Datei.
3. Konflikt → Fehlertext unter dem Feld, Fokus bleibt im Feld.
4. Erfolg → Cursor bleibt auf der umbenannten Datei, Undo-Eintrag für die
   Session.

### F4 – Löschen

1. `d` öffnet den Löschdialog (Papierkorb).
2. `Enter` bestätigt; bei mehreren Dateien zeigt der Dialog die Anzahl und
   die ersten Namen.
3. Endgültiges Löschen nur über die Checkbox; der Button wechselt Text und
   Farbe.
4. Erfolg → Toast mit „Rückgängig“ (Papierkorb), Fehler → Task-Details.

### F5 – Suchen und Filtern

Drei klar getrennte Ebenen:

| Ebene | Aufruf | Verhalten |
|---|---|---|
| Find im Panel | `/` | markiert Treffer im sichtbaren Verzeichnis, `n`/`N` springt |
| Filter | `f` (Yazi) | reduziert die sichtbare Liste, Statusleiste zeigt Filter |
| Globale Suche | `s`/`S` | startet `fd`/`rg` als Task, Treffer in neuem Tab/Panel |

- Die globale Suche ist streamend: erste Treffer nach < 300 ms, Rest
  inkrementell; `Esc` bricht ab und behält die bisherigen Treffer.
- Ein Klick auf einen Treffer öffnet den Elternordner mit Cursor auf der
  Datei; die Vorschau zeigt den Trefferkontext.

### F6 – Command Palette

1. `Ctrl+K` öffnet die Palette, Fokus im Suchfeld.
2. Tippen filtert fuzzy; die erste Aktion ist vorausgewählt.
3. `Enter` führt aus und schließt; die Statusleiste bestätigt die Aktion.
4. Unbekannte/unavailable Aktionen werden mit Grund angezeigt, nicht
   versteckt.

### F7 – Task-Lebenszyklus

```
queued → running → (done | failed | cancelled)
             │
             └─ cancel requested → running (aktuelles Element) → cancelled
```

- Jeder Task hat ID, Typ, Quelle, Ziel, Fortschritt, Startzeit, Fehler.
- Die Statusleiste zeigt den ältesten laufenden Task; weitere als „+2“.
- Fehler bleiben sichtbar, bis sie bestätigt oder geleert werden.
- Beim Beenden mit laufenden Tasks: Dialog „Abbrechen und beenden /
  Im Hintergrund weiterlaufen lassen / Zurück“.

### F8 – Konfigurationsfehler

1. Beim Start lädt die App Preset + User-Config; der Keymap-Parser liefert
   Diagnosen statt abzubrechen.
2. Warnungen erscheinen als Banner; die App läuft mit den gültigen Teilen.
3. „Öffnen“ springt zur Zeile in `keymap.toml` (GTK-Editor oder
   `xdg-open`).
4. Hot-Reload bei Dateiänderung: bei Fehler bleibt die alte Config aktiv,
   Banner nennt den Fehler.

### F9 – Öffnen mit

1. `o` öffnet mit dem Default-Opener, `O` öffnet den Picker.
2. Der Picker listet Opener-Regeln (Yazi-kompatibel) und
   `GAppInfo`-Anwendungen, gruppiert nach „Empfohlen“ und „Alle“.
3. „Immer öffnen mit“ schreibt eine User-Regel und zeigt die geänderte
   `opener.toml` im Toast an.
4. Fehlt die Anwendung: klarer Fehler + „Andere Anwendung wählen“.

### F10 – Drag & Drop

1. Ziehen aus der Liste startet einen DnD mit Datei-URIs; Ziele sind Panels,
   Tabs, Lesezeichen und externe Apps.
2. Internes Drop auf ein Panel fragt bei Konflikten wie F2; `Shift` = Move,
   `Ctrl` = Copy, sonst Standard (Config).
3. Drop auf einen Tab wechselt den Tab und fügt dort ein.
4. Abbrechen mit `Esc` oder Drop außerhalb; keine halben Kopien.

### F11 – Sitzung und Beenden

1. Beim Beenden werden Tabs, CWD, Cursor, Sortierung und Auswahl gespeichert
   (Session-Datei, versioniert).
2. Beim Start wird die Session wiederhergestellt, fehlende Pfade werden
   übersprungen und gemeldet.
3. Laufende Tasks verhindern ein stilles Beenden (F7).
4. Absturz: Beim nächsten Start wird die letzte Session angeboten, nicht
   automatisch geladen, wenn sie als unsauber markiert ist.

## 11. Interaktionsdetails

### Maus

| Geste | Wirkung |
|---|---|
| Einfacher Klick | Cursor setzen, Auswahl ersetzen |
| `Ctrl`+Klick | Auswahl umschalten |
| `Shift`+Klick | Bereich auswählen |
| Doppelklick | Öffnen (Datei) / Betreten (Verzeichnis) |
| Mittelklick | Im neuen Tab öffnen |
| Rechtsklick | Kontextmenü, Cursor auf Ziel |
| Ziehen | DnD (F10) |
| Scrollen | Liste scrollen, Vorschau nur bei Fokus in der Vorschau |

In der Elternspalte springt ein einfacher Klick direkt in das angeklickte
Verzeichnis; Dateien dort sind keine Navigationsziele. Das aktuelle `cwd`
bleibt in dieser Spalte markiert.

### Esc-Hierarchie

1. laufende Sequenz/Which-Key abbrechen,
2. Overlay/Palette/Dialog schließen,
3. Visual/Find/Filter beenden,
4. laufenden Task abbrechen (nur im Task-Kontext),
5. Auswahl aufheben.

Die Reihenfolge ist kontextabhängig und wird in der Statusleiste als Hinweis
angezeigt („Esc: Filter löschen“).

### Tastatur-Ergänzungen zur Yazi-Keymap

Nur dort, wo Yazi keine Entsprechung hat; alle sind in
`yazi-gtk.toml` überschreibbar und kollidieren nicht mit den Yazi-Defaults
(`<C-f>`, `<C-b>`, `<C-u>`, `<C-d>`, `<C-a>`, `<C-r>`, `<C-s>`, `<C-c>`,
`<C-z>` sind belegt):

| Taste | Aktion |
|---|---|
| `Ctrl+K` | Command Palette |
| `Ctrl+L` | Pfadeingabe fokussieren |
| `Ctrl+Shift+F` | globale Suche |
| `Ctrl+T` / `Ctrl+W` | neuer Tab / Tab schließen |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | nächster / vorheriger Tab |
| `Ctrl+Shift+T` | Task-Manager |
| `Ctrl+,` | Einstellungen |
| `F1` | Hilfe/Shortcuts |

### Übergänge beim Verzeichniswechsel

Umgesetzt: dezenter Crossfade der mittleren Spalte (140 ms). Zwei
Listenflächen liegen in einem `GtkStack`; beim Verzeichniswechsel wird die
inaktive Fläche unsichtbar neu befüllt und anschließend per
`StackTransitionType::Crossfade` eingeblendet. Der alte Inhalt bleibt bis
zum Umschaltmoment stehen. Kein Finder-Zoom: Der würde einen Snapshot der
alten Liste, eine skalierte Textur und einen eigenen Overlay-Layer
benötigen und kollidiert mit dem inkrementellen Listing sowie dem
Tastatur-Fokus.

- Nur der Spalteninhalt animiert, nicht das gesamte Fenster.
- Cursor/Selektion bleiben während der Animation bedienbar; der Fokus
  wandert bei Bedarf auf die neue Listenfläche.
- `GtkStack` respektiert `gtk-enable-animations` bzw.
  `prefers-reduced-motion` und schaltet den Übergang dann ab.
- Die beiden Flächen lassen sich später für Tabs oder Preview-Übergänge
  wiederverwenden.

### Lade- und Fehlerzustände

| Situation | Darstellung |
|---|---|
| Verzeichnis lädt | erste Einträge sofort, Rest inkrementell, keine Vollmaske |
| Vorschau lädt | Dateiname + Typ + Spinner nach 150 ms |
| Vorschau zu groß | „Vorschau deaktiviert (Limit: …)“ + „Trotzdem laden“ |
| Keine Rechte | Schloss + Banner, Aktionen deaktiviert |
| Leeres Verzeichnis | „Dieser Ordner ist leer“ + „Datei erstellen“ |
| Kein Treffer | Suchbegriff + „Filter löschen“ |
| Backend fehlt | „PDF-Unterstützung nicht verfügbar“ + „Mit Systemprogramm öffnen“ |

## 12. Barrierefreiheit

- Jede Zeile hat einen zugänglichen Namen aus Dateiname, Typ und Größe; die
  Vorschau bekommt eine Zusammenfassung („Bild, 6000 × 4000“).
- Fokus ist nie nur farblich markiert (Ring + Kontrast).
- Alle Aktionen haben Tastenkürzel und sind über die Palette erreichbar.
- `prefers-reduced-motion`: keine Panel-Animationen, keine Puls-Effekte.
- High-Contrast: eigene Theme-Variante; Symbolfarben erfüllen 3:1.
- Screenreader-Ansagen für Task-Start/-Ende/-Fehler, nicht für jede
  Fortschrittsaktualisierung (Drosselung auf 10 s).
- Mindesttrefferflächen 24 × 24 px; Skalierung bis 200 % ohne Abschneiden.
- Dialoge sind fokussiert, `Esc` schließt, der Fokus kehrt zum Auslöser
  zurück.

## 13. Offene Punkte (Nutzer tests in M1)

1. Doppelklick zum Öffnen vs. reine Tastatur-Yazi-Nutzer – optional
   abschaltbar?
2. Soll die Vorschau bei jedem Cursor-Schritt oder nur bei Hover/Tab-Wechsel
   laden? Aktuell: Tastatur sofort, Maus mit 40 ms Debounce.
3. Drei Panels vs. zwei Panels als Default auf 13″-Displays.
4. Position des Which-Key-Popovers (Statusleiste vs. Cursor).
5. Task-Manager als Dialog vs. Seitenleiste bei vielen parallelen Tasks.
6. Umgang mit sehr langen Dateinamen in der Statusleiste (Ellipsize vs.
   Tooltip).
