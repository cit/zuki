//! Verhaltenstests für Priorität, FIFO, Abbruch und Lane-Isolation.

use std::thread;
use std::time::{Duration, Instant};

use scheduler_spike::scenarios::{
    PoolModel, StormConfig, StormVariant, cancel_granularity, queued_cancel, run_storm,
};
use scheduler_spike::stats::millis;
use scheduler_spike::work::simulate;
use scheduler_spike::{CancelKind, Collector, Outcome, Priority, Scheduler};

const CHUNK: Duration = Duration::from_millis(2);

fn work(total_ms: u64) -> impl FnOnce(&scheduler_spike::CancelToken) -> bool + Send + 'static {
    let chunks = (total_ms / 2).max(1) as u32;
    move |token| simulate(chunks, CHUNK, false, token)
}

#[test]
fn higher_priority_wins_within_a_lane() {
    let (scheduler, rx) = Scheduler::new(&[1], true);
    let mut collector = Collector::new(rx);

    // Gate blockiert den einzigen Worker, damit alle folgenden Jobs warten.
    let gate = scheduler.submit(0, Priority::User, work(80));
    collector.track(&gate);
    thread::sleep(Duration::from_millis(20));

    let low_a = scheduler.submit(0, Priority::Preview, work(10));
    let low_b = scheduler.submit(0, Priority::Preview, work(10));
    let high = scheduler.submit(0, Priority::User, work(10));
    for handle in [&low_a, &low_b, &high] {
        collector.track(handle);
    }

    collector.drain_until(4, Duration::from_secs(5));
    let low_start = collector.get(low_a.id()).unwrap().started.unwrap();
    let high_start = collector.get(high.id()).unwrap().started.unwrap();
    assert!(
        high_start < low_start,
        "User-Job muss vor Preview starten (high={high_start:?}, low={low_start:?})"
    );
}

#[test]
fn fifo_is_preserved_without_priorities() {
    let (scheduler, rx) = Scheduler::new(&[1], false);
    let mut collector = Collector::new(rx);

    let gate = scheduler.submit(0, Priority::User, work(80));
    collector.track(&gate);
    thread::sleep(Duration::from_millis(20));

    let first = scheduler.submit(0, Priority::Preview, work(10));
    let second = scheduler.submit(0, Priority::User, work(10));
    for handle in [&first, &second] {
        collector.track(handle);
    }

    collector.drain_until(3, Duration::from_secs(5));
    let first_start = collector.get(first.id()).unwrap().started.unwrap();
    let second_start = collector.get(second.id()).unwrap().started.unwrap();
    assert!(
        first_start < second_start,
        "FIFO muss die Reihenfolge halten"
    );
}

#[test]
fn queued_job_is_removed_and_never_runs() {
    let (scheduler, rx) = Scheduler::new(&[1], true);
    let mut collector = Collector::new(rx);

    let gate = scheduler.submit(0, Priority::User, work(150));
    collector.track(&gate);
    thread::sleep(Duration::from_millis(20));

    let victim = scheduler.submit(0, Priority::Preview, work(50));
    collector.track(&victim);
    assert_eq!(victim.cancel(), CancelKind::Queued);

    collector.drain_until(2, Duration::from_secs(5));
    let observation = collector.get(victim.id()).unwrap();
    assert!(
        observation.started.is_none(),
        "abgebrochener Job darf nicht starten"
    );
    assert!(observation.queued_cancelled.is_some());
}

#[test]
fn running_job_stops_at_the_next_chunk_boundary() {
    let (scheduler, rx) = Scheduler::new(&[1], true);
    let mut collector = Collector::new(rx);

    let handle = scheduler.submit(0, Priority::Preview, work(1_000));
    collector.track(&handle);
    thread::sleep(Duration::from_millis(30));

    let cancelled_at = Instant::now();
    assert_eq!(handle.cancel(), CancelKind::Running);
    collector.drain_until(1, Duration::from_secs(5));

    let observation = collector.get(handle.id()).unwrap();
    let (finished_at, outcome) = observation
        .terminal
        .expect("Job muss ein Endereignis liefern");
    assert_eq!(outcome, Outcome::Cancelled);
    let latency = millis(finished_at.duration_since(cancelled_at));
    assert!(latency < 250.0, "Abbruch dauerte {latency:.1} ms");
}

#[test]
fn dedicated_lanes_isolate_user_operations_from_a_preview_storm() {
    let (scheduler, rx) = Scheduler::new(&[1, 1], true);
    let mut collector = Collector::new(rx);

    // Preview-Lane mit vier langen Jobs sättigen.
    let mut previews = Vec::new();
    for _ in 0..4 {
        let handle = scheduler.submit(0, Priority::Preview, work(200));
        collector.track(&handle);
        previews.push(handle);
    }

    let user = scheduler.submit(1, Priority::User, work(10));
    collector.track(&user);
    collector.drain_until(5, Duration::from_secs(5));

    let observation = collector.get(user.id()).unwrap();
    let finished = observation.finished_at().expect("User-Job muss enden");
    let latency = millis(finished.duration_since(observation.submitted));
    assert!(
        latency < 150.0,
        "User-Job wartete {latency:.1} ms auf die Preview-Lane"
    );
}

#[test]
fn storm_with_cancellation_reports_all_jobs() {
    let config = StormConfig {
        hovers: 20,
        hover_interval: Duration::from_millis(5),
        preview_work: Duration::from_millis(30),
        timeout: Duration::from_secs(10),
        ..StormConfig::default()
    };
    let result = run_storm(
        &config,
        &StormVariant {
            label: "test",
            model: PoolModel::Dedicated,
            prioritize: true,
            cancel: true,
        },
    );

    assert_eq!(result.missing, 0, "alle Jobs brauchen ein Endereignis");
    assert_eq!(
        result.preview_completed + result.preview_cancelled,
        result.preview_submitted
    );
    assert!(result.preview_cancelled > 0, "Sturm muss Jobs verwerfen");
    assert!(
        result.cancel_ack.is_some(),
        "Abbruch-Latenz muss messbar sein"
    );
}

#[test]
fn cancel_granularity_grows_with_chunk_size() {
    let rows = cancel_granularity(2);
    assert_eq!(rows.len(), 4);
    assert!(
        rows.last().unwrap().ack.p50 > rows.first().unwrap().ack.p50,
        "größere Chunks müssen die Abbruch-Latenz erhöhen"
    );
}

#[test]
fn queued_cancel_is_immediate() {
    let summary = queued_cancel(3).expect("Messwerte");
    assert!(
        summary.max < 50.0,
        "Queue-Entfernung dauerte bis zu {:.3} ms",
        summary.max
    );
}
