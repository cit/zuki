//! Collects scheduler events and assigns them to the submitted jobs.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::job::{Event, JobId, Outcome};
use crate::scheduler::JobHandle;

/// Observed lifecycle of a job.
#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub submitted: Instant,
    pub started: Option<Instant>,
    pub terminal: Option<(Instant, Outcome)>,
    pub queued_cancelled: Option<Instant>,
}

impl Observation {
    /// End timestamp, whether finished or cancelled.
    pub fn finished_at(&self) -> Option<Instant> {
        self.terminal.map(|(at, _)| at).or(self.queued_cancelled)
    }
}

pub struct Collector {
    rx: Receiver<Event>,
    jobs: HashMap<JobId, Observation>,
}

impl Collector {
    pub fn new(rx: Receiver<Event>) -> Self {
        Self {
            rx,
            jobs: HashMap::new(),
        }
    }

    /// Must be called directly after `submit` so that no event is lost
    /// (events are only read when collecting).
    pub fn track(&mut self, handle: &JobHandle) {
        self.jobs.insert(
            handle.id(),
            Observation {
                submitted: handle.submitted(),
                started: None,
                terminal: None,
                queued_cancelled: None,
            },
        );
    }

    /// Reads events until `expected` jobs have a terminal state.
    /// Returns: number of jobs without a terminal state (0 = complete).
    pub fn drain_until(&mut self, expected: usize, timeout: Duration) -> usize {
        let deadline = Instant::now() + timeout;
        loop {
            let terminal = self.terminal_count();
            if terminal >= expected {
                return 0;
            }
            let now = Instant::now();
            if now >= deadline {
                return expected - terminal;
            }
            match self.rx.recv_timeout(deadline - now) {
                Ok(event) => self.apply(event),
                Err(_) => return expected - terminal,
            }
        }
    }

    pub fn get(&self, id: JobId) -> Option<&Observation> {
        self.jobs.get(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&JobId, &Observation)> {
        self.jobs.iter()
    }

    pub fn terminal_count(&self) -> usize {
        self.jobs
            .values()
            .filter(|observation| {
                observation.terminal.is_some() || observation.queued_cancelled.is_some()
            })
            .count()
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Started { job, at } => {
                if let Some(observation) = self.jobs.get_mut(&job) {
                    observation.started = Some(at);
                }
            }
            Event::Finished { job, at, outcome } => {
                if let Some(observation) = self.jobs.get_mut(&job) {
                    observation.terminal = Some((at, outcome));
                }
            }
            Event::QueuedCancelled { job, at } => {
                if let Some(observation) = self.jobs.get_mut(&job) {
                    observation.queued_cancelled = Some(at);
                }
            }
        }
    }
}
