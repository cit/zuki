//! Scheduler spike: reserved worker lanes, priorities, and cooperative
//! cancellation for file operations, listing, and preview.
//!
//! The spike models work as sequences of non-preemptible chunks. This
//! matches the product: a decode/copy chunk runs to completion, after which
//! the cancellation signal is checked. This makes it possible to measure
//! how expensive cancellation is as a function of chunk size.

pub mod job;
pub mod observe;
pub mod scenarios;
pub mod scheduler;
pub mod stats;
pub mod work;

pub use job::{CancelToken, Event, JobId, Outcome, Priority};
pub use observe::{Collector, Observation};
pub use scheduler::{CancelKind, JobHandle, Scheduler};
