//! Sammelt Scheduler-Ereignisse und ordnet sie den eingereichten Jobs zu.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::job::{Event, JobId, Outcome};
use crate::scheduler::JobHandle;

/// Beobachteter Lebenslauf eines Jobs.
#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub submitted: Instant,
    pub started: Option<Instant>,
    pub terminal: Option<(Instant, Outcome)>,
    pub queued_cancelled: Option<Instant>,
}

impl Observation {
    /// Endzeitpunkt, egal ob fertig oder abgebrochen.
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

    /// Muss direkt nach `submit` aufgerufen werden, damit kein Ereignis
    /// verloren geht (Ereignisse werden erst beim Sammeln gelesen).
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

    /// Liest Ereignisse, bis `expected` Jobs einen Endzustand haben.
    /// Rückgabe: Anzahl der Jobs ohne Endzustand (0 = vollständig).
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
