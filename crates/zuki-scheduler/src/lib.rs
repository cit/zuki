//! Reserved worker lanes, priorities and cooperative cancellation.
//!
//! The architecture follows ADR-0004: each lane has its own threads and a
//! own queue. Within a lane the higher priority wins, on a tie
//! FIFO applies. Running jobs check a [`CancelToken`] between
//! non-interruptible chunks.

pub mod job;
pub mod scheduler;

pub use job::{CancelToken, Event, JobId, Lane, Outcome, Priority};
pub use scheduler::{CancelKind, JobHandle, LaneConfig, Scheduler};
