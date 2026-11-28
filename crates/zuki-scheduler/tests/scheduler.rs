//! Behavior tests for priority, FIFO, cancellation, lane isolation,
//! panic survival and drop-time cancellation.

use std::thread;
use std::time::{Duration, Instant};

use zuki_scheduler::{CancelKind, CancelToken, JobHandle, Lane, LaneConfig, Priority, Scheduler};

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

/// Collects events in the background so the channel does not fill up.
struct Events {
    rx: std::sync::mpsc::Receiver<zuki_scheduler::Event>,
    started: Vec<(zuki_scheduler::JobId, Instant)>,
}

impl Events {
    fn new(rx: std::sync::mpsc::Receiver<zuki_scheduler::Event>) -> Self {
        Self {
            rx,
            started: Vec::new(),
        }
    }

    fn started_at(&mut self, handle: &JobHandle) -> Option<Instant> {
        while let Ok(event) = self.rx.try_recv() {
            if let zuki_scheduler::Event::Started { job, at } = event {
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

    // The gate blocks the only worker, so all following jobs wait.
    let gate = scheduler.submit(Lane::FileOps, Priority::User, work(100));
    events.wait_started(&gate);

    let low = scheduler.submit(Lane::FileOps, Priority::Preview, work(10));
    let high = scheduler.submit(Lane::FileOps, Priority::User, work(10));
    let high_start = events.wait_started(&high);
    let low_start = events.wait_started(&low);

    assert!(
        high_start < low_start,
        "User job must start before preview (high={high_start:?}, low={low_start:?})"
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

    assert!(first_start < second_start, "FIFO must preserve the order");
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
            Ok(zuki_scheduler::Event::Started { job, .. }) if job == victim.id() => {
                started_victim = true;
                break;
            }
            Ok(zuki_scheduler::Event::QueuedCancelled { job, .. }) if job == victim.id() => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }

    assert!(!started_victim, "aborted job must not start");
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
            Ok(zuki_scheduler::Event::Finished { job, at, outcome }) if job == handle.id() => {
                finished = Some((at, outcome));
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let (at, outcome) = finished.expect("job must deliver a finish event");
    assert_eq!(outcome, zuki_scheduler::Outcome::Cancelled);
    let latency = at.duration_since(cancelled_at).as_secs_f64() * 1000.0;
    assert!(latency < 250.0, "cancellation took {latency:.1} ms");
}

#[test]
fn dedicated_lanes_isolate_user_operations_from_a_preview_storm() {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), true);

    // Saturate the preview lane with long jobs.
    for _ in 0..4 {
        scheduler.submit(Lane::Preview, Priority::Preview, work(200));
    }

    let submitted = Instant::now();
    let user = scheduler.submit(Lane::FileOps, Priority::User, work(10));

    let mut finished = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(zuki_scheduler::Event::Finished { job, .. }) if job == user.id() => {
                finished = true;
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    assert!(finished, "user job must finish");
    let latency = submitted.elapsed().as_secs_f64() * 1000.0;
    assert!(
        latency < 150.0,
        "user job waited {latency:.1} ms on the preview lane"
    );
}

#[test]
fn panicking_job_does_not_kill_the_worker() {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), true);

    let panicky = scheduler.submit(Lane::FileOps, Priority::User, |_token| panic!("boom"));
    let next = scheduler.submit(Lane::FileOps, Priority::User, work(10));

    let mut panicky_outcome = None;
    let mut next_finished = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(zuki_scheduler::Event::Finished { job, outcome, .. }) if job == panicky.id() => {
                panicky_outcome = Some(outcome)
            }
            Ok(zuki_scheduler::Event::Finished { job, .. }) if job == next.id() => {
                next_finished = true;
            }
            Ok(_) => {}
            Err(_) => break,
        }
        if panicky_outcome.is_some() && next_finished {
            break;
        }
    }

    // The panicking job reports as cancelled (the worker caught the panic),
    // and the following job ran on the same worker thread.
    assert_eq!(
        panicky_outcome,
        Some(zuki_scheduler::Outcome::Cancelled),
        "panicking job must deliver a finish event"
    );
    assert!(next_finished, "worker must keep serving after a panic");
}

#[test]
fn drop_cancels_queued_jobs() {
    let (scheduler, _rx) = Scheduler::new(&LaneConfig::uniform(1), true);

    let _gate = scheduler.submit(Lane::FileOps, Priority::User, work(200));
    thread::sleep(Duration::from_millis(20));
    let victim = scheduler.submit(Lane::FileOps, Priority::Preview, work(50));
    assert!(!victim.token().is_cancelled());

    // Drop while a job is running and one is queued: the queued job's
    // token must be cancelled, and the drop must not hang (the running
    // gate is cancelled too and stops at its next chunk boundary).
    let dropped_at = Instant::now();
    drop(scheduler);
    let join_latency = dropped_at.elapsed().as_secs_f64() * 1000.0;
    assert!(
        join_latency < 1000.0,
        "drop waited {join_latency:.1} ms for cancelled jobs"
    );

    assert!(
        victim.token().is_cancelled(),
        "queued job must be cancelled on scheduler drop"
    );
}

#[test]
fn drop_cancels_running_job_at_the_next_chunk_boundary() {
    let (scheduler, rx) = Scheduler::new(&LaneConfig::uniform(1), true);

    let completed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done = completed.clone();
    let handle = scheduler.submit(Lane::FileOps, Priority::User, move |token| {
        // 500 chunks x 2 ms = a full second if nobody cancels.
        for _ in 0..500 {
            if token.is_cancelled() {
                return false;
            }
            thread::sleep(CHUNK);
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        true
    });
    // Wait until the worker has taken the job (it is running now).
    let mut started = false;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok(zuki_scheduler::Event::Started { job, .. }) =
            rx.recv_timeout(Duration::from_millis(10))
            && job == handle.id()
        {
            started = true;
            break;
        }
    }
    assert!(started, "job must have started");

    drop(scheduler);

    assert!(
        !completed.load(std::sync::atomic::Ordering::Relaxed),
        "running job must not run to completion when the scheduler is dropped"
    );
}
