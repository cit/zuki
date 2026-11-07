# Spike-Report: `GtkListView`-Skalierung

- **Meilenstein:** M0
- **Datum:** 2026-11-05
- **Status:** abgeschlossen
- **Code:** [`spikes/listview-perf/`](../spikes/listview-perf/) (Wegwerf-Code)
- **Frage:** Trägt `GtkListView` einen Dateimanager mit 10k/100k/500k Einträgen,
  oder braucht es ein eigenes virtualisiertes Widget?

## 1. Aufbau

Der Spike baut ein `GtkListView` mit `GtkStringList` als Modell und
`GtkSignalListItemFactory` mit einfachen `GtkLabel`-Zeilen (eine Zeile pro
Datei, Ellipsize am Ende). Kein Icon, keine MIME-Erkennung, keine
Mehrfachauswahl-Darstellung, keine Asynchronität – bewusst die günstigste
realistische Zeile, um die Obergrenze des Widgets zu messen.

Gemessen wird:

| Metrik | Erhebung |
|---|---|
| `first_tick_ms` | Prozessstart bis zum ersten `GtkWidget::add_tick_callback`-Tick (näherungsweise First Paint) |
| `model_build_ms` | Aufbau der `GString`-Liste und `GtkStringList` |
| `rss` | `VmRSS` aus `/proc/self/status` am Ende |
| `fps` | Tick-Callbacks während 3 s programmatischem Scrollen / 3 s |
| Frame-Lücken | p95/p99 und Anzahl > 16,7 ms bzw. > 33,3 ms |

Der Tick-Callback wird nach dem First Paint entfernt und erst zum Scrollen
wieder registriert, damit die App im Leerlauf keine Frames anfordert.

## 2. Umgebung

| Komponente | Wert |
|---|---|
| System | Arch Linux, Kernel 7.2.14, AMD Ryzen 7 PRO 7840U, 30 GiB RAM |
| Session | Sway (Wayland), 60-Hz-Ausgabe, Radeon 780M |
| GTK | 4.24.1 |
| Rust | 1.95.0 |
| Crates | gtk4 0.11.5, glib 0.22.10 |
| Build | `cargo build --release`, `debug = 1` |
| Fenster | 1000 × 700 |
| Vergleich | Xvfb 1280×1024, `GDK_BACKEND=x11`, Software-Rendering (Mesa llvmpipe) |

Jede Konfiguration wurde einmal gemessen; die Werte sind Größenordnungen, keine
statistisch belastbaren Benchmarks.

## 3. Ergebnisse – Wayland (GPU)

| Einträge | Modellaufbau | First Paint | RSS First Paint | RSS Ende | FPS | p95-Lücke | p99-Lücke | Lücken > 33,3 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10.000 | 2,2 ms | **97 ms** | 83,1 MiB | 116,0 MiB | 60,3 | 17,1 ms | 17,3 ms | 1 |
| 100.000 | 30,1 ms | **123 ms** | 90,7 MiB | 124,2 MiB | 60,0 | 17,0 ms | 17,2 ms | 0 |
| 500.000 | 128,7 ms | **227 ms** | 147,7 MiB | 170,3 MiB | 60,7 | 17,1 ms | 17,4 ms | 0 |

Die p95-Lücken von ~17 ms entsprechen dem 60-Hz-Raster (16,7 ms nominal plus
Scheduling). Ein Wert über 33,3 ms bedeutet einen ausgelassenen Frame; das trat
nur einmal bei 10k auf (vermutlich Startphase).

## 4. Ergebnisse – Xvfb (Software-Rendering)

| Einträge | Modellaufbau | First Paint | RSS First Paint | RSS Ende | FPS | p95-Lücke | Lücken > 33,3 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 (Baseline) | 0,03 ms | 98 ms | 96,2 MiB | 98,0 MiB | – | – | – |
| 10.000 | 2,8 ms | 120 ms | 103,4 MiB | 155,9 MiB | 59,0 | – | – |
| 100.000 | 28,4 ms | 147 ms | 113,3 MiB | 158,4 MiB | 60,3 | – | – |
| 500.000 | 129,8 ms | 248 ms | 163,1 MiB | 206,2 MiB | 60,3 | – | – |

