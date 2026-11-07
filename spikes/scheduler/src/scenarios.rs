//! Messszenarien: Preview-Sturm, Priorisierung, Lane-Isolation und
//! Abbruch-Latenz.

use std::collections::HashMap;
use std::thread;
use std::time::{Duration, Instant};

use crate::job::{CancelToken, JobId, Outcome, Priority};
use crate::observe::Collector;
use crate::scheduler::{CancelKind, JobHandle, Scheduler};
use crate::stats::{Summary, millis};
use crate::work::simulate;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolModel {
    /// Dateioperationen, Listing und Preview haben getrennte Lanes.
    Dedicated,
    /// Alle Jobs teilen sich einen Pool.
    Shared,
}

#[derive(Clone, Debug)]
pub struct StormConfig {
    pub hovers: u32,
    pub hover_interval: Duration,
    pub preview_work: Duration,
    pub user_work: Duration,
    pub user_interval: Duration,
    pub listing_work: Duration,
    /// Nicht-unterbrechbare Arbeitseinheit.
    pub chunk: Duration,
    pub preview_workers: usize,
    pub file_workers: usize,
    pub listing_workers: usize,
    /// `true` belegt die CPU statt zu schlafen (CPU-Konkurrenz).
    pub spin: bool,
    pub timeout: Duration,
}

