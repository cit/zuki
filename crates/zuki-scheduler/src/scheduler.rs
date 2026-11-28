//! Thread pool with reserved lanes, priority queue and cancellation.
//!
//! Each lane has its own worker threads. That way a preview flood cannot
//! displace the file operations, even if the preview lane is full.
//! Within a lane the higher priority wins; on a tie
//! FIFO (submission order) applies.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::job::{CancelToken, Event, JobId, Lane, Outcome, Priority};

type WorkUnit = Box<dyn FnOnce(&CancelToken) -> bool + Send + 'static>;

/// Result of a `cancel()` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelKind {
    /// The job was still waiting and was removed from the queue.
    Queued,
    /// The job was running; the signal takes effect at the next chunk boundary.
    Running,
    /// The job had already finished.
    Finished,
}

struct QueuedJob {
    id: JobId,
    priority: Priority,
    seq: u64,
    token: CancelToken,
    work: WorkUnit,
}

#[derive(Default)]
struct Inner {
    queue: Vec<QueuedJob>,
    /// Running job id → its token, so `close()` can cancel jobs that are
    /// in flight (the token is otherwise only reachable inside `worker`).
    running: HashMap<JobId, CancelToken>,
    closed: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    cv: Condvar,
}

struct LaneState {
    tx: Sender<Event>,
    prioritize: bool,
    shared: Arc<Shared>,
}

impl LaneState {
    fn enqueue(&self, job: QueuedJob) {
        let mut inner = self.shared.inner.lock().expect("lane mutex");
        inner.queue.push(job);
        drop(inner);
        self.shared.cv.notify_one();
    }

    fn cancel(&self, id: JobId) -> CancelKind {
        let mut inner = self.shared.inner.lock().expect("lane mutex");
        if inner.running.contains_key(&id) {
            return CancelKind::Running;
        }
        if let Some(index) = inner.queue.iter().position(|job| job.id == id) {
            inner.queue.remove(index);
            drop(inner);
            let _ = self.tx.send(Event::QueuedCancelled {
                job: id,
                at: Instant::now(),
            });
            return CancelKind::Queued;
        }
        CancelKind::Finished
    }

    fn close(&self) {
        let mut inner = self.shared.inner.lock().expect("lane mutex");
        inner.closed = true;
        // Cancel everything still pending: queued jobs never run, running
        // jobs stop at their next chunk boundary. Drop joins the workers
        // afterwards, so an un-cancelled in-flight job would block exit.
        for job in inner.queue.drain(..) {
            job.token.cancel();
        }
        for token in inner.running.values() {
            token.cancel();
        }
        drop(inner);
        self.shared.cv.notify_all();
    }
}

/// Handle to a submitted job.
#[derive(Clone)]
pub struct JobHandle {
    id: JobId,
    token: CancelToken,
    submitted: Instant,
    lane: Arc<LaneState>,
}

impl JobHandle {
    pub fn id(&self) -> JobId {
        self.id
    }

    pub fn submitted(&self) -> Instant {
        self.submitted
    }

    pub fn token(&self) -> &CancelToken {
        &self.token
    }

    /// Cancels the job. Waiting jobs are removed from the queue immediately,
    /// running jobs stop at the next chunk boundary.
    pub fn cancel(&self) -> CancelKind {
        self.token.cancel();
        self.lane.cancel(self.id)
    }
}

/// Worker counts of the six reserved lanes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneConfig {
    sizes: [usize; 6],
}

impl LaneConfig {
    pub fn new(
        file_ops: usize,
        listing: usize,
        preview: usize,
        search: usize,
        plugin: usize,
        process: usize,
    ) -> Self {
        let sizes = [file_ops, listing, preview, search, plugin, process];
        assert!(
            sizes.iter().all(|&size| size > 0),
            "every lane needs at least one worker"
        );
        Self { sizes }
    }

    /// All lanes with the same worker count (for tests and small systems).
    pub fn uniform(size: usize) -> Self {
        Self::new(size, size, size, size, size, size)
    }

    /// Defaults adapted to the core count.
    pub fn for_cores(cores: usize) -> Self {
        let cores = cores.max(1);
        Self::new(
            (cores / 4).clamp(2, 8),
            (cores / 8).clamp(1, 4),
            (cores / 4).clamp(2, 4),
            (cores / 8).clamp(1, 2),
            (cores / 4).clamp(1, 4),
            (cores / 8).clamp(1, 2),
        )
    }

    pub fn lane(&self, lane: Lane) -> usize {
        self.sizes[lane.index()]
    }

    pub fn sizes(&self) -> &[usize; 6] {
        &self.sizes
    }
}

/// Fixed pool of six lanes, each with its own worker count.
pub struct Scheduler {
    lanes: Vec<Arc<LaneState>>,
    handles: Option<Vec<JoinHandle<()>>>,
    next_id: AtomicU64,
    prioritize: bool,
}

