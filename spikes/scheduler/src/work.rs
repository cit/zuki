//! Simulation of non-preemptible work chunks.

use std::thread;
use std::time::{Duration, Instant};

use crate::job::CancelToken;

/// Executes `chunks` work pieces of `chunk` each.
///
/// Between chunks the cancellation signal is checked. The return value is
/// `false` once the job has been cancelled.
pub fn simulate(chunks: u32, chunk: Duration, spin: bool, token: &CancelToken) -> bool {
    for _ in 0..chunks {
        if token.is_cancelled() {
            return false;
        }
        if !chunk.is_zero() {
            if spin {
                spin_for(chunk);
            } else {
                thread::sleep(chunk);
            }
        }
    }
    !token.is_cancelled()
}

/// Occupies the CPU for the given duration (model for real decode work).
fn spin_for(duration: Duration) {
    let started = Instant::now();
    while started.elapsed() < duration {
        std::hint::spin_loop();
    }
}
