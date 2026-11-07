# Spike-Report: Keymap-Parser

- **Meilenstein:** M0
- **Datum:** 2026-11-05
- **Status:** abgeschlossen
- **Code:** [`spikes/keymap-parser/`](../spikes/keymap-parser/) (Wegwerf-Code)
- **Frage:** Lässt sich Yazi 26.9.1s Keymap-Datenmodell (Notation, Sequenzen,
  Merge-Regeln, Which-Key) vollständig in Rust abbilden, und wie kommt man von
  GTK-Key-Events verlustfrei hinein?

## 1. Aufbau

Der Spike ist bewusst unabhängig vom späteren Produkt:

- **Kern** (`src/key.rs`, `src/action.rs`, `src/config.rs`) hängt nur von
  `bitflags`, `serde`, `toml` und `thiserror` ab – kein GTK, kein Tokio.
- **CLI** (`src/main.rs`) lädt Preset und optionale User-Keymap, gibt
  Statistiken, Diagnosen, Action-Inventar und Which-Key-Auflösungen aus.
- **Fixture** ist die unveränderte Preset-Keymap aus Yazi v26.9.1
  (SHA-256 `6308baf2…f2f6b46`, siehe
  [`fixtures/NOTICE.md`](../spikes/keymap-parser/fixtures/NOTICE.md)).
- **17 Integrationstests** laufen gegen die echte Preset-Datei, nicht gegen
  synthetische Mini-Keymaps.
- **Abgleich mit der Quelle:** Die Merge- und Plattform-Semantik wurde
  zusätzlich direkt gegen `yazi-config` aus v26.9.1 geprüft
  (`keymap/section.rs`, `keymap/chord.rs`, `platform.rs`), nicht nur gegen die
  Dokumentation.

## 2. Datenmodell

| Typ | Bedeutung |
|---|---|
| `Modifiers` | Bitflags für `C-`, `A-`, `S-`, `D-` (Super) |
| `Key` | Zeichen, Sondertasten, `F1..F24` |
| `KeyEvent` | Taste + Modifier, kanonisch normalisiert |
| `Action` | Name + quoting-sicher tokenisierte Argumente |
| `Binding` | Chord (1..n Tasten) + 1..n Actions + Beschreibung + Herkunft |
| `Context` | `mgr`, `tasks`, `spot`, `pick`, `input`, `confirm`, `cmp`, `help` |
| `TargetOs` | `all`, `linux`, `macos`, `windows`, `android`, `unix` |
| `BindingSource` | `preset`, `prepend`, `replace`, `append` für Diagnosen |
| `Keymap` | Kontext → Bindings, plus `resolve()` und `duplicates()` |

Die Auflösung liefert exakte Treffer **und** mögliche Fortsetzungen. Damit ist
Which-Key ohne zweite Datenstruktur möglich; die Reihenfolge entspricht der
Bindungsreihenfolge und damit Yazi (erster Treffer gewinnt).

## 3. Abdeckung der echten Yazi-Keymap

| Metrik | Wert |
|---|---:|
| Kontexte | 8 |
| Bindings | 254 |
| davon Sequenzen | 35 |
| einzelne Tastendrücke (Chord-Tasten) | 289 |
| eindeutige Aktionen | 58 |
| Multi-Action-Bindings | 19 |
| doppelte Chords im Preset | 0 |

Verteilung: `mgr` 116, `tasks` 12, `spot` 15, `pick` 10, `input` 68,
`confirm` 12, `cmp` 11, `help` 10.

Alle 46 unterschiedlichen `<…>`-Notationen des Presets werden geparst, insgesamt
120 verschiedene Tasten-Tokens. Sequenzen wie `g g`, `m s`, `c C` und `, m`
werden als Chord-Arrays korrekt zusammengesetzt.

## 4. Abgeglichene Yazi-Semantik

Gegen die Quelle verifiziert und im Spike umgesetzt:

1. **`keymap` ersetzt** die Basis des Kontexts; die übrigen Kontexte bleiben
   unangetastet.
2. **`prepend_keymap` überschreibt** Preset-Bindings, **`append_keymap` füllt
   nur freie Slots**. Ein Append auf eine bereits belegte Taste wird verworfen,
   statt einen doppelten Eintrag zu erzeugen.
3. **Slot = erste zwei Tasten** einer Sequenz. Yazi vergleicht beim
   Überschreiben nicht den ganzen Chord, sondern nur diesen Dispatch-Slot.
4. **`run = "noop"` entbindet** eine Taste: Der Slot wird entfernt, der
   Noop-Eintrag selbst bleibt nicht in der Keymap.
5. **`for`** kennt `all`, `linux`, `macos`, `windows`, `android`, `unix`;
   `unix` schließt Linux/macOS/Android ein, nicht Windows. Fehlt `for`, gilt
   `all`.
6. **`on` und `run`** akzeptieren String oder String-Array. Mehrere `run`-Einträge
   werden der Reihe nach ausgeführt.
7. **Action-Argumente** werden mit einfachen und doppelten Anführungszeichen
   sowie Backslash-Escapes tokenisiert; die Anzeige quotet wieder korrekt.

### Bewusste Abweichungen

