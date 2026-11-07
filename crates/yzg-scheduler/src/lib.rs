//! Reservierte Worker-Lanes, Prioritäten und kooperativer Abbruch.
//!
//! Die Architektur folgt ADR-0004: Jede Lane besitzt eigene Threads und eine
//! eigene Queue. Innerhalb einer Lane gewinnt die höhere Priorität, bei
//! Gleichstand gilt FIFO. Laufende Jobs prüfen ein [`CancelToken`] zwischen
//! nicht-unterbrechbaren Chunks.

pub mod job;
pub mod scheduler;

pub use job::{CancelToken, Event, JobId, Lane, Outcome, Priority};
pub use scheduler::{CancelKind, JobHandle, LaneConfig, Scheduler};
