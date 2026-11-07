# ADR-0004: Scheduler, reservierte Lanes und kooperativer Abbruch

- **Status:** Accepted
- **Datum:** 2026-11-05
- **Kontext:** M0-Scheduler-Spike
  ([SPIKE-REPORT-scheduler.md](../SPIKE-REPORT-scheduler.md))
- **Betroffene Dokumente:** [`PLAN.md`](../PLAN.md),
  [`ADR-0002`](0002-preview-backends.md)

## Kontext

PLAN §3.4 sah Pools und Prioritäten vor, ließ aber offen, wie blockierende
Arbeit tatsächlich isoliert wird und wie schnell ein Abbruch greift. Der Spike
hat fünf Varianten unter Preview-Sturm verglichen und die Abbruch-Latenz in
Abhängigkeit von der Chunk-Größe gemessen.

Zentrale Befunde:

- In einem geteilten Pool mit FIFO warten Dateioperationen bis zu **807 ms**
  (p99), obwohl sie höchste Priorität haben.
- Mit reservierten Lanes bleiben sie bei **8,3 ms** p99 – auch ohne Abbruch.
- Ein laufender Job ist mit 4-ms-Chunks in **3,3 ms** p99 abgebrochen, mit
  64-ms-Chunks erst in **44,1 ms**.
- Ein wartender Job ist in **~2 µs** aus der Queue entfernt.

## Entscheidungen

### 1. Feste Lanes statt eines gemeinsamen Blocking-Pools

`yzg-scheduler` betreibt getrennte Pools mit eigenen Threads:

| Lane | Default-Worker | Inhalt |
|---|---:|---|
| FileOps | 4–8 | Copy, Move, Delete, Trash, Extract |
| Listing | 2–4 | `read_dir`, Stat, MIME, Watcher |
| Preview | 2–4 | Decode, PDF, Archiv-Listing, Video-Frame |
| Search | 1–2 | `fd`/`rg`-Prozesse und Parser |
| Plugin | 2–4 | Lua-Tasks, Custom Previewer |
| Process | 2 | Shell, Opener, externe Werkzeuge |

Blockierende CPU-Arbeit läuft **nie** auf dem Main-Thread und **nie** in einem
ungegliederten Tokio-Blocking-Pool. Tokio bleibt für asynchrone I/O und
Subprozesse zuständig.

**Begründung:** Ein gemeinsamer Pool kann die UI nur über Prioritäten
schützen; bei FIFO bricht die Latenz ein. Lanes liefern die Isolationsgarantie
unabhängig von der Queue-Lage.

### 2. Strikte Priorität innerhalb der Lane, FIFO bei Gleichstand

Reihenfolge: User > Listing > Preview > Search > Preload. Die Priorität ist
die zweite Verteidigungslinie für nicht abbrechbare Arbeit, kein Ersatz für
Lanes.

**Begründung:** Im geteilten Pool senkt Priorität p99 von 807 ms auf 52 ms –
besser, aber schlechter als dedizierte Lanes (8,3 ms).

### 3. Kooperativer Abbruch mit 4–8-ms-Chunks

Jeder Job erhält ein `CancellationToken`. Laufende Arbeit prüft es zwischen
zwei Chunks; ein Chunk ist die kleinste nicht-unterbrechbare Einheit.

- Preview/Text/Suche: 4–8 ms.
- PDF-Seite, Archiv-Eintrag: natürlich chunked (8–13 ms bzw. pro Eintrag).
- Video-Frame: ein Chunk (~58 ms); nur asynchron, nicht im Frame-Budget.
- Copy: pro Datei/Block, nicht pro Gesamtoperation.

Monolithische Backend-Aufrufe (z. B. `GdkPixbuf`-Decode eines 48-MP-PNG)
lassen sich nicht unterbrechen. Dafür gelten Budgets **vor** dem Aufruf und
gegebenenfalls Prozessisolation (ADR-0002).

### 4. Wartende Jobs werden entfernt, nicht nur markiert

`cancel()` entfernt den Job unter dem Queue-Lock und emittiert
`QueuedCancelled`. Das Flag allein genügt nicht, weil der Job sonst erst beim
Pop freigegeben würde.

**Begründung:** Entfernen kostet ~2 µs; das Warten auf den Chunk-Rand oder
den nächsten Pop kostet Millisekunden bis Sekunden.

### 5. Begrenzte Queues und Coalescing

- Pro Preview-Slot höchstens ein laufender und ein wartender Job.
- Neue Anfrage cancelt die vorherige und trägt eine Generation/Epoch.
- Harte Obergrenzen pro Lane; Preview-/Preload-Jobs werden nach Alter
  verworfen statt unbegrenzt gepuffert.
- Fortschritt wird auf ~10 Hz coalesced; `Started`/`Finished` je Job bleiben
  erhalten.

## Alternativen

| Alternative | Verworfen, weil |
|---|---|
| Ein Tokio-Blocking-Pool + Prioritäten | keine Isolation; FIFO p99 807 ms |
| Nur Prioritäten, keine Lanes | schützt nicht bei nicht abbrechbaren Rückstaus |
| Nur Lanes, keine Prioritäten | funktioniert im Test, lässt aber innerhalb einer Lane keinen Vorrang zu |
| Abbruch nur per Flag | wartende Jobs belegen Queue-Platz und verzögern den Pop |
| Große Chunks (64 ms) | Abbruch p99 44 ms, sichtbar träge |
| `spawn_blocking` pro Job ohne Lane-Semaphore | Tokio garantiert keine Pool-Isolation |

## Konsequenzen

- `yzg-scheduler` wird eine eigene Crate mit Lane-Konfiguration,
  `JobHandle`, `CancelToken` und einem Event-Strom zum Main-Context.
- Die UI-Schicht kennt keine Threads: Sie sendet Jobs und erhält fertige
  Snapshots über `glib::MainContext::spawn_local`.
- Preview-, Such- und Copy-Provider müssen ihre Arbeit in prüfbare Chunks
  zerlegen; das wird Teil ihres Interface-Vertrags.
- Benchmarks/CI prüfen: Abbruch p99 < 16 ms bei 4-ms-Chunks, User-p99 unter
  Preview-Sturm < 50 ms, kein `Started` nach queued `cancel`.
- Worker-Zahlen bleiben konfigurierbar; Defaults werden an die Kernzahl
  angepasst (kleine Systeme: weniger Preview-/FileOps-Worker).
- Die `SeqCst`-Marke des Spikes wird im Produkt auf `Acquire`/`Release`
  reduziert.
