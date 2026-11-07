# Spike-Report: Scheduler und Cancellation

- **Meilenstein:** M0
- **Datum:** 2026-11-05
- **Status:** abgeschlossen
- **Code:** [`spikes/scheduler/`](../spikes/scheduler/) (Wegwerf-Code)
- **Frage:** Tragen reservierte Worker-Lanes, Prioritäten und kooperativer
  Abbruch einen Preview-Sturm, ohne Dateioperationen zu verdrängen – und
  welche Chunk-Größe ist für Abbruch innerhalb des Frame-Budgets nötig?

## 1. Modell

Der Spike bildet die Threading-Architektur aus PLAN §3.4 nach, ohne GTK und
ohne echte I/O:

- **Lane** = fester Pool eigener OS-Threads mit eigener Queue.
- **Prioritäten** innerhalb einer Lane: `User > Listing > Preview > Search >
  Preload`; bei Gleichstand FIFO über die Submission-Reihenfolge.
- **Reservierte Lanes** im Zielmodell: Dateioperationen (2 Worker), Listing
  (1), Preview (2). Die Vergleichsvariante `shared` legt alle Jobs in einen
  Pool mit 5 Workern.
- **Abbruch:** Ein `CancelToken` ist eine `AtomicBool`. Wartende Jobs werden
  unter dem Queue-Lock **entfernt**; laufende Jobs prüfen das Flag zwischen
  zwei nicht-unterbrechbaren Arbeits-Chunks.
- **Arbeit** ist eine Folge von Chunks à 4 ms (per `--chunk-ms` variierbar),
  standardmäßig als `sleep`, optional als CPU-Spin (`--spin`).
- **Beobachtung:** Jeder Job emittiert `Started`, `Finished{Completed|
  Cancelled}` oder `QueuedCancelled` mit `Instant`. Daraus werden p50/p90/p99
  und die Makespan berechnet.

Damit misst der Spike die Scheduler-Mechanik isoliert. Reale Decode-/Copy-
Kosten und I/O-Wartezeiten sind nicht Teil der Messung (siehe §7).

## 2. Messmethodik

- **Lastprofil:** 120 Hover-Anfragen im Abstand von 10 ms (100/s), je 80 ms
  Preview-Arbeit ±20 % deterministisches Jitter. Alle 25 ms eine
  Dateioperation (8 ms), zu Beginn ein Listing-Job (60 ms).
- **`cancel`:** Vor jeder neuen Hover-Anfrage wird die vorherige abgebrochen.
- **`ohne cancel`:** Übersprungene Anfragen laufen weiter (Anti-Pattern).
- **Median aus drei Läufen** je Zelle; zusätzlich ein Lauf mit `--spin`.
- **Umgebung:** AMD Ryzen 7 PRO 7840U (16 Threads), 29 GiB RAM, Linux 7.2.14,
  Rust 1.95, Release-Build.
- **Reproduktion:**

  ```bash
  cd spikes/scheduler
  cargo test
  cargo run --release -- all
  cargo run --release -- all --spin
  cargo run --release -- storm --hovers 300 --preview-ms 120
  ```

## 3. Ergebnisse

### 3.1 Preview-Sturm

Werte in ms, Median aus drei Läufen. „gestartet / fertig / verworfen“ zählt
Preview-Jobs.

| Variante | User p50 | User p99 | User-Start p50 | gestartet | fertig | verworfen | Cancel p50 | Cancel p99 | Listing | Makespan |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| dediziert + cancel | 8,1 | 8,3 | 0,0 | 120 | 1 | 119 | 2,1 | 2,3 | 61 | 1274 |
| dediziert, ohne cancel | 8,1 | 8,3 | 0,0 | 120 | 120 | 0 | – | – | 61 | 4882 |
| shared + Priorität + cancel | 8,1 | 8,2 | 0,0 | 120 | 1 | 119 | 2,1 | 2,3 | 61 | 1273 |
| shared + Priorität, ohne cancel | 17,3 | 51,6 | 9,2 | 120 | 120 | 0 | – | – | 61 | 2062 |
| shared + FIFO, ohne cancel | 427,4 | 807,4 | 419,3 | 120 | 120 | 0 | – | – | 61 | 2064 |

