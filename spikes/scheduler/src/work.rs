//! Simulation nicht-unterbrechbarer Arbeits-Chunks.

use std::thread;
use std::time::{Duration, Instant};

use crate::job::CancelToken;

/// Führt `chunks` Arbeitsstücke à `chunk` aus.
///
/// Zwischen den Chunks wird das Abbruchsignal geprüft. Rückgabe ist `false`,
/// sobald der Job abgebrochen wurde.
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

/// Belegt die CPU für die angegebene Dauer (Modell für echte Decode-Arbeit).
fn spin_for(duration: Duration) {
    let started = Instant::now();
    while started.elapsed() < duration {
        std::hint::spin_loop();
    }
}