Die Baseline zeigt: Der Großteil des Speichers ist GTK-/Mesa-Grundlast, nicht
das Modell. Unter Software-Rendering liegt der Speicher erwartbar höher.

## 5. Bewertung gegen die Budgets

| Budget | Ziel | Ergebnis | Bewertung |
|---|---|---|---|
| 10k bis First Paint | < 100 ms | 97 ms | **erreicht** (knapp) |
| 100k bis First Paint | < 400 ms | 123 ms | **erreicht** |
| 500k bis First Paint | nicht spezifiziert | 227 ms | **unkritisch** |
| Scrollen bei 100k | 60 fps, keine Ruckler > 16 ms | 60 fps, p99 17,2 ms | **erreicht** (60-Hz-Raster) |
| 500k scrollen | – | 60,7 fps, 0 Lücken > 33 ms | **erreicht** |
| Idle-Speicher | < 150 MB | 116 MiB bei 10k | **erreicht** |
| Speicher bei 100k | < 300 MB | 124 MiB | **erreicht** |

## 6. Interpretation

1. **`GtkListView` reicht für M1.** Auch 500k Einträge bleiben mit einfachen
   Zeilen bei 60 fps; ein eigenes virtualisiertes Widget ist vorerst nicht
   nötig. Der im Plan genannte Fallback bleibt optional.
2. **First Paint ist unkritisch**, solange das Modell nicht komplett vor dem
   ersten Frame aufgebaut wird. Der Spike baut das Modell synchron auf; 129 ms
   bei 500k sind für den Spike akzeptabel, für das Produkt aber ein Verstoß
   gegen „inkrementelles Listing“. Die echte Dateiliste muss streamen.
3. **Speicher ist unauffällig.** Die Differenz zwischen 0 und 500k Einträgen
   liegt bei ~72 MiB (Wayland). Der Löwenanteil ist GTK-Grundlast.
4. **Software-Rendering kostet ~20–40 ms First Paint und ~40 MiB RSS**, bleibt
   aber innerhalb der Budgets. Xvfb ist als CI-Fallback brauchbar, aber nicht
   für FPS-Aussagen.
5. **Die Zeile war absichtlich billig.** Icons, MIME, Git-Status, Selektion und
   zweizeilige Darstellung erhöhen Render- und Speicherkosten. Das muss mit
   dem echten `FileEntry`-Renderer erneut gemessen werden.

## 7. Risiken und nächste Schritte

| Risiko | Gegenmaßnahme |
|---|---|
| Aufwändigere Zeilen (Icons, MIME, Git) drücken FPS/Speicher | M1-Benchmark mit echtem Renderer; Icon-Lookup cachen; keine Stat-Serien pro Frame |
| Synchroner Modellaufbau blockiert First Paint | Listing streamt in Batches; Sortierung/Filter im Worker; UI zeigt Teilliste |
| 500k + Vorschau + Preload gleichzeitig | Getrennte Worker-Pools, Prioritäten, Cancel; erneute Messung in M1 |
| 60-Hz-Raster verdeckt Jank | Frame-Gap-p99 und > 33 ms als CI-Metrik, nicht nur FPS |
| Xvfb weicht von realer GPU ab | Wayland-Messung als Referenz, Xvfb nur als Smoke-Test |

**Empfehlung:** `GtkListView` beibehalten, Fallback verwerfen (bis Gegenbeweis).
Als Nächstes im M0: Keymap-Parser-Spike und Preview-Backend-Spike; danach
Cargo-Workspace und die vertikale Scheibe.

## 8. Reproduktion

```bash
cd yazi-gtk/spikes/listview-perf
cargo build --release

# Wayland (echte Session)
./target/release/spike-listview-perf --items 100000 --duration-ms 3000

# Headless / CI
xvfb-run -a env GDK_BACKEND=x11 \
  ./target/release/spike-listview-perf --items 100000 --duration-ms 3000
```

Optionen: `--items N`, `--no-scroll`, `--settle-ms N`, `--duration-ms N`.
