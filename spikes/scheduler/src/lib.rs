//! Scheduler-Spike: reservierte Worker-Lanes, Prioritäten und kooperativer
//! Abbruch für Dateioperationen, Listing und Preview.
//!
//! Der Spike modelliert Arbeit als Folgen nicht-unterbrechbarer Chunks. Das
//! entspricht dem Produkt: Ein Decode-/Copy-Chunk läuft zu Ende, danach wird
//! das Abbruchsignal geprüft. So lässt sich messen, wie teuer Abbruch in
//! Abhängigkeit von der Chunk-Größe ist.

pub mod job;
pub mod observe;
pub mod scenarios;
pub mod scheduler;
pub mod stats;
pub mod work;

pub use job::{CancelToken, Event, JobId, Outcome, Priority};
pub use observe::{Collector, Observation};
pub use scheduler::{CancelKind, JobHandle, Scheduler};