Beobachtungen:

- **Reservierte Lanes isolieren vollständig.** Dateioperationen bleiben bei
  8,1 ms p50 / 8,3 ms p99 und warten 0,0 ms, obwohl die Preview-Lane mit
  80-ms-Jobs gesättigt ist. Das gilt auch ohne Abbruch: Der Preis ist nur eine
  längere Makespan (4882 ms statt 1274 ms), nicht eine blockierte UI.
- **Abbruch ist der größte Hebel.** Mit Abbruch laufen 119 von 120 Previews
  maximal einen Chunk weit (~2 ms) und werden dann verworfen. Ohne Abbruch
  laufen alle 120 Previews vollständig (80 ms) – auf zwei Workern summiert
  sich das auf 4,9 s.
- **Priorität hilft, ersetzt aber keine Lanes.** In einem geteilten Pool
  hält sie Dateioperationen bei 17 ms p50 / 52 ms p99, während FIFO auf
  427 ms / 807 ms einbricht (Head-of-Line-Blocking). Mit Lanes ist selbst
  FIFO unkritisch, weil die Konkurrenz fehlt.
- Die Kombination `shared + Priorität + cancel` erreicht hier dieselben Werte
  wie dedizierte Lanes, weil die Queue durch das Entfernen abgebrochener Jobs
  praktisch leer bleibt. Der Unterschied zeigt sich erst bei nicht
  abbrechbaren Rückstaus (Zeilen 2 und 4/5).
- Das Listing bleibt in allen Varianten bei 61 ms; die reservierte
  Listing-Lane wird nicht von Previews verdrängt.

### 3.2 Abbruch-Latenz nach Chunk-Größe

Gemessen an einem laufenden 500-ms-Job, Abbruch zu variierender Phase im
Chunk. Werte in ms, Median aus drei Läufen (je 5 Wiederholungen).

| Chunk | Ack p50 | Ack p90 | Ack p99 | max |
|---:|---:|---:|---:|---:|
| 1 ms | 1,0 | 1,1 | 1,1 | 1,1 |
| 4 ms | 1,3 | 3,3 | 3,3 | 3,3 |
| 16 ms | 7,1 | 14,1 | 14,1 | 14,1 |
| 64 ms | 30,0 | 44,1 | 44,1 | 44,1 |

- Die Latenz ist erwartungsgemäß **durch die Chunk-Größe begrenzt**; dazu
  kommen ~1 ms Thread-/Timer-Overhead.
- **4-ms-Chunks** liefern p99 3,3 ms und passen damit unter das 8-ms-Frame-
  Budget. 16-ms-Chunks verletzen es bereits (p99 14,1 ms), 64-ms-Chunks sind
  für sichtbare Vorschauen unbrauchbar (44,1 ms).
- Empfehlung: **4–8 ms pro prüfbarem Chunk** für Preview, Such-Streaming und
  Fortschrittsmeldungen.

### 3.3 Wartender Job

Ein noch nicht gestarteter Job wird aus der Queue entfernt, während der
einzige Worker mit einem anderen Job beschäftigt ist:

| Metrik | Wert |
|---|---:|
| Entfernen p50 | 0,001 ms |
| Entfernen p99 | 0,002 ms |
| Entfernen max | 0,002 ms |

Das Entfernen ist ein reiner Mutex-geschützter `Vec`-Eingriff. Es ist damit
rund drei Größenordnungen schneller als das Warten auf den nächsten
Chunk-Rand. Für das Produkt heißt das: **übersprungene Jobs müssen aktiv aus
der Queue entfernt werden**, nicht nur ein Abbruchflag erhalten.

### 3.4 CPU-gebundene Variante (`--spin`)

