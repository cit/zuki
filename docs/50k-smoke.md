# 50k-/5k-Smoke-Test: `read_directory_incremental` mit `LISTING_BATCH = 300`

Datum: 2026-11-05 · Umgebung: Xvfb (`DISPLAY=:99`, 1400×900×24), `GDK_BACKEND=x11` · Build: `cargo build --release` (dieser Stand: M1 mit Miller-Columns-Smoke)

## Fixture

```
/tmp/yzg-stress/
├── 50k/                       50 000 reguläre Dateien  file_00000.dat .. file_49999.dat
├── 5k/                        5 000 Einträge gemischt
│   ├── subdir_alpha/ subdir_zulu/       (2 Verzeichnisse)
│   ├── broken_link                      → /nonexistent/nowhere
│   ├── link_big_50m  link_big_10m_a/b   → ../5k-targets/* (sparse-Dateien 10/50 MiB via dd)
│   ├── img_0000.png .. img_0199.png     (200 leere Bild-Dummies)
│   └── doc_00000.txt .. doc_04793.txt   (4 794 leere Dateien)
└── 5k-targets/                Symlink-Ziele (70 MiB apparent)
```

Fixtures erzeugt mit `touch`-Schleifen + `dd seek=… count=0` (sparse). Erstellung 50k: ~24 s.

## Testaufbau

Zwei Ebenen (Ebenen getrennt, weil ein reines App-Messfenster den FS-Teil nicht unterscheiden kann):

1. **FS-Ebene:** `crates/yzg-fs/examples/prof.rs` (temporär, danach entfernt) ruft `read_directory_incremental` direkt auf und misst Zeit & Reihenfolge des Finalbatches. Zusätzlich simuliert der Modus `--ui-sim` exakt das Verhalten des UI-Handlers (`ListStore::remove_all` + `n` Appends pro Batch), jedoch **ohne laufende GTK-Eventloop** – isoliert also die reine Store-Kostenfunktion.
2. **App-Ebene:** `yzg --path … --smoke-ms N` unter Xvfb. Als Diagnosepunkt diente
   `eprintln!` am Ende von `Controller::on_worker_message` (`done == true`). Für die Auswertung wurde außerdem die Prozess-CPU-Zeit (`/proc/<pid>/stat`) verfolgt.

## Ergebnisse

### FS-Ebene (Release, Durchschnitt zweier Läufe)

| Verzeichnis | Erster Batch (n = 300) | Letzter Batch / `done` | Batches gesamt | Final sortiert? |
|---|---|---|---|---|
| `5k` (gemischt) | 0,62 ms | **9,9 ms** gesamt | 18 | ✅ dirs-first + case-insensitiv |
| `50k` | 0,61 ms | **292 ms** gesamt | 168 | ✅ lexikographisch (`file_00000` … `file_49999`) |

**Sortierung korrekt (Schritt 3):** Der ungeordnete Zwischenbatch folgt `readdir`-Reihenfolge (`first batch lexicographic=false`), der Finalbatch ist dagegen vollständig sortiert (Verzeichnisse zuerst, danach `sort_entries`-Semantik). Beim 5k-Fixture z. B. `subdir_alpha, subdir_zulu, broken_link, doc_00000.txt … img_0199.png, link_big_10m_a, link_big_10m_b, link_big_50m`.

### App-Ebene (unter Xvfb)

| Lauf | Ergebnis |
|---|---|
| **5k, Release, `--smoke-ms 3000`** | Smoke-Exit nach **13,6 s** Wall-Clock (davon **2,81 s** allein im `refresh_list` des Finalbatches). Statuszeile: `5000 entries` ✓, Preview + Elternspalte korrekt, Fenstergröße unter Xvfb `columns=0/0/0` (nicht gemappt), sonst alles plausibel. |
| **50k, Debug, `--smoke-ms 8000`** | Nach >120 s kein Smoke-Report, kein Exit (Exit 143 via Timeout). CPU dauerhaft auf 1 Kern, ~770 MB RSS, 59 Threads. |
| **50k, Release, `--smoke-ms 8000`** | Nach >200 s **kein** `yzg-smoke`-Report, kein App-Quit (Exit 124 via Timeout). Status-Zeile `"50000 entries"` **nicht** erreicht, `apply_event` vermutlich noch nicht vollendet oder der Main-Loop steckt in `refresh_list`. |

## Bewertung

- **FS-Pfad ist unkritisch:** 50k Einträge liegen in <300 ms vollständig auf der Platte-Seite, sortiert und inkrementell. Das Batching selbst funktioniert wie spezifiziert.
- **Show-stopper im UI:** `Controller::on_worker_message` behandelt **jeden** der 167 Zwischenbatches als komplettes Verzeichnis-Reload und baut dabei den `gio::ListStore` von 0 neu auf → O(n²) in der Anzahl Appends (≈ 167 × Ø 25 000 Einträge ≈ 4,2 M `BoxedAnyObject`-Allokationen plus GTK-Signalisierung). Zusätzlich startet jeder Batch `request_preview()` und bläht die interne Message-Queue auf. Dass der Smoke-Timer (`glib::timeout_add_local_once`) erst nach 8 s NIE feuert, zeigt: Der Main-Loop ist während des gesamten Fensters in `refresh_list`/Selection-Sync blockiert.
- Erwartbar wäre (aus dem `ui-sim`-Modus): Alle Store-Befüllungen zusammen ~1,87 s CPU in Release – in der echten App schlägt zusätzlich die Eventloop-Verarbeitung pro Batch (Paint-/Selection-Signale, Crossfade) zu, sodass der 50k-Fall deutlich über 60 s kippt.

## Konsequenz / Vorschlag (nicht umgesetzt)

- Zwischenbatches nicht mehr über vollständiges `refresh_list` einsortieren, sondern **nur den Finalbatch** (oder Coalescing: UI-Refresh erst, wenn kein weiterer `DirectoryBatch` im Channel liegt).
- Ggf. `gio::ListStore::splice` statt `remove_all` + N×`append`.
- `request_preview()` nur nach `done` auslösen (spart ebenfalls Queue-Druck).

## Reproduktion

```sh
# Fixtures (Shell-Loop oder schneller via python3/bash+xargs):
mkdir -p /tmp/yzg-stress/{50k,5k}
cd /tmp/yzg-stress/50k && for i in $(seq 0 49999); do : > file_$(printf %05d $i).dat; done

# App-Smoke unter Xvfb:
Xvfb :99 -screen 0 1400x900x24 &
DISPLAY=:99 GDK_BACKEND=x11 ./target/release/yzg --path /tmp/yzg-stress/50k --smoke-ms 8000
```
