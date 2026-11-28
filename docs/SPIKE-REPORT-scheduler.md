# Spike Report: Scheduler and Cancellation

- **Milestone:** M0
- **Date:** 2026-11-05
- **Status:** completed
- **Code:** removed (throwaway code; recoverable from the git history)
- **Question:** Do reserved worker lanes, priorities and cooperative
  cancellation carry a preview storm without evicting file operations – and
  which chunk size is needed for cancellation within the frame budget?

## 1. Model

The spike mirrors the threading architecture from PLAN §3.4, without GTK
and without real I/O:

- **Lane** = fixed pool of own OS threads with its own queue.
- **Priorities** within a lane: `User > Listing > Preview > Search >
  Preload`; on ties, FIFO over the submission order.
- **Reserved lanes** in the target model: file operations (2 workers),
  listing (1), preview (2). The comparison variant `shared` puts all jobs
  into one pool with 5 workers.
- **Cancellation:** a `CancelToken` is an `AtomicBool`. Waiting jobs are
  **removed** under the queue lock; running jobs check the flag between
  two non-interruptible work chunks.
- **Work** is a sequence of chunks of 4 ms each (variable via `--chunk-ms`),
  by default as `sleep`, optionally as a CPU spin (`--spin`).
- **Observation:** every job emits `Started`, `Finished{Completed|
  Cancelled}` or `QueuedCancelled` with an `Instant`. From these, p50/p90/p99
  and the makespan are computed.

This lets the spike measure the scheduler mechanics in isolation. Real
decode/copy costs and I/O wait times are not part of the measurement (see §7).

## 2. Measurement methodology

- **Load profile:** 120 hover requests at 10 ms intervals (100/s), 80 ms
  preview work each ±20 % deterministic jitter. One file operation (8 ms)
  every 25 ms, and at the start one listing job (60 ms).
- **`cancel`:** before each new hover request, the previous one is
  cancelled.
- **without `cancel`:** skipped requests keep running (anti-pattern).
- **Median of three runs** per cell; additionally one run with `--spin`.
- **Environment:** AMD Ryzen 7 PRO 7840U (16 threads), 29 GiB RAM, Linux 7.2.14,
  Rust 1.95, release build.
- **Reproduction:**

  The spike code has been removed from the repository; the commands
  apply to the version preserved in the git history.

  ```bash
  cd spikes/scheduler
  cargo test
  cargo run --release -- all
  cargo run --release -- all --spin
  cargo run --release -- storm --hovers 300 --preview-ms 120
  ```

## 3. Results

### 3.1 Preview storm

Values in ms, median of three runs. "started / finished / discarded" counts
preview jobs.

| Variant | User p50 | User p99 | User start p50 | started | finished | discarded | Cancel p50 | Cancel p99 | Listing | Makespan |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| dedicated + cancel | 8.1 | 8.3 | 0.0 | 120 | 1 | 119 | 2.1 | 2.3 | 61 | 1274 |
| dedicated, without cancel | 8.1 | 8.3 | 0.0 | 120 | 120 | 0 | – | – | 61 | 4882 |
| shared + priority + cancel | 8.1 | 8.2 | 0.0 | 120 | 1 | 119 | 2.1 | 2.3 | 61 | 1273 |
| shared + priority, without cancel | 17.3 | 51.6 | 9.2 | 120 | 120 | 0 | – | – | 61 | 2062 |
| shared + FIFO, without cancel | 427.4 | 807.4 | 419.3 | 120 | 120 | 0 | – | – | 61 | 2064 |

Observations:

- **Reserved lanes isolate completely.** File operations stay at
  8.1 ms p50 / 8.3 ms p99 and wait 0.0 ms, although the preview lane is
  saturated with 80 ms jobs. This also holds without cancellation: the price
  is only a longer makespan (4882 ms instead of 1274 ms), not a blocked UI.
- **Cancellation is the biggest lever.** With cancellation, 119 of 120 previews
  run at most one chunk (~2 ms) and are then discarded. Without cancellation
  all 120 previews run to completion (80 ms) – summed over two workers,
  that adds up to 4.9 s.