impl Scheduler {
    /// Builds all six lanes from `config`.
    ///
    /// `prioritize = false` switches to pure FIFO, to make the benefit of
    /// prioritization measurable.
    pub fn new(config: &LaneConfig, prioritize: bool) -> (Self, Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let mut lanes = Vec::with_capacity(Lane::ALL.len());
        let mut handles = Vec::new();

        for spec in Lane::ALL {
            let size = config.lane(spec);
            let shared = Arc::new(Shared {
                inner: Mutex::new(Inner::default()),
                cv: Condvar::new(),
            });
            let lane = Arc::new(LaneState {
                tx: tx.clone(),
                prioritize,
                shared,
            });
            for _ in 0..size {
                let lane = Arc::clone(&lane);
                handles.push(thread::spawn(move || worker(lane)));
            }
            lanes.push(lane);
        }

        let scheduler = Self {
            lanes,
            handles: Some(handles),
            next_id: AtomicU64::new(1),
            prioritize,
        };
        (scheduler, rx)
    }

    pub fn prioritize(&self) -> bool {
        self.prioritize
    }

    /// Submits a job into lane `pool`. `work` returns `true` when all
    /// chunks have finished regularly.
    pub fn submit<F>(&self, lane: Lane, priority: Priority, work: F) -> JobHandle
    where
        F: FnOnce(&CancelToken) -> bool + Send + 'static,
    {
        let pool = lane.index();
        debug_assert!(pool < self.lanes.len());
        let id = JobId(self.next_id.fetch_add(1, Ordering::Relaxed));
        let token = CancelToken::new();
        let submitted = Instant::now();
        let lane = Arc::clone(&self.lanes[pool]);
        lane.enqueue(QueuedJob {
            id,
            priority,
            seq: id.0,
            token: token.clone(),
            work: Box::new(work),
        });
        JobHandle {
            id,
            token,
            submitted,
            lane,
        }
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        for lane in &self.lanes {
            lane.close();
        }
        if let Some(handles) = self.handles.take() {
            for handle in handles {
                let _ = handle.join();
            }
        }
    }
}

fn worker(lane: Arc<LaneState>) {
    loop {
        let job = {
            let mut inner = lane.shared.inner.lock().expect("lane mutex");
            loop {
                if inner.closed {
                    return;
                }
                if let Some(index) = pick(&inner.queue, lane.prioritize) {
                    let job = inner.queue.remove(index);
                    inner.running.insert(job.id, job.token.clone());
                    break job;
                }
                inner = lane.shared.cv.wait(inner).expect("lane condvar");
            }
        };

        let _ = lane.tx.send(Event::Started {
            job: job.id,
            at: Instant::now(),
        });
        // A panicking job must not take the worker thread down: a panic
        // in a std::thread::spawn closure aborts the whole process.
        // Catch it, report the job as cancelled, and keep serving.
        let completed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (job.work)(&job.token)))
                .unwrap_or(false);
        let outcome = if completed && !job.token.is_cancelled() {
            Outcome::Completed
        } else {
            Outcome::Cancelled
        };

        {
            let mut inner = lane.shared.inner.lock().expect("lane mutex");
            inner.running.remove(&job.id);
        }
        let _ = lane.tx.send(Event::Finished {
            job: job.id,
            at: Instant::now(),
            outcome,
        });
    }
}

/// Picks the next job: highest priority, on a tie the smallest sequence.
fn pick(queue: &[QueuedJob], prioritize: bool) -> Option<usize> {
    queue
        .iter()
        .enumerate()
        .min_by_key(|(_, job)| {
            let rank = if prioritize { job.priority as u8 } else { 0 };
            (rank, job.seq)
        })
        .map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(5);

    /// Waits for the `Finished` event of `job` and returns its outcome.
    fn wait_finished(rx: &mpsc::Receiver<Event>, job: JobId) -> Outcome {
        loop {
            match rx.recv_timeout(TIMEOUT) {
                Ok(Event::Finished {
                    job: id, outcome, ..
                }) if id == job => return outcome,
                Ok(_) => {}
                Err(_) => panic!("timeout waiting for Finished({job:?})"),
            }
        }
    }

    // Priority/FIFO/cancel/panic/drop behavior is covered by the
    // integration tests in tests/scheduler.rs; the unit tests below pin
    // what those do not reach.

    #[test]
    fn job_ids_are_sequential_from_one() {
        let (sched, _rx) = Scheduler::new(&LaneConfig::uniform(1), true);
        let a = sched.submit(Lane::Plugin, Priority::User, |_t| true);
        let b = sched.submit(Lane::Process, Priority::User, |_t| true);
        assert_eq!(a.id(), JobId(1));
        assert_eq!(b.id(), JobId(2));
    }

    #[test]
    fn cancelling_a_finished_job_reports_finished() {
        let (sched, rx) = Scheduler::new(&LaneConfig::uniform(1), true);
        let job = sched.submit(Lane::Plugin, Priority::User, |_t| true);
        assert_eq!(wait_finished(&rx, job.id()), Outcome::Completed);
        assert_eq!(job.cancel(), CancelKind::Finished);
    }

    #[test]
    #[should_panic(expected = "every lane needs at least one worker")]
    fn lane_config_rejects_zero_workers() {
        LaneConfig::new(0, 1, 1, 1, 1, 1);
    }

    #[test]
    fn lane_config_for_cores_clamps_to_bounds() {
        // cores < 4 clamps to the minimums, > 32 to the maximums.
        let small = LaneConfig::for_cores(0);
        assert_eq!(small.sizes(), &[2, 1, 2, 1, 1, 1]);
        let big = LaneConfig::for_cores(128);
        assert_eq!(big.sizes(), &[8, 4, 4, 2, 4, 2]);
    }
}
