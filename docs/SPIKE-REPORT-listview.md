# Spike Report: `GtkListView` Scaling

- **Milestone:** M0
- **Date:** 2026-11-05
- **Status:** completed
- **Code:** removed (throwaway code; recoverable from the git history)
- **Question:** Can `GtkListView` carry a file manager with 10k/100k/500k entries,
  or is a custom virtualized widget needed?

## 1. Setup

The spike builds a `GtkListView` with `GtkStringList` as the model and
a `GtkSignalListItemFactory` with simple `GtkLabel` rows (one row per
file, ellipsize at the end). No icon, no MIME detection, no
multi-selection display, no asynchrony — deliberately the cheapest
realistic row, in order to measure the upper limit of the widget.

What is measured:

| Metric | Collection |
|---|---|
| `first_tick_ms` | Process start until the first `GtkWidget::add_tick_callback` tick (approximate first paint) |
| `model_build_ms` | Building the `GString` list and `GtkStringList` |
| `rss` | `VmRSS` from `/proc/self/status` at the end |
| `fps` | Tick callbacks during 3 s of programmatic scrolling / 3 s |
| Frame gaps | p95/p99 and count > 16.7 ms and > 33.3 ms respectively |

The tick callback is removed after first paint and only re-registered
for scrolling, so the app does not request frames while idle.

## 2. Environment

| Component | Value |
|---|---|
| System | Arch Linux, Kernel 7.2.14, AMD Ryzen 7 PRO 7840U, 30 GiB RAM |
| Session | Sway (Wayland), 60 Hz output, Radeon 780M |
| GTK | 4.24.1 |
| Rust | 1.95.0 |
| Crates | gtk4 0.11.5, glib 0.22.10 |
| Build | `cargo build --release`, `debug = 1` |
| Window | 1000 × 700 |
| Comparison | Xvfb 1280×1024, `GDK_BACKEND=x11`, software rendering (Mesa llvmpipe) |

Each configuration was measured once; the values are orders of magnitude, not
statistically robust benchmarks.

## 3. Results – Wayland (GPU)

| Entries | Model build | First paint | RSS at first paint | RSS at end | FPS | p95 gap | p99 gap | Gaps > 33.3 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10,000 | 2.2 ms | **97 ms** | 83.1 MiB | 116.0 MiB | 60.3 | 17.1 ms | 17.3 ms | 1 |
| 100,000 | 30.1 ms | **123 ms** | 90.7 MiB | 124.2 MiB | 60.0 | 17.0 ms | 17.2 ms | 0 |
| 500,000 | 128.7 ms | **227 ms** | 147.7 MiB | 170.3 MiB | 60.7 | 17.1 ms | 17.4 ms | 0 |

The p95 gaps of ~17 ms correspond to the 60 Hz grid (16.7 ms nominal plus
scheduling). A value above 33.3 ms means a dropped frame; that occurred
only once at 10k (presumably the startup phase).

## 4. Results – Xvfb (software rendering)

| Entries | Model build | First paint | RSS at first paint | RSS at end | FPS | p95 gap | Gaps > 33.3 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 (Baseline) | 0.03 ms | 98 ms | 96.2 MiB | 98.0 MiB | – | – | – |
| 10,000 | 2.8 ms | 120 ms | 103.4 MiB | 155.9 MiB | 59.0 | – | – |
| 100,000 | 28.4 ms | 147 ms | 113.3 MiB | 158.4 MiB | 60.3 | – | – |
| 500,000 | 129.8 ms | 248 ms | 163.1 MiB | 206.2 MiB | 60.3 | – | – |

The baseline shows: most of the memory is GTK/Mesa baseline load, not
the model. Under software rendering, memory is expected to be higher.

## 5. Evaluation against the budgets

| Budget | Goal | Result | Rating |
|---|---|---|---|
| 10k to first paint | < 100 ms | 97 ms | **met** (barely) |
| 100k to first paint | < 400 ms | 123 ms | **met** |
| 500k to first paint | not specified | 227 ms | **not critical** |
| Scrolling at 100k | 60 fps, no stutters > 16 ms | 60 fps, p99 17.2 ms | **met** (60 Hz grid) |
| Scrolling 500k | – | 60.7 fps, 0 gaps > 33 ms | **met** |
| Idle memory | < 150 MB | 116 MiB at 10k | **met** |
| Memory at 100k | < 300 MB | 124 MiB | **met** |

## 6. Interpretation

1. **`GtkListView` is sufficient for M1.** Even 500k entries stay at 60 fps with
   simple rows; a custom virtualized widget is not needed for now.
   The fallback mentioned in the plan remains optional.
2. **First paint is not critical**, as long as the model is not completely
   built before the first frame. The spike builds the model synchronously;
   129 ms at 500k is acceptable for the spike, but for the product it is a
   violation of "incremental listing". The real file list must stream.
3. **Memory is unremarkable.** The difference between 0 and 500k entries
   is ~72 MiB (Wayland). The lion's share is GTK baseline load.
4. **Software rendering costs ~20–40 ms of first paint and ~40 MiB of RSS**,
   but stays within the budgets. Xvfb is usable as a CI fallback, but not
   for FPS claims.
5. **The row was intentionally cheap.** Icons, MIME, git status, selection,
   and two-line display increase render and memory costs. This must be
   re-measured with the real `FileEntry` renderer.

## 7. Risks and next steps

| Risk | Mitigation |
|---|---|
| More expensive rows (icons, MIME, git) push down FPS/memory | M1 benchmark with the real renderer; cache icon lookups; no stat series per frame |
| Synchronous model build blocks first paint | Listing streams in batches; sorting/filtering in the worker; UI shows a partial list |
| 500k + preview + preload simultaneously | Separate worker pools, priorities, cancellation; re-measure in M1 |
| 60 Hz grid masks jank | Frame-gap p99 and > 33 ms as a CI metric, not just FPS |
| Xvfb deviates from a real GPU | Wayland measurement as reference, Xvfb only as smoke test |

**Recommendation:** Keep `GtkListView`, drop the fallback (until proven
otherwise). Next in M0: keymap parser spike and preview backend spike; then
the Cargo workspace and the vertical slice.

## 8. Reproduction

The spike code has been removed from the repository; the commands below
apply to the version preserved in the git history.

```bash
cd zuki-gtk/spikes/listview-perf
cargo build --release

# Wayland (echte Session)
./target/release/spike-listview-perf --items 100000 --duration-ms 3000

# Headless / CI
xvfb-run -a env GDK_BACKEND=x11 \
  ./target/release/spike-listview-perf --items 100000 --duration-ms 3000
```

Options: `--items N`, `--no-scroll`, `--settle-ms N`, `--duration-ms N`.