- **Priority helps, but does not replace lanes.** In a shared pool
  it keeps file operations at 17 ms p50 / 52 ms p99, while FIFO collapses
  to 427 ms / 807 ms (head-of-line blocking). With lanes, even
  FIFO is not critical, because the competition is missing.
- The combination `shared + priority + cancel` achieves the same values
  here as dedicated lanes, because the queue stays practically empty
  due to the removal of cancelled jobs. The difference only shows up for
  non-cancellable backlogs (rows 2 and 4/5).
- The listing stays at 61 ms in all variants; the reserved
  listing lane is not evicted by previews.

### 3.2 Cancellation latency by chunk size

Measured on a running 500 ms job, cancelling at varying phases within the
chunk. Values in ms, median of three runs (5 repetitions each).

| Chunk | Ack p50 | Ack p90 | Ack p99 | max |
|---:|---:|---:|---:|---:|
| 1 ms | 1.0 | 1.1 | 1.1 | 1.1 |
| 4 ms | 1.3 | 3.3 | 3.3 | 3.3 |
| 16 ms | 7.1 | 14.1 | 14.1 | 14.1 |
| 64 ms | 30.0 | 44.1 | 44.1 | 44.1 |

- The latency is, as expected, **bounded by the chunk size**; on top of
  that comes ~1 ms thread/timer overhead.
- **4 ms chunks** deliver p99 3.3 ms and thus fit under the 8 ms frame
  budget. 16 ms chunks already violate it (p99 14.1 ms), 64 ms chunks are
  unusable for visible previews (44.1 ms).
- Recommendation: **4–8 ms per checkable chunk** for preview, search streaming and
  progress reports.

### 3.3 Waiting job

A job that has not started yet is removed from the queue while the
single worker is busy with another job:

| Metric | Value |
|---|---:|
| Removal p50 | 0.001 ms |
| Removal p99 | 0.002 ms |
| Removal max | 0.002 ms |

The removal is a pure mutex-protected `Vec` operation. It is thus
about three orders of magnitude faster than waiting for the next
chunk boundary. For the product that means: **skipped jobs must be actively
removed from the queue**, not merely given a cancellation flag.

### 3.4 CPU-bound variant (`--spin`)

With `--spin`, the workers occupy the CPU instead of sleeping. On the
16-thread machine, the results barely change (dedicated + cancel:
8.0/8.1 ms; shared + FIFO without cancel: 410/777 ms). Five busy workers
do not compete with the measurement here. On two- or four-core
systems, higher latencies are to be expected; the lane count must then be
adapted to the core count.

## 4. Evaluation against the budgets from PLAN §6

| Budget | Goal | Result | Status |
|---|---|---|---|
| Cancellation latency | < 200 ms | 4 ms chunk: p99 3.3 ms | met |
| Main-thread work/frame | < 8 ms | scheduler itself ~0 ms; chunk 4 ms | met |
| File operation under preview load | no eviction | 8.3 ms p99 with lanes | met |
| File operation in the shared FIFO pool | – | 807 ms p99 | **not met** |
| Preview storm without cancellation | – | 4.9 s makespan with 2 workers | risk |
| Listing under preview load | independent | 61 ms in all variants | met |

The "shared FIFO pool" row is deliberately included as a counter-test: it
shows that the architecture is not saved by priorities alone.

## 5. Decisions for the product

1. **Reserved lanes are mandatory.** `zuki-scheduler` gets fixed pools for
   FileOps, Listing, Preview, Search, Plugin and Process. A single
   Tokio blocking pool or a `spawn_blocking` pool without lane semantics
   does not fulfill the isolation guarantee.
2. **Priority applies within the lane**, strictly FIFO on ties.
   Priority is the second line of defense for non-cancellable work,
   not a replacement for lanes.
3. **Cancellation is cooperative and chunked.** Running jobs check the token
   between 4–8 ms chunks. Waiting jobs are removed from the queue immediately.
4. **Preview controller limited to one running and one waiting
   request per slot.** New hover requests cancel the previous one; additionally
   check generation/epoch so that no stale result reaches the UI.
5. **Events are throttled.** `Started`/`Finished` per job are
   not critical; progress is coalesced to ~10 Hz before it reaches the
   main context.