Mit `--spin` belegen die Worker die CPU statt zu schlafen. Auf der
16-Thread-Maschine ändern sich die Ergebnisse kaum (dediziert + cancel:
8,0/8,1 ms; shared + FIFO ohne cancel: 410/777 ms). Fünf beschäftigte Worker
konkurrieren hier nicht mit der Messung. Auf Zwei- oder Vier-Kern-Systemen
ist mit höheren Latenzen zu rechnen; die Lane-Zahl muss dann an die Kernzahl
angepasst werden.

## 4. Bewertung gegen die Budgets aus PLAN §6

| Budget | Ziel | Ergebnis | Status |
|---|---|---|---|
| Cancel-Latenz | < 200 ms | 4-ms-Chunk: p99 3,3 ms | erfüllt |
| Main-Thread-Arbeit/Frame | < 8 ms | Scheduler selbst ~0 ms; Chunk 4 ms | erfüllt |
| Dateioperation unter Preview-Last | kein Verdrängen | 8,3 ms p99 mit Lanes | erfüllt |
| Dateioperation im geteilten FIFO-Pool | – | 807 ms p99 | **nicht erfüllt** |
| Preview-Sturm ohne Abbruch | – | 4,9 s Makespan bei 2 Workern | Risiko |
| Listing unter Preview-Last | unabhängig | 61 ms in allen Varianten | erfüllt |

Die Zeile „geteilter FIFO-Pool“ ist bewusst als Gegenprobe enthalten: Sie
zeigt, dass die Architektur nicht durch Prioritäten allein gerettet wird.

## 5. Entscheidungen für das Produkt

1. **Reservierte Lanes sind Pflicht.** `yzg-scheduler` bekommt feste Pools für
   FileOps, Listing, Preview, Search, Plugin und Process. Ein einzelner
   Tokio-Blocking-Pool oder ein `spawn_blocking`-Pool ohne Lane-Semantik
   erfüllt die Isolationsgarantie nicht.
2. **Priorität gilt innerhalb der Lane**, strikt mit FIFO bei Gleichstand.
   Priorität ist die zweite Verteidigungslinie für nicht abbrechbare Arbeit,
   nicht der Ersatz für Lanes.
3. **Abbruch ist kooperativ und chunked.** Laufende Jobs prüfen das Token
   zwischen 4–8-ms-Chunks. Wartende Jobs werden sofort aus der Queue entfernt.
4. **Preview-Controller begrenzt auf eine laufende und eine wartende
   Anfrage pro Slot.** Neue Hover-Anfragen canceln die vorherige; zusätzlich
   Generation/Epoch prüfen, damit kein veraltetes Ergebnis die UI erreicht.
5. **Ereignisse werden gedrosselt.** `Started`/`Finished` je Job sind
   unkritisch; Fortschritt wird auf ~10 Hz coalesced, bevor er den
   Main-Context erreicht.
6. **Queues sind begrenzt.** Preview- und Preload-Jobs werden coalesced oder
   verworfen, statt unbegrenzt zu wachsen. Ohne Cap ist das O(n)-Entfernen
   zwar korrekt, aber unnötig teuer.
7. **UI-Brücke:** Ergebnisse über `async-channel`/`mpsc` und
   `glib::MainContext::spawn_local` einspielen; der Reducer bleibt frei von
   blockierender Arbeit.

## 6. Tests im Spike

`cargo test` prüft zehn Fälle, davon acht Integrationstests:

| Test | Aussage |
|---|---|
| `higher_priority_wins_within_a_lane` | User-Job überholt wartende Previews |
| `fifo_is_preserved_without_priorities` | Ohne Priorität gilt Submission-Reihenfolge |
| `queued_job_is_removed_and_never_runs` | Abbruch vor Start erzeugt kein `Started` |
| `running_job_stops_at_the_next_chunk_boundary` | Laufender Job endet als `Cancelled` innerhalb der Chunk-Grenze |
| `dedicated_lanes_isolate_user_operations_from_a_preview_storm` | User-Job bleibt unter 150 ms trotz gesättigter Preview-Lane |
| `storm_with_cancellation_reports_all_jobs` | Jeder Job hat genau ein Endereignis; verworfene Jobs werden gezählt |
| `cancel_granularity_grows_with_chunk_size` | Größere Chunks erhöhen die Abbruch-Latenz |
| `queued_cancel_is_immediate` | Queue-Entfernung unter 50 ms |
| `percentiles_use_nearest_rank`, `empty_values_have_no_summary` | Statistik-Helfer |

