//! Jobs, priorities, cancellation marks and scheduler events.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// A lower numeric value means higher priority.
///
/// The order follows PLAN §3.4:
/// User File Ops > Listing > visible preview > search > Preload.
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

/// Reserved worker lane. The order is stable and matches the
/// lane configuration in [`crate::scheduler::LaneConfig`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Lane {
    FileOps = 0,
    Listing = 1,
    Preview = 2,
    Search = 3,
    Plugin = 4,
    Process = 5,
}

impl Lane {
    pub const ALL: [Lane; 6] = [
        Lane::FileOps,
        Lane::Listing,
        Lane::Preview,
        Lane::Search,
        Lane::Plugin,
        Lane::Process,
    ];

    pub fn index(self) -> usize {
        self as usize
    }
}

/// Sequential job ID, starting at 1 per scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub u64);

/// Cooperative cancellation mark. It is checked between two chunks.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Result of a job from the worker's point of view.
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
    /// The worker has taken the job from the queue and is starting work.
    Started { job: JobId, at: Instant },
    /// The job is finished — regularly or by cancellation.
    Finished {
        job: JobId,
        at: Instant,
        outcome: Outcome,
    },
    /// A still-waiting job was removed from the queue. It never runs.
    QueuedCancelled { job: JobId, at: Instant },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_order_matches_plan() {
        // Lower value = higher priority: User > Listing > Preview >
        // Search > Preload (PLAN §3.4).
        assert!(Priority::User < Priority::Listing);
        assert!(Priority::Listing < Priority::Preview);
        assert!(Priority::Preview < Priority::Search);
        assert!(Priority::Search < Priority::Preload);
        assert_eq!(Priority::User.to_string(), "user");
        assert_eq!(Priority::Preload.to_string(), "preload");
    }

    #[test]
    fn lane_all_matches_repr() {
        assert_eq!(Lane::ALL.len(), 6);
        for lane in Lane::ALL {
            assert_eq!(Lane::ALL[lane.index()], lane);
        }
    }

    #[test]
    fn cancel_token_is_shared_across_clones() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        clone.cancel();
        assert!(token.is_cancelled());
        assert!(clone.is_cancelled());
    }

    #[test]
    fn outcome_display() {
        assert_eq!(Outcome::Completed.to_string(), "completed");
        assert_eq!(Outcome::Cancelled.to_string(), "cancelled");
    }
}