6. **Queues are bounded.** Preview and preload jobs are coalesced or
   discarded, instead of growing unbounded. Without a cap, the O(n) removal
   is correct, but unnecessarily expensive.
7. **UI bridge:** feed results via `async-channel`/`mpsc` and
   `glib::MainContext::spawn_local`; the reducer stays free of
   blocking work.

## 6. Tests in the spike

`cargo test` checks ten cases, eight of them integration tests:

| Test | Statement |
|---|---|
| `higher_priority_wins_within_a_lane` | User job overtakes waiting previews |
| `fifo_is_preserved_without_priorities` | Without priority, submission order applies |
| `queued_job_is_removed_and_never_runs` | Cancellation before start produces no `Started` |
| `running_job_stops_at_the_next_chunk_boundary` | Running job ends as `Cancelled` within the chunk boundary |
| `dedicated_lanes_isolate_user_operations_from_a_preview_storm` | User job stays under 150 ms despite a saturated preview lane |
| `storm_with_cancellation_reports_all_jobs` | Every job has exactly one end event; discarded jobs are counted |
| `cancel_granularity_grows_with_chunk_size` | Larger chunks increase the cancellation latency |
| `queued_cancel_is_immediate` | Queue removal under 50 ms |
| `percentiles_use_nearest_rank`, `empty_values_have_no_summary` | Statistics helpers |

## 7. Limitations

- **Synthetic work.** The chunks are `sleep` or spin, no real
  syscalls, no disk I/O, no page cache. The values measure scheduler and
  cancellation mechanics, not copy throughput.
- **No backend behavior.** Whether a backend is decomposable into chunks at all
  is not answered by the spike; that is the central open question from §8.
- **One machine, three runs.** No CI/core-count variance, no NUMA, no
  cgroup limits.
- **`sleep` granularity.** 1 ms chunks are rounded up to ~1 ms
  by the OS timer; the absolute values are therefore rather upper bounds.
- **`SeqCst`** is stronger than necessary for the cancellation flag; in the
  product, `Release`/`Acquire` (or `Relaxed` with clean synchronization) suffice.

## 8. Risks and open items

1. **Monolithic backends are not cancellable.** `GdkPixbuf` decodes
   a 48 MP PNG in ~1 s in one go; `GtkSourceView::set_text` blocks for
   10 MiB ~87 ms. Both are a single, indivisible chunk. Countermeasures:
   pixel/byte budget **before** the decode, format-dependent scaled decode
   (JPEG), chunking of the text loading, and for pathological cases a
   killable subprocess. The 4 ms guarantee only holds for work that the
   provider itself chunks.
2. **PDF/video/archive:** A PDF page (~8–13 ms), a video frame (~58 ms)
   and an archive entry are natural chunks. The video frame breaks the
   8 ms budget; it counts as one chunk and remains asynchronous as a still.
   Archive listing becomes checkable per entry.
3. **Priority inversion.** A large high-priority job (e.g. copying a
   100 GB file) blocks the FileOps lane. Copying must be split internally
   into file/block chunks so that cancellation and fairness work.
4. **Queue cap missing in the spike.** Without a cap, a producer can flood
   the queue; in the product: max. 1 waiting preview job per slot, hard upper
   bounds and discarding by age.
5. **No test with real latency spikes.** Short freezes (GC, scheduler
   descheduling, I/O stall) were not injected; the p99 values are
   optimistic.
6. **Tokio integration** is not part of the spike. The product variant must
   either use an own lane pool for blocking work or
   bound Tokio's blocking pool per lane with semaphores; the latter is
   error-prone and must be tested separately.

## 9. Conclusion

The architecture from PLAN §3.4 holds. Reserved lanes prevent
head-of-line blocking reliably; priorities are the necessary protection for
non-cancellable work; cooperative cancellation with 4–8 ms chunks keeps the
latency within the frame budget. The most important limitation is not the
scheduler, but the **chunkability of the backends**: where a backend only
offers a monolithic call, the product must safeguard via budgets and,
where necessary, process isolation.

The decision is recorded in [ADR-0004](adr/0004-scheduler-cancellation.md).
