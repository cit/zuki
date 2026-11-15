# Spikes (M0)

Throwaway code for technical feasibility checks. **Not part of the product**
and not part of the later Cargo workspace. Each spike has its own
`[workspace]` in its `Cargo.toml` so that it stays independent.

| Spike | Question | Status | Report |
|---|---|---|---|
| [`listview-perf`](listview-perf/) | Does `GtkListView` scale to 10k/100k/500k entries? | done | [`docs/SPIKE-REPORT-listview.md`](../docs/SPIKE-REPORT-listview.md) |
| [`keymap-parser`](keymap-parser/) | Can Yazi keymaps incl. sequences, merge and Which-Key be replicated? | done | [`docs/SPIKE-REPORT-keymap.md`](../docs/SPIKE-REPORT-keymap.md) |
| [`preview-backend`](preview-backend/) | Do GtkSourceView, image decode, PDF, libarchive and GStreamer meet the preview budgets? | done | [`docs/SPIKE-REPORT-preview.md`](../docs/SPIKE-REPORT-preview.md) |
| [`scheduler`](scheduler/) | Do reserved lanes, priorities and cancellation prevent evictions by preview storms? | done | [`docs/SPIKE-REPORT-scheduler.md`](../docs/SPIKE-REPORT-scheduler.md) |

## Running

```bash
cd spikes/listview-perf
cargo run --release -- --items 100000 --duration-ms 3000
```

Headless:

```bash
xvfb-run -a env GDK_BACKEND=x11 \
  cargo run --release -- --items 100000 --duration-ms 3000
```

Keymap parser:

```bash
cd spikes/keymap-parser
cargo test
cargo run -- --which 'mgr:g'
cargo run -- --resolve 'mgr:g g'
cargo run -- --user fixtures/user-example.toml
cargo run --release -- --bench-load 5000
```

Preview backends (create the fixtures first):

```bash
cd spikes/preview-backend
./fixtures/generate.sh
cargo run --release -- --kind text --size-mb 10
cargo run --release -- --kind image --file fixtures/generated/image-8000x6000.png --max-dim 1920
cargo run --release -- --kind pdf --file fixtures/generated/document-120p.pdf
cargo run --release -- --kind archive --file fixtures/generated/archive-20000.zip
cargo run --release -- --kind video --file fixtures/generated/video-1080p.mp4
```

Full measurement matrix (Wayland + Xvfb, median of 3 runs):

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

Notes:

- Fixtures land in `fixtures/generated/` and are gitignored.
- `libarchive2` does not link without `libb2`; the spike adds
  `cargo:rustc-link-lib=b2` in `build.rs`. This is a spike workaround,
  not a product solution (see [ADR-0002](../docs/adr/0002-preview-backends.md)).
- Poppler is used in the spike only as a feasibility proof; it is excluded
  from the product because of the GPL.

## Rules

- Spikes may be ugly, but they must be reproducible.
- Measurements and conclusions belong in a report under `docs/`.
- Product code is created in the workspace, not here.
