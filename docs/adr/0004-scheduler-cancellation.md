# ADR-0004: Scheduler, reserved lanes and cooperative cancellation

- **Status:** Accepted
- **Date:** 2026-11-05
- **Context:** M0 scheduler spike
  ([SPIKE-REPORT-scheduler.md](../SPIKE-REPORT-scheduler.md))
- **Affected documents:** [`PLAN.md`](../PLAN.md),
  [`ADR-0002`](0002-preview-backends.md)

## Context

PLAN §3.4 provided for pools and priorities but left open how blocking
work is actually isolated and how quickly a cancellation takes effect. The
spike compared five variants under preview storm and measured cancellation
latency as a function of chunk size.

Key findings:

- In a shared pool with FIFO, file operations wait up to **807 ms**
  (p99) despite having the highest priority.
- With reserved lanes they stay at **8,3 ms** p99 — even without cancellation.
- A running job is cancelled in **3,3 ms** p99 with 4 ms chunks, but not
  until **44,1 ms** with 64 ms chunks.
- A waiting job is removed from the queue in **~2 µs**.

## Decisions

### 1. Fixed lanes instead of a shared blocking pool

`zuki-scheduler` runs separate pools with their own threads:

| Lane | Default workers | Contents |
|---|---:|---|
| FileOps | 4–8 | Copy, Move, Delete, Trash, Extract |
| Listing | 2–4 | `read_dir`, Stat, MIME, Watcher |
| Preview | 2–4 | Decode, PDF, archive listing, video frame |
| Search | 1–2 | `fd`/`rg` processes and parsers |
| Plugin | 2–4 | Lua tasks, Custom Previewer |
| Process | 2 | Shell, opener, external tools |

Blocking CPU work runs **never** on the main thread and **never** in an
unstructured Tokio blocking pool. Tokio remains responsible for asynchronous I/O
and subprocesses.

**Rationale:** a shared pool can only protect the UI through priorities;
with FIFO, latency collapses. Lanes provide the isolation guarantee
regardless of queue state.

### 2. Strict priority within the lane, FIFO on ties

Order: User > Listing > Preview > Search > Preload. The priority is
the second line of defense for non-cancellable work, not a replacement for
lanes.

**Rationale:** in the shared pool, priority reduces p99 from 807 ms to 52 ms —
better, but worse than dedicated lanes (8,3 ms).

### 3. Cooperative cancellation with 4–8 ms chunks

Every job receives a `CancellationToken`. Running work checks it between
two chunks; a chunk is the smallest non-interruptible unit.

- Preview/text/search: 4–8 ms.
- PDF page, archive entry: naturally chunked (8–13 ms or per entry).
- Video frame: one chunk (~58 ms); asynchronous only, not in the frame budget.
- Copy: per file/block, not per overall operation.

Monolithic backend calls (e.g. `GdkPixbuf` decode of a 48 MP PNG)
cannot be interrupted. For those, budgets apply **before** the call and,
where applicable, process isolation (ADR-0002).

### 4. Waiting jobs are removed, not just marked

`cancel()` removes the job under the queue lock and emits
`QueuedCancelled`. The flag alone is not sufficient, because otherwise the job would only
be released on the pop.

**Rationale:** removal costs ~2 µs; waiting for the chunk edge or
the next pop costs milliseconds to seconds.

### 5. Bounded queues and coalescing

- Per preview slot, at most one running and one waiting job.
- A new request cancels the previous one and carries a generation/epoch.
- Hard upper limits per lane; preview/preload jobs are dropped by age
  instead of being buffered unboundedly.
- Progress is coalesced at ~10 Hz; `Started`/`Finished` per job remain
  intact.

## Alternatives

| Alternative | Rejected because |
|---|---|
| One Tokio blocking pool + priorities | no isolation; FIFO p99 807 ms |
| Only priorities, no lanes | does not protect against non-cancellable backlogs |
| Only lanes, no priorities | works in the test, but allows no precedence within a lane |
| Cancellation via flag only | waiting jobs occupy queue slots and delay the pop |
| Large chunks (64 ms) | cancellation p99 44 ms, perceptibly sluggish |
| `spawn_blocking` per job without a lane semaphore | Tokio provides no pool isolation |

## Consequences

- `zuki-scheduler` becomes its own crate with lane configuration,
  `JobHandle`, `CancelToken` and an event stream to the main context.
- The UI layer knows no threads: it sends jobs and receives finished
  snapshots via `glib::MainContext::spawn_local`.
- Preview, search and copy providers must break their work into checkable chunks;
  this becomes part of their interface contract.
- Benchmarks/CI check: cancellation p99 < 16 ms with 4 ms chunks, user p99 under
  preview storm < 50 ms, no `Started` after a queued `cancel`.
- Worker counts remain configurable; defaults adapt to the core count
  (small systems: fewer preview/fileops workers).
- The `SeqCst` marker from the spike is reduced to `Acquire`/`Release`
  in the product.