impl Default for StormConfig {
    fn default() -> Self {
        Self {
            hovers: 120,
            hover_interval: Duration::from_millis(10),
            // 100 Hover/s gegen 5 Worker à 80 ms ⇒ 62,5 Jobs/s: Der Rückstau
            // wächst, sobald nicht abgebrochen wird.
            preview_work: Duration::from_millis(80),
            user_work: Duration::from_millis(8),
            user_interval: Duration::from_millis(25),
            listing_work: Duration::from_millis(60),
            chunk: Duration::from_millis(4),
            preview_workers: 2,
            file_workers: 2,
            listing_workers: 1,
            spin: false,
            timeout: Duration::from_secs(60),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StormVariant {
    pub label: &'static str,
    pub model: PoolModel,
    pub prioritize: bool,
    /// Übersprungene Hover-Anfragen werden aktiv abgebrochen.
    pub cancel: bool,
}

pub struct StormResult {
    pub label: String,
    pub makespan_ms: f64,
    pub user_latency: Option<Summary>,
    pub user_start_latency: Option<Summary>,
    pub preview_submitted: usize,
    pub preview_started: usize,
    pub preview_completed: usize,
    pub preview_cancelled: usize,
    pub cancel_ack: Option<Summary>,
    pub listing_ms: Option<f64>,
    pub missing: usize,
}

#[derive(Clone, Copy, Debug)]
enum Category {
    User,
    Preview,
    Listing,
}

pub fn default_variants() -> Vec<StormVariant> {
    vec![
        StormVariant {
            label: "dediziert + cancel",
            model: PoolModel::Dedicated,
            prioritize: true,
            cancel: true,
        },
        StormVariant {
            label: "dediziert, ohne cancel",
            model: PoolModel::Dedicated,
            prioritize: true,
            cancel: false,
        },
        StormVariant {
            label: "shared + Priorität + cancel",
            model: PoolModel::Shared,
            prioritize: true,
            cancel: true,
        },
        StormVariant {
            label: "shared + Priorität, ohne cancel",
            model: PoolModel::Shared,
            prioritize: true,
            cancel: false,
        },
        StormVariant {
            label: "shared + FIFO, ohne cancel",
            model: PoolModel::Shared,
            prioritize: false,
            cancel: false,
        },
    ]
}

pub fn run_storm(cfg: &StormConfig, variant: &StormVariant) -> StormResult {
    let total_workers = cfg.file_workers + cfg.listing_workers + cfg.preview_workers;
    let (pools, file_pool, listing_pool, preview_pool) = match variant.model {
        PoolModel::Dedicated => (
            vec![cfg.file_workers, cfg.listing_workers, cfg.preview_workers],
            0,
            1,
            2,
        ),
        PoolModel::Shared => (vec![total_workers], 0, 0, 0),
    };

    let (scheduler, rx) = Scheduler::new(&pools, variant.prioritize);
    let mut collector = Collector::new(rx);
    let mut records: Vec<(JobHandle, Category)> = Vec::new();
    let mut cancels: HashMap<JobId, Instant> = HashMap::new();

    let listing = scheduler.submit(
        listing_pool,
        Priority::Listing,
        job_work(cfg.listing_work, cfg.chunk, cfg.spin),
    );
    collector.track(&listing);
    records.push((listing, Category::Listing));

    let started = Instant::now();
    let mut previous_preview: Option<JobHandle> = None;
    let mut last_user = Instant::now();

    for step in 0..cfg.hovers {
        thread::sleep(cfg.hover_interval);

        if variant.cancel
            && let Some(previous) = previous_preview.take()
        {
            let at = Instant::now();
            if previous.cancel() != CancelKind::Finished {
                cancels.insert(previous.id(), at);
            }
        }

        // Deterministisches Jitter: 80–120 % der Basisarbeit.
        let jitter = 0.8 + 0.4 * (((u64::from(step) * 37) % 100) as f64 / 100.0);
        let work = cfg.preview_work.mul_f64(jitter).max(cfg.chunk * 2);
        let handle = scheduler.submit(
            preview_pool,
            Priority::Preview,
            job_work(work, cfg.chunk, cfg.spin),
        );
        collector.track(&handle);
        records.push((handle.clone(), Category::Preview));
        previous_preview = Some(handle);

        if last_user.elapsed() >= cfg.user_interval {
            let user = scheduler.submit(
                file_pool,
                Priority::User,
                job_work(cfg.user_work, cfg.chunk, cfg.spin),
            );
            collector.track(&user);
            records.push((user, Category::User));
            last_user = Instant::now();
        }
    }

    let expected = records.len();
    let missing = collector.drain_until(expected, cfg.timeout);

    let mut user_latencies = Vec::new();
    let mut user_start_latencies = Vec::new();
    let mut cancel_acks = Vec::new();
    let mut preview_submitted = 0;
    let mut preview_started = 0;
    let mut preview_completed = 0;
    let mut preview_cancelled = 0;
    let mut listing_ms = None;
    let mut last_finish = started;

    for (handle, category) in &records {
        let Some(observation) = collector.get(handle.id()) else {
            continue;
        };
        if let Some(finished) = observation.finished_at() {
            last_finish = last_finish.max(finished);
        }

        match category {
            Category::User => {
                if let Some(finished) = observation.finished_at() {
                    user_latencies.push(millis(finished.duration_since(observation.submitted)));
                }
                if let Some(start) = observation.started {
                    user_start_latencies.push(millis(start.duration_since(observation.submitted)));
                }
            }
            Category::Preview => {
                preview_submitted += 1;
                if observation.started.is_some() {
                    preview_started += 1;
                }
                match observation.terminal {
                    Some((_, Outcome::Completed)) => preview_completed += 1,
                    Some((_, Outcome::Cancelled)) => preview_cancelled += 1,
                    None if observation.queued_cancelled.is_some() => preview_cancelled += 1,
                    None => {}
                }
            }
            Category::Listing => {
                listing_ms = observation
                    .finished_at()
                    .map(|finished| millis(finished.duration_since(observation.submitted)));
            }
        }
    }

    for (id, cancelled_at) in cancels {
        let Some(observation) = collector.get(id) else {
            continue;
        };
        let ack = observation.queued_cancelled.or(match observation.terminal {
            Some((at, Outcome::Cancelled)) => Some(at),
            _ => None,
        });
        if let Some(ack) = ack {
            cancel_acks.push(millis(ack.duration_since(cancelled_at)));
        }
    }

    StormResult {
        label: variant.label.to_string(),
        makespan_ms: millis(last_finish.duration_since(started)),
        user_latency: Summary::of(&user_latencies),
        user_start_latency: Summary::of(&user_start_latencies),
        preview_submitted,
        preview_started,
        preview_completed,
        preview_cancelled,
        cancel_ack: Summary::of(&cancel_acks),
        listing_ms,
        missing,
    }
}

pub fn run_matrix(cfg: &StormConfig) -> Vec<StormResult> {
    default_variants()
        .iter()
        .map(|variant| run_storm(cfg, variant))
        .collect()
}

/// Ein Job aus `total` Arbeit, zerlegt in `chunk`-Stücke.
fn job_work(
    total: Duration,
    chunk: Duration,
    spin: bool,
) -> impl FnOnce(&CancelToken) -> bool + Send + 'static {
    let chunk = chunk.max(Duration::from_millis(1));
    let chunks = (total.as_secs_f64() / chunk.as_secs_f64()).round().max(1.0) as u32;
    move |token| simulate(chunks, chunk, spin, token)
}

// ------------------------------------------------------------ Abbruch-Latenz

pub struct CancelRow {
    pub chunk_ms: u64,
    pub ack: Summary,
}

/// Misst, wie lange ein laufender Job nach `cancel()` bis zum Chunk-Rand
/// braucht. Erwartung: Die Latenz liegt in der Größenordnung der Chunk-Dauer.
pub fn cancel_granularity(repeats: usize) -> Vec<CancelRow> {
    let mut rows = Vec::new();
    for chunk_ms in [1u64, 4, 16, 64] {
        let mut acks = Vec::new();
        for repeat in 0..repeats {
            let (scheduler, rx) = Scheduler::new(&[1], true);
            let mut collector = Collector::new(rx);
            let handle = scheduler.submit(
                0,
                Priority::Preview,
                job_work(
                    Duration::from_millis(500),
                    Duration::from_millis(chunk_ms),
                    false,
                ),
            );
            collector.track(&handle);
            // Unterschiedliche Phase im Chunk treffen, damit nicht zufällig
            // immer kurz vor dem Rand abgebrochen wird.
            let phase = (repeat as u64 * 7) % chunk_ms;
            thread::sleep(Duration::from_millis(20 + phase));
            let cancelled_at = Instant::now();
            handle.cancel();
            collector.drain_until(1, Duration::from_secs(5));
            if let Some(observation) = collector.get(handle.id()) {
                let ack = observation.queued_cancelled.or(match observation.terminal {
                    Some((at, Outcome::Cancelled)) => Some(at),
                    _ => None,
                });
                if let Some(ack) = ack {
                    acks.push(millis(ack.duration_since(cancelled_at)));
                }
            }
        }
        if let Some(ack) = Summary::of(&acks) {
            rows.push(CancelRow { chunk_ms, ack });
        }
    }
    rows
}

/// Misst das Entfernen eines noch wartenden Jobs aus der Queue.
pub fn queued_cancel(repeats: usize) -> Option<Summary> {
    let mut acks = Vec::new();
    for _ in 0..repeats {
        let (scheduler, rx) = Scheduler::new(&[1], true);
        let mut collector = Collector::new(rx);
        let gate = scheduler.submit(
            0,
            Priority::User,
            job_work(Duration::from_millis(150), Duration::from_millis(10), false),
        );
        collector.track(&gate);
        thread::sleep(Duration::from_millis(10));

        let victim = scheduler.submit(
            0,
            Priority::Preview,
            job_work(Duration::from_millis(50), Duration::from_millis(10), false),
        );
        collector.track(&victim);
        let cancelled_at = Instant::now();
        let kind = victim.cancel();
        debug_assert_eq!(kind, CancelKind::Queued);
        collector.drain_until(2, Duration::from_secs(5));
        if let Some(observation) = collector.get(victim.id())
            && let Some(ack) = observation.queued_cancelled
        {
            acks.push(millis(ack.duration_since(cancelled_at)));
        }
    }
    Summary::of(&acks)
}

// ------------------------------------------------------------ Darstellung

pub fn storm_table(results: &[StormResult]) -> String {
    let mut out = String::new();
    out.push_str(
        "| Variante | User p50 | User p99 | User-Start p50 | Preview gestartet | fertig | verworfen | Cancel-Ack p50 | Cancel-Ack p99 | Listing | Makespan |\n",
    );
    out.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n");
    for result in results {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {:.0} ms |\n",
            result.label,
            ms_field(result.user_latency, |summary| summary.p50),
            ms_field(result.user_latency, |summary| summary.p99),
            ms_field(result.user_start_latency, |summary| summary.p50),
            result.preview_started,
            result.preview_completed,
            result.preview_cancelled,
            ms_field(result.cancel_ack, |summary| summary.p50),
            ms_field(result.cancel_ack, |summary| summary.p99),
            result
                .listing_ms
                .map(|value| format!("{value:.0} ms"))
                .unwrap_or_else(|| "–".into()),
            result.makespan_ms,
        ));
    }
    out
}

pub fn cancel_table(rows: &[CancelRow]) -> String {
    let mut out = String::new();
    out.push_str("| Chunk | Ack p50 | Ack p90 | Ack p99 | max |\n");
    out.push_str("|---:|---:|---:|---:|---:|\n");
    for row in rows {
        out.push_str(&format!(
            "| {} ms | {:.1} ms | {:.1} ms | {:.1} ms | {:.1} ms |\n",
            row.chunk_ms, row.ack.p50, row.ack.p90, row.ack.p99, row.ack.max
        ));
    }
    out
}

fn ms_field(summary: Option<Summary>, pick: impl Fn(&Summary) -> f64) -> String {
    summary
        .map(|summary| format!("{:.1} ms", pick(&summary)))
        .unwrap_or_else(|| "–".into())
}