| Thema | Yazi 26.9.1 | Spike / Produktentscheidung | Grund |
|---|---|---|---|
| `<S-a>` | bleibt `<S-a>` und ist vom Terminal-Event `A` verschieden | wird zu `A` kanonisiert | GTK liefert `A`; sonst wäre die Bindung unerreichbar |
| `on = "ab"` | nimmt stillschweigend `a` | Fehler, Bindung wird mit Warnung übersprungen | Tippfehler sichtbar machen |
| Ungültige User-Bindung | gesamte Datei schlägt fehl | Bindung wird übersprungen, Rest lädt | Editor bleibt benutzbar |
| `for = ["macos", "linux"]` | Schema/Quelle erlaubt nur einen String | Array als Erweiterung akzeptiert | kompaktere Configs, abwärtskompatibel |
| Zusatznamen wie `<lt>`, `<Bslash>` | nicht vorhanden | akzeptiert | Lesbarkeit, Superset |
| Modifier-Reihenfolge | `D-C-A-S` | `D-C-A-S` (angeglichen) | identische Anzeige |

## 5. GTK-Anbindung (Keyval-Mapping)

Der Spike enthält eine GTK-freie Abbildung zwischen `KeyEvent` und
GDK-Keyvals (`to_keyval` / `from_keyval`):

- druckbare Zeichen: Unicode-Codepoint als Keyval, oberhalb `0xff` mit
  Präfix `0x01000000`;
- Sondertasten: `0xff08` Backspace … `0xff63` Insert, `0xffff` Delete,
  `F1 = 0xffbe`;
- **Shift+Tab** kommt auf X11/Wayland als `ISO_Left_Tab` (`0xfe20`) an und wird
  auf `<S-Tab>` normalisiert;
- unbekannte Keyvals liefern `None` statt einer geratenen Taste.

**Roundtrip:** Alle 289 Tastendrücke des Presets werden nach Keyval und zurück
gewandelt und sind bitgenau gleich. Zusätzlich getestet: `€` (Unicode-Präfix),
`<S-Tab>` über `ISO_Left_Tab`, Ablehnung ungültiger Codepoints.

## 6. Messwerte

| Metrik | Wert |
|---|---:|
| Preset parsen (Release, inkl. 254 Bindings) | **0,99 ms/op** |
| Durchsatz | ~1.015 Ops/s |
| Testlauf (17 Tests, Debug) | 0,01 s |
| Fixture-Größe | 21,7 KiB |

Die Ladezeit fällt beim App-Start einmal an und ist unkritisch. Sie wurde mit
`--bench-load 5000` auf dem Entwicklungsrechner gemessen (nicht statistisch
abgesichert).

## 7. Tests

Abgedeckt sind:

- Notation: Einzelzeichen, Modifier, `S-`-Kanonisierung, `<C-[>`, `<C-->`,
  `<Space>`, `<F12>`, Unicode;
- Fehlerfälle: leer, mehrere Zeichen, unbekannte Namen, fehlende Taste;
- Action-Tokenizer inkl. Quotes, Escapes und Fehlern;
- vollständiges Preset (8 Kontexte, 254 Bindings, 35 Sequenzen, 58 Aktionen);
- Sequenzauflösung, Multi-Action, Which-Key-Fortsetzungen in Preset-Reihenfolge;
- Merge: Prepend, Append, Replace, Kombination aller drei, OS-Filter,
  `all`/`unix`, `noop`, ungültige Bindings, unbekannte Kontexte;
- Keyval-Roundtrip über alle Preset-Tasten.

## 8. Offene Punkte für das Produkt

1. **Action-Registry:** Der Parser validiert Syntax, nicht ob eine Aktion
   existiert. Im Produkt muss eine Registry (Name → Handler, Argument-Schema)
   unbekannte Aktionen beim Laden melden.
2. **GTK-Ereignisse:** `GtkEventControllerKey` liefert Keyval + Modifier, aber
   Layout-/IM-Eigenheiten (AltGr, Compose, Dead Keys, Caps Lock) müssen in M1
   auf Sway und X11 real geprüft werden. Der Spike zeigt nur die reine
   Keyval-Abbildung.
3. **Key-Repeat:** Für gehaltene Pfeiltasten muss `key-pressed` mit
   Wiederholung akzeptiert werden; `key-released` darf keine Aktion auslösen.
4. **Which-Key-UI:** Die Daten sind vorhanden; Darstellung als `GtkPopover`
   mit Gruppen und Desc-Radix muss noch entworfen werden (Wireframes).
5. **Lua-Keymaps:** Dynamische Änderungen zur Laufzeit (`ya.keymap`-API) sind
   nicht Teil des Spikes und gehören zur Plugin-Phase.
6. **Diagnose-UI:** Der Parser liefert strukturierte Diagnosen; im Produkt
   braucht es eine sichtbare Liste (Konfigurationsfehler-Dialog).

## 9. Empfehlung

Das Modell aus `config.rs` wird als `yzg-config`-Crate in den Workspace
übernommen, ergänzt um Action-Registry und Konfigurationsdiagnose. Die
Keyval-Abbildung wandert in die UI-Schicht (`yzg-ui`), damit der Kern GTK-frei
bleibt. Die Fixture bleibt als Regressionstest erhalten; bei jedem
Yazi-Versionssprung wird sie aktualisiert und die Zählwerte im Test angepasst.
