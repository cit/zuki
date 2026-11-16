//! CLI for the scheduler spike.

use std::process::ExitCode;
use std::time::Duration;

use scheduler_spike::scenarios::{
    StormConfig, cancel_granularity, cancel_table, queued_cancel, run_matrix, storm_table,
};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "all".into());

    let mut config = StormConfig::default();
    let mut repeats = 5usize;
    let mut rest: Vec<String> = args.collect();
    if let Err(error) = parse_options(&mut rest, &mut config, &mut repeats) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }

    match command.as_str() {
        "storm" => {
            print_config(&config);
            let started = std::time::Instant::now();
            let results = run_matrix(&config);
            println!("\n{}", storm_table(&results));
            for result in &results {
                if result.missing > 0 {
                    eprintln!(
                        "Warning: {} jobs without a terminal event in '{}'",
                        result.missing, result.label
                    );
                }
            }
            eprintln!("Total time: {:.1} s", started.elapsed().as_secs_f64());
        }
        "cancel" => {
            print_config(&config);
            let rows = cancel_granularity(repeats);
            println!("\n{}", cancel_table(&rows));
            if let Some(summary) = queued_cancel(repeats) {
                println!(
                    "\nQueued job removed: p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms (n={})",
                    summary.p50, summary.p99, summary.max, summary.count
                );
            }
        }
        "all" => {
            print_config(&config);
            let started = std::time::Instant::now();
            let results = run_matrix(&config);
            println!("\n## Preview storm\n\n{}", storm_table(&results));
            let rows = cancel_granularity(repeats);
            println!(
                "\n## Cancellation latency by chunk size\n\n{}",
                cancel_table(&rows)
            );
            if let Some(summary) = queued_cancel(repeats) {
                println!(
                    "\n## Queued job\n\nRemoval from the queue: p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms (n={})\n",
                    summary.p50, summary.p99, summary.max, summary.count
                );
            }
            if results.iter().any(|result| result.missing > 0) {
                eprintln!("Warning: at least one job without a terminal event");
            }
            eprintln!("Total time: {:.1} s", started.elapsed().as_secs_f64());
        }
        "help" | "--help" | "-h" => usage(),
        other => {
            eprintln!("Unknown command: {other}\n");
            usage();
            return ExitCode::FAILURE;
        }
    }

    ExitCode::SUCCESS
}

fn usage() {
    println!(
        r#"scheduler-spike <storm|cancel|all> [options]

  storm   benchmark matrix: dedicated vs. shared lanes, priority, cancellation
  cancel  cancellation latency of a running and a queued job
  all     both (default)

Options:
  --hovers N             number of hover requests (default: 120)
  --hover-ms N           distance between hover requests (default: 10)
  --preview-ms N         work per preview (default: 40)
  --user-ms N            work per file operation (default: 8)
  --user-every-ms N      distance between file operations (default: 25)
  --listing-ms N         work of the listing job (default: 60)
  --chunk-ms N           non-preemptible work unit (default: 4)
  --preview-workers N    workers of the preview lane (default: 2)
  --file-workers N       workers of the file lane (default: 2)
  --listing-workers N    workers of the listing lane (default: 1)
  --repeats N            repetitions of the cancellation measurement (default: 5)
  --spin                 occupy the CPU instead of sleeping (CPU contention)
"#
    );
}

fn parse_options(
    args: &mut [String],
    config: &mut StormConfig,
    repeats: &mut usize,
) -> Result<(), String> {
    let mut index = 0;
    while index < args.len() {
        let option = args[index].clone();
        let mut value = |name: &str| -> Result<String, String> {
            index += 1;
            args.get(index)
                .cloned()
                .ok_or_else(|| format!("{name} expects a value"))
        };
        let mut number = |name: &str| -> Result<u64, String> {
            let raw = value(name)?;
            raw.parse()
                .map_err(|_| format!("{name}: invalid number '{raw}'"))
        };

        match option.as_str() {
            "--hovers" => config.hovers = number("--hovers")? as u32,
            "--hover-ms" => config.hover_interval = Duration::from_millis(number("--hover-ms")?),
            "--preview-ms" => config.preview_work = Duration::from_millis(number("--preview-ms")?),
            "--user-ms" => config.user_work = Duration::from_millis(number("--user-ms")?),
            "--user-every-ms" => {
                config.user_interval = Duration::from_millis(number("--user-every-ms")?)
            }
            "--listing-ms" => config.listing_work = Duration::from_millis(number("--listing-ms")?),
            "--chunk-ms" => config.chunk = Duration::from_millis(number("--chunk-ms")?),
            "--preview-workers" => config.preview_workers = number("--preview-workers")? as usize,
            "--file-workers" => config.file_workers = number("--file-workers")? as usize,
            "--listing-workers" => config.listing_workers = number("--listing-workers")? as usize,
            "--repeats" => *repeats = number("--repeats")? as usize,
            "--spin" => config.spin = true,
            other => return Err(format!("Unknown option: {other}")),
        }
        index += 1;
    }

    if config.hovers == 0 || config.preview_workers == 0 || config.file_workers == 0 {
        return Err("hovers and worker counts must be > 0".into());
    }
    if config.chunk.is_zero() || config.hover_interval.is_zero() {
        return Err("chunk-ms and hover-ms must be > 0".into());
    }
    if *repeats == 0 {
        return Err("repeats must be > 0".into());
    }
    Ok(())
}

fn print_config(config: &StormConfig) {
    println!("# Scheduler spike");
    println!(
        "hovers={} hover_ms={} preview_ms={} user_ms={} user_every_ms={} listing_ms={} chunk_ms={} workers(preview/file/listing)={}/{}/{} spin={}",
        config.hovers,
        config.hover_interval.as_millis(),
        config.preview_work.as_millis(),
        config.user_work.as_millis(),
        config.user_interval.as_millis(),
        config.listing_work.as_millis(),
        config.chunk.as_millis(),
        config.preview_workers,
        config.file_workers,
        config.listing_workers,
        config.spin,
    );
}
