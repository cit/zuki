//! Verhaltenstests für Priorität, FIFO, Abbruch und Lane-Isolation.

use std::thread;
use std::time::{Duration, Instant};

use yzg_scheduler::{CancelKind, CancelToken, JobHandle, Lane, LaneConfig, Priority, Scheduler};

const CHUNK: Duration = Duration::from_millis(2);

fn work(total_ms: u64) -> impl FnOnce(&CancelToken) -> bool + Send + 'static {
    let chunks = (total_ms / 2).max(1) as u32;
    move |token| {
        for _ in 0..chunks {
            if token.is_cancelled() {
                return false;
            }
            thread::sleep(CHUNK);
        }
        true
    }
}

/// Sammelt Ereignisse im Hintergrund, damit der Kanal nicht vollläuft.
struct Events {
    rx: std::sync::mpsc::Receiver<yzg_scheduler::Event>,
    started: Vec<(yzg_scheduler::JobId, Instant)>,
}

impl Events {
    fn new(rx: std::sync::mpsc::Receiver<yzg_scheduler::Event>) -> Self {
        Self {
            rx,
            started: Vec::new(),
        }
    }

    fn started_at(&mut self, handle: &JobHandle) -> Option<Instant> {
        while let Ok(event) = self.rx.try_recv() {
            if let yzg_scheduler::Event::Started { job, at } = event {
                self.started.push((job, at));
            }
        }
        self.started
            .iter()
            .find(|(job, _)| *job == handle.id())
            .map(|(_, at)| *at)
    }

    fn wait_started(&mut self, handle: &JobHandle) -> Instant {
        loop {
            if let Some(at) = self.started_at(handle) {
                return at;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
}

fn one_lane() -> (Scheduler, Events) {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), true);
    (scheduler, Events::new(rx))
}

#[test]
fn all_lane_indices_are_stable() {
    assert_eq!(Lane::ALL.len(), 6);
    assert_eq!(Lane::FileOps.index(), 0);
    assert_eq!(Lane::Process.index(), 5);
    assert_eq!(LaneConfig::uniform(2).lane(Lane::Preview), 2);
}

#[test]
fn higher_priority_wins_within_a_lane() {
    let (scheduler, mut events) = one_lane();

    // Gate blockiert den einzigen Worker, damit alle folgenden Jobs warten.
    let gate = scheduler.submit(Lane::FileOps, Priority::User, work(100));
    events.wait_started(&gate);

    let low = scheduler.submit(Lane::FileOps, Priority::Preview, work(10));
    let high = scheduler.submit(Lane::FileOps, Priority::User, work(10));
    let high_start = events.wait_started(&high);
    let low_start = events.wait_started(&low);

    assert!(
        high_start < low_start,
        "User-Job muss vor Preview starten (high={high_start:?}, low={low_start:?})"
    );
}

#[test]
fn fifo_is_preserved_without_priorities() {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), false);
    let mut events = Events::new(rx);

    let gate = scheduler.submit(Lane::FileOps, Priority::User, work(100));
    events.wait_started(&gate);

    let first = scheduler.submit(Lane::FileOps, Priority::Preview, work(10));
    let second = scheduler.submit(Lane::FileOps, Priority::User, work(10));
    let first_start = events.wait_started(&first);
    let second_start = events.wait_started(&second);

    assert!(
        first_start < second_start,
        "FIFO muss die Reihenfolge halten"
    );
}

#[test]
fn queued_job_is_removed_and_never_runs() {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), true);

    let _gate = scheduler.submit(Lane::FileOps, Priority::User, work(200));
    thread::sleep(Duration::from_millis(20));

    let victim = scheduler.submit(Lane::FileOps, Priority::Preview, work(50));
    assert_eq!(victim.cancel(), CancelKind::Queued);

    let mut started_victim = false;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(yzg_scheduler::Event::Started { job, .. }) if job == victim.id() => {
                started_victim = true;
                break;
            }
            Ok(yzg_scheduler::Event::QueuedCancelled { job, .. }) if job == victim.id() => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    assert!(!started_victim, "abgebrochener Job darf nicht starten");
}

#[test]
fn running_job_stops_at_the_next_chunk_boundary() {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), true);

    let handle = scheduler.submit(Lane::FileOps, Priority::Preview, work(1_000));
    thread::sleep(Duration::from_millis(30));

    let cancelled_at = Instant::now();
    assert_eq!(handle.cancel(), CancelKind::Running);

    let mut finished = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(yzg_scheduler::Event::Finished { job, at, outcome }) if job == handle.id() => {
                finished = Some((at, outcome));
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let (at, outcome) = finished.expect("Job muss ein Endereignis liefern");
    assert_eq!(outcome, yzg_scheduler::Outcome::Cancelled);
    let latency = at.duration_since(cancelled_at).as_secs_f64() * 1000.0;
    assert!(latency < 250.0, "Abbruch dauerte {latency:.1} ms");
}

#[test]
fn dedicated_lanes_isolate_user_operations_from_a_preview_storm() {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), true);

    // Preview-Lane mit langen Jobs sättigen.
    for _ in 0..4 {
        scheduler.submit(Lane::Preview, Priority::Preview, work(200));
    }

    let submitted = Instant::now();
    let user = scheduler.submit(Lane::FileOps, Priority::User, work(10));

    let mut finished = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(yzg_scheduler::Event::Finished { job, .. }) if job == user.id() => {
                finished = true;
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    assert!(finished, "User-Job muss enden");
    let latency = submitted.elapsed().as_secs_f64() * 1000.0;
    assert!(
        latency < 150.0,
        "User-Job wartete {latency:.1} ms auf die Preview-Lane"
    );
}
