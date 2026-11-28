# 50k/5k smoke test: `read_directory_incremental` with `LISTING_BATCH = 300`

Date: 2026-11-05 · Environment: Xvfb (`DISPLAY=:99`, 1400×900×24), `GDK_BACKEND=x11` · Build: `cargo build --release` (this state: M1 with Miller-Columns smoke)

## Fixture

```
/tmp/zuki-stress/
├── 50k/                       50,000 regular files  file_00000.dat .. file_49999.dat
├── 5k/                        5,000 mixed entries
│   ├── subdir_alpha/ subdir_zulu/       (2 directories)
│   ├── broken_link                      → /nonexistent/nowhere
│   ├── link_big_50m  link_big_10m_a/b   → ../5k-targets/* (sparse files 10/50 MiB via dd)
│   ├── img_0000.png .. img_0199.png     (200 empty image dummies)
│   └── doc_00000.txt .. doc_04793.txt   (4,794 empty files)
└── 5k-targets/                symlink targets (70 MiB apparent)
```

Fixtures created with `touch` loops + `dd seek=… count=0` (sparse). Creation of 50k: ~24 s.

## Test setup

Two levels (levels separated, because a pure app measurement window cannot distinguish the FS part):

1. **FS level:** `crates/zuki-fs/examples/prof.rs` (temporary, removed afterwards) invokes `read_directory_incremental` directly and measures time & order of the final batch. In addition, the `--ui-sim` mode exactly simulates the behavior of the UI handler (`ListStore::remove_all` + `n` appends per batch), but **without a running GTK event loop** – thereby isolating the pure store cost function.
2. **App level:** `zuki --path … --smoke-ms N` under Xvfb. As a diagnostic point, `eprintln!` at the end of `Controller::on_worker_message` (`done == true`) served. For the evaluation, the process CPU time (`/proc/<pid>/stat`) was also tracked.

## Results

### FS level (Release, average of two runs)

| Directory | First batch (n = 300) | Last batch / `done` | Total batches | Final sorted? |
|---|---|---|---|---|
| `5k` (mixed) | 0,62 ms | **9,9 ms** total | 18 | ✅ dirs-first + case-insensitive |
| `50k` | 0,61 ms | **292 ms** total | 168 | ✅ lexicographic (`file_00000` … `file_49999`) |

**Sorting correct (step 3):** The unsorted intermediate batch follows `readdir` order (`first batch lexicographic=false`), the final batch in contrast is fully sorted (directories first, then `sort_entries` semantics). For the 5k fixture, e.g. `subdir_alpha, subdir_zulu, broken_link, doc_00000.txt … img_0199.png, link_big_10m_a, link_big_10m_b, link_big_50m`.

### App level (under Xvfb)

| Run | Result |
|---|---|
| **5k, Release, `--smoke-ms 3000`** | Smoke exit after **13,6 s** wall-clock (of which **2,81 s** alone in `refresh_list` of the final batch). Status line: `5000 entries` ✓, preview + parent column correct, window size under Xvfb `columns=0/0/0` (not mapped), otherwise everything plausible. |
| **50k, Debug, `--smoke-ms 8000`** | After >120 s no smoke report, no exit (exit 143 via timeout). CPU persistently at 1 core, ~770 MB RSS, 59 threads. |
| **50k, Release, `--smoke-ms 8000`** | After >200 s **no** `zuki-smoke` report, no app quit (exit 124 via timeout). Status line `"50000 entries"` **not** reached, `apply_event` probably not yet completed or the main loop is stuck in `refresh_list`. |

## Assessment

- **FS path is not critical:** 50k entries lie on the disk side fully in <300 ms, sorted and incrementally. The batching itself works as specified.
- **Show-stopper in the UI:** `Controller::on_worker_message` treats **every** one of the 167 intermediate batches as a complete directory reload and in the process rebuilds the `gio::ListStore` from 0 → O(n²) in the number of appends (≈ 167 × Ø 25 000 entries ≈ 4,2 M `BoxedAnyObject` allocations plus GTK signal emission). In addition, each batch starts `request_preview()` and inflates the internal message queue. That the smoke timer (`glib::timeout_add_local_once`) never fires even after 8 s shows: the main loop is blocked in `refresh_list`/selection sync for the entire window.
- Expected (from the `ui-sim` mode): All store fills in total ~1,87 s CPU in release – in the real app the event loop processing per batch additionally weighs in (paint/selection signals, crossfade), so that the 50k case tips well above 60 s.

## Consequence / Suggestion (not implemented)

- Do not sort intermediate batches in via a full `refresh_list` anymore, but **only the final batch** (or coalescing: UI refresh only when no further `DirectoryBatch` is in the channel).
- Possibly `gio::ListStore::splice` instead of `remove_all` + N×`append`.
- Trigger `request_preview()` only after `done` (also reduces queue pressure).

## Reproduction

```sh
# Fixtures (shell loop, or faster via python3/bash+xargs):
mkdir -p /tmp/zuki-stress/{50k,5k}
cd /tmp/zuki-stress/50k && for i in $(seq 0 49999); do : > file_$(printf %05d $i).dat; done

# App smoke under Xvfb:
Xvfb :99 -screen 0 1400x900x24 &
DISPLAY=:99 GDK_BACKEND=x11 ./target/release/zuki --path /tmp/zuki-stress/50k --smoke-ms 8000
```