## 7. Grenzen

- **Synthetische Arbeit.** Die Chunks sind `sleep` oder Spin, keine echten
  Syscalls, kein Disk-I/O, kein Page-Cache. Die Werte messen Scheduler- und
  Abbruchmechanik, nicht Copy-Durchsatz.
- **Kein Backend-Verhalten.** Ob ein Backend überhaupt in Chunks zerlegbar
  ist, sagt der Spike nicht; das ist die zentrale offene Frage aus §8.
- **Ein Rechner, drei Läufe.** Keine CI-/Kernzahl-Varianz, kein NUMA, keine
  Cgroup-Limits.
- **`sleep`-Granularität.** 1-ms-Chunks werden vom OS-Timer auf ~1 ms
  aufgerundet; die absoluten Werte sind deshalb eher Obergrenzen.
- **`SeqCst`** ist für das Abbruchflag stärker als nötig; im Produkt genügen
  `Release`/`Acquire` (oder `Relaxed` mit sauberer Synchronisation).

## 8. Risiken und offene Punkte

1. **Monolithische Backends sind nicht abbrechbar.** `GdkPixbuf` dekodiert
   ein 48-MP-PNG in ~1 s am Stück; `GtkSourceView::set_text` blockiert für
   10 MiB ~87 ms. Beides ist ein einziger, unteilbarer Chunk. Gegenmaßnahmen:
   Pixel-/Byte-Budget **vor** dem Decode, formatabhängig skaliertes Decode
   (JPEG), Chunking des Textladens, und für pathologische Fälle ein
   killbarer Subprozess. Die 4-ms-Garantie gilt nur für Arbeit, die der
   Provider selbst chunked.
2. **PDF/Video/Archiv:** Eine PDF-Seite (~8–13 ms), ein Video-Frame (~58 ms)
   und ein Archiv-Eintrag sind natürliche Chunks. Der Video-Frame reißt das
   8-ms-Budget; er zählt als ein Chunk und bleibt als Standbild asynchron.
   Archiv-Listing wird pro Eintrag prüfbar.
3. **Prioritäts-Inversion.** Ein großer High-Priority-Job (z. B. Copy einer
   100-GB-Datei) blockiert die FileOps-Lane. Copy muss intern in
   Datei-/Block-Chunks zerlegt werden, damit Abbruch und Fairness wirken.
4. **Queue-Cap fehlt im Spike.** Ohne Cap kann ein Producer die Queue fluten;
   im Produkt: pro Slot max. 1 wartender Preview-Job, harte Obergrenzen und
   Verwerfen nach Alter.
5. **Kein Test mit echten Latenzspitzen.** Kurze freezes (GC, Scheduler-
   Descheduling, I/O-Stall) wurden nicht injiziert; die p99-Werte sind
   optimistisch.
6. **Tokio-Integration** ist nicht Teil des Spikes. Die Produktvariante muss
   entweder einen eigenen Lane-Pool für blockierende Arbeit nutzen oder
   Tokios Blocking-Pool pro Lane mit Semaphoren begrenzen; Letzteres ist
   fehleranfällig und muss separat getestet werden.

## 9. Fazit

Die Architektur aus PLAN §3.4 trägt. Reservierte Lanes verhindern
Head-of-Line-Blocking zuverlässig; Prioritäten sind der notwendige Schutz für
nicht abbrechbare Arbeit; kooperativer Abbruch mit 4–8-ms-Chunks hält die
Latenz im Frame-Budget. Die wichtigste Einschränkung ist nicht der Scheduler,
sondern die **Chunkbarkeit der Backends**: Wo ein Backend nur einen
monolithischen Aufruf anbietet, muss das Produkt über Budgets und
gegebenenfalls Prozessisolation absichern.

Die Entscheidung ist in [ADR-0004](adr/0004-scheduler-cancellation.md)
festgehalten.
