//! Jobs, Prioritäten, Abbruchmarken und Scheduler-Ereignisse.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Niedriger Zahlenwert bedeutet höhere Priorität.
///
/// Die Reihenfolge folgt PLAN §3.4:
/// User File Ops > Listing > sichtbare Preview > Suche > Preload.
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

/// Fortlaufende Job-ID, pro Scheduler beginnend bei 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JobId(pub u64);

/// Kooperative Abbruchmarke. Sie wird zwischen zwei Chunks geprüft.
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

/// Ergebnis eines Jobs aus Sicht des Workers.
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

/// Ereignisse, die der Scheduler an den Beobachter sendet.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// Der Worker hat den Job aus der Queue genommen und beginnt die Arbeit.
    Started { job: JobId, at: Instant },
    /// Der Job ist beendet – regulär oder durch Abbruch.
    Finished {
        job: JobId,
        at: Instant,
        outcome: Outcome,
    },
    /// Ein noch wartender Job wurde aus der Queue entfernt. Er läuft nie.
    QueuedCancelled { job: JobId, at: Instant },
}
