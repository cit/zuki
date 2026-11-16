//! Thread pool with reserved lanes, a priority queue, and cancellation.
//!
//! Each lane has its own worker threads. This way a preview flood cannot
//! crowd out file operations, even when the preview lane is full.
//! Within a lane the higher priority wins; on a tie, FIFO
//! (submission order) applies.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::job::{CancelToken, Event, JobId, Outcome, Priority};

type WorkUnit = Box<dyn FnOnce(&CancelToken) -> bool + Send + 'static>;

/// Result of a `cancel()` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelKind {
    /// The job was still queued and was removed from the queue.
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
    running: HashSet<JobId>,
    closed: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    cv: Condvar,
}

struct Lane {
    tx: Sender<Event>,
    prioritize: bool,
    shared: Arc<Shared>,
}

impl Lane {
    fn enqueue(&self, job: QueuedJob) {
        let mut inner = self.shared.inner.lock().expect("lane mutex");
        inner.queue.push(job);
        drop(inner);
        self.shared.cv.notify_one();
    }

    fn cancel(&self, id: JobId) -> CancelKind {
        let mut inner = self.shared.inner.lock().expect("lane mutex");
        if inner.running.contains(&id) {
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
    lane: Arc<Lane>,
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

    /// Cancels the job. Waiting jobs are removed from the queue immediately;
    /// running jobs stop at the next chunk boundary.
    pub fn cancel(&self) -> CancelKind {
        self.token.cancel();
        self.lane.cancel(self.id)
    }
}

/// Fixed pool of `pool_sizes.len()` lanes, each with its own worker count.
pub struct Scheduler {
    lanes: Vec<Arc<Lane>>,
    handles: Option<Vec<JoinHandle<()>>>,
    next_id: AtomicU64,
    prioritize: bool,
}

impl Scheduler {
    /// `pool_sizes[i]` is the worker count of lane `i`.
    ///
    /// `prioritize = false` switches to pure FIFO to make the benefit of
    /// prioritization measurable.
    pub fn new(pool_sizes: &[usize], prioritize: bool) -> (Self, Receiver<Event>) {
        assert!(
            !pool_sizes.is_empty() && pool_sizes.iter().all(|&size| size > 0),
            "every lane needs at least one worker"
        );

        let (tx, rx) = mpsc::channel();
        let mut lanes = Vec::with_capacity(pool_sizes.len());
        let mut handles = Vec::new();

        for &size in pool_sizes {
            let shared = Arc::new(Shared {
                inner: Mutex::new(Inner::default()),
                cv: Condvar::new(),
            });
            let lane = Arc::new(Lane {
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

    /// Submits a job to lane `pool`. `work` returns `true` when all
    /// chunks have finished normally.
    pub fn submit<F>(&self, pool: usize, priority: Priority, work: F) -> JobHandle
    where
        F: FnOnce(&CancelToken) -> bool + Send + 'static,
    {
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

fn worker(lane: Arc<Lane>) {
    loop {
        let job = {
            let mut inner = lane.shared.inner.lock().expect("lane mutex");
            loop {
                if inner.closed {
                    return;
                }
                if let Some(index) = pick(&inner.queue, lane.prioritize) {
                    let job = inner.queue.remove(index);
                    inner.running.insert(job.id);
                    break job;
                }
                inner = lane.shared.cv.wait(inner).expect("lane condvar");
            }
        };

        let _ = lane.tx.send(Event::Started {
            job: job.id,
            at: Instant::now(),
        });
        let completed = (job.work)(&job.token);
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
