//! Thread-Pool mit reservierten Lanes, Prioritäts-Queue und Abbruch.
//!
//! Jede Lane hat eigene Worker-Threads. Damit kann eine Preview-Flut die
//! Dateioperationen nicht verdrängen, selbst wenn die Preview-Lane voll ist.
//! Innerhalb einer Lane gewinnt die höhere Priorität; bei Gleichstand gilt
//! FIFO (Submission-Reihenfolge).

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::job::{CancelToken, Event, JobId, Outcome, Priority};

type WorkUnit = Box<dyn FnOnce(&CancelToken) -> bool + Send + 'static>;

/// Ergebnis eines `cancel()`-Aufrufs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelKind {
    /// Der Job wartete noch und wurde aus der Queue entfernt.
    Queued,
    /// Der Job lief; das Signal wird am nächsten Chunk-Rand wirksam.
    Running,
    /// Der Job war bereits beendet.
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

/// Handle auf einen eingereichten Job.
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

    /// Bricht den Job ab. Wartende Jobs werden sofort aus der Queue entfernt,
    /// laufende Jobs stoppen am nächsten Chunk-Rand.
    pub fn cancel(&self) -> CancelKind {
        self.token.cancel();
        self.lane.cancel(self.id)
    }
}

/// Fester Pool aus `pool_sizes.len()` Lanes mit je eigener Worker-Zahl.
pub struct Scheduler {
    lanes: Vec<Arc<Lane>>,
    handles: Option<Vec<JoinHandle<()>>>,
    next_id: AtomicU64,
    prioritize: bool,
}

impl Scheduler {
    /// `pool_sizes[i]` ist die Worker-Zahl der Lane `i`.
    ///
    /// `prioritize = false` schaltet auf reines FIFO um, um den Nutzen der
    /// Priorisierung messbar zu machen.
    pub fn new(pool_sizes: &[usize], prioritize: bool) -> (Self, Receiver<Event>) {
        assert!(
            !pool_sizes.is_empty() && pool_sizes.iter().all(|&size| size > 0),
            "jede Lane braucht mindestens einen Worker"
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

    /// Reicht einen Job in Lane `pool` ein. `work` liefert `true`, wenn alle
    /// Chunks regulär beendet wurden.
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

/// Wählt den nächsten Job: höchste Priorität, bei Gleichstand kleinste Sequenz.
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
