//! Jobs, priorities, cancellation tokens, and scheduler events.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// A lower numeric value means higher priority.
///
/// The order follows PLAN §3.4:
/// User File Ops > Listing > visible preview > search > preload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Priority {
    User = 0,
    Listing = 1,
    Preview = 2,
    Search = 3,
    Preload = 4,
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::User => "user",
            Self::Listing => "listing",
            Self::Preview => "preview",
            Self::Search => "search",
            Self::Preload => "preload",
        };
        f.write_str(name)
    }
}

/// Sequential job ID, starting at 1 per scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub u64);

/// Cooperative cancellation token. It is checked between two chunks.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Outcome of a job from the worker's perspective.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Cancelled,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Completed => f.write_str("completed"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

/// Events that the scheduler sends to the observer.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// The worker has taken the job from the queue and begins working.
    Started { job: JobId, at: Instant },
    /// The job has ended – normally or through cancellation.
    Finished {
        job: JobId,
        at: Instant,
        outcome: Outcome,
    },
    /// A still-waiting job was removed from the queue. It never runs.
    QueuedCancelled { job: JobId, at: Instant },
}
