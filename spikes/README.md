# Spikes (M0)

Wegwerf-Code für technische Machbarkeitsprüfungen. **Nicht Teil des Produkts**
und nicht Teil des späteren Cargo-Workspaces. Jeder Spike hat ein eigenes
`[workspace]` in seiner `Cargo.toml`, damit er unabhängig bleibt.

| Spike | Frage | Status | Bericht |
|---|---|---|---|
| [`listview-perf`](listview-perf/) | Skaliert `GtkListView` auf 10k/100k/500k Einträge? | abgeschlossen | [`docs/SPIKE-REPORT-listview.md`](../docs/SPIKE-REPORT-listview.md) |
| [`keymap-parser`](keymap-parser/) | Lassen sich Yazi-Keymaps inkl. Sequenzen, Merge und Which-Key abbilden? | abgeschlossen | [`docs/SPIKE-REPORT-keymap.md`](../docs/SPIKE-REPORT-keymap.md) |
| [`preview-backend`](preview-backend/) | Tragen GtkSourceView, Bild-Decode, PDF, libarchive und GStreamer die Preview-Budgets? | abgeschlossen | [`docs/SPIKE-REPORT-preview.md`](../docs/SPIKE-REPORT-preview.md) |
| [`scheduler`](scheduler/) | Verhindern reservierte Lanes, Prioritäten und Abbruch die Verdrängung durch Preview-Stürme? | abgeschlossen | [`docs/SPIKE-REPORT-scheduler.md`](../docs/SPIKE-REPORT-scheduler.md) |

## Ausführen

```bash
cd spikes/listview-perf
cargo run --release -- --items 100000 --duration-ms 3000
```

Headless:

```bash
xvfb-run -a env GDK_BACKEND=x11 \
  cargo run --release -- --items 100000 --duration-ms 3000
```

Keymap-Parser:

```bash
cd spikes/keymap-parser
cargo test
cargo run -- --which 'mgr:g'
cargo run -- --resolve 'mgr:g g'
cargo run -- --user fixtures/user-example.toml
cargo run --release -- --bench-load 5000
```

Preview-Backends (Fixtures zuerst erzeugen):

```bash
cd spikes/preview-backend
./fixtures/generate.sh
cargo run --release -- --kind text --size-mb 10
cargo run --release -- --kind image --file fixtures/generated/image-8000x6000.png --max-dim 1920
cargo run --release -- --kind pdf --file fixtures/generated/document-120p.pdf
cargo run --release -- --kind archive --file fixtures/generated/archive-20000.zip
cargo run --release -- --kind video --file fixtures/generated/video-1080p.mp4
```

Komplette Messmatrix (Wayland + Xvfb, Median aus 3 Läufen):

```bash
python3 measure.py
python3 measure.py --only image --repeats 5
```

Scheduler:

```bash
cd spikes/scheduler
cargo test
cargo run --release -- all
cargo run --release -- all --spin
cargo run --release -- storm --hovers 300 --preview-ms 120 --chunk-ms 4
```

Headless:

```bash
xvfb-run -a env GDK_BACKEND=x11 \
  target/release/preview-spike --kind pdf --file fixtures/generated/document-120p.pdf
```

Hinweise:

- Fixtures landen unter `fixtures/generated/` und sind gitignored.
- `libarchive2` linkt ohne `libb2` nicht; der Spike ergänzt
  `cargo:rustc-link-lib=b2` in `build.rs`. Das ist ein Spike-Workaround,
  keine Produktlösung (siehe [ADR-0002](../docs/adr/0002-preview-backends.md)).
- Poppler dient im Spike nur als Machbarkeitsnachweis; für das Produkt ist es
  wegen GPL ausgeschlossen.

## Regeln

- Spikes dürfen hässlich sein, aber müssen reproduzierbar sein.
- Messwerte und Schlussfolgerungen gehören in einen Bericht unter `docs/`.
- Produktcode entsteht erst im Workspace, nicht hier.
