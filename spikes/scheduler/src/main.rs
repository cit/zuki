//! CLI für den Scheduler-Spike.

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
                        "Warnung: {} Jobs ohne Endereignis in '{}'",
                        result.missing, result.label
                    );
                }
            }
            eprintln!("Gesamtdauer: {:.1} s", started.elapsed().as_secs_f64());
        }
        "cancel" => {
            print_config(&config);
            let rows = cancel_granularity(repeats);
            println!("\n{}", cancel_table(&rows));
            if let Some(summary) = queued_cancel(repeats) {
                println!(
                    "\nWartender Job entfernt: p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms (n={})",
                    summary.p50, summary.p99, summary.max, summary.count
                );
            }
        }
        "all" => {
            print_config(&config);
            let started = std::time::Instant::now();
            let results = run_matrix(&config);
            println!("\n## Preview-Sturm\n\n{}", storm_table(&results));
            let rows = cancel_granularity(repeats);
            println!(
                "\n## Abbruch-Latenz nach Chunk-Größe\n\n{}",
                cancel_table(&rows)
            );
            if let Some(summary) = queued_cancel(repeats) {
                println!(
                    "\n## Wartender Job\n\nEntfernen aus der Queue: p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms (n={})\n",
                    summary.p50, summary.p99, summary.max, summary.count
                );
            }
            if results.iter().any(|result| result.missing > 0) {
                eprintln!("Warnung: mindestens ein Job ohne Endereignis");
            }
            eprintln!("Gesamtdauer: {:.1} s", started.elapsed().as_secs_f64());
        }
        "help" | "--help" | "-h" => usage(),
        other => {
            eprintln!("Unbekannter Befehl: {other}\n");
            usage();
            return ExitCode::FAILURE;
        }
    }

    ExitCode::SUCCESS
}

fn usage() {
    println!(
        r#"scheduler-spike <storm|cancel|all> [Optionen]

  storm   Messmatrix: dedizierte vs. geteilte Lanes, Priorität, Abbruch
  cancel  Abbruch-Latenz eines laufenden und eines wartenden Jobs
  all     beides (Default)

Optionen:
  --hovers N             Anzahl Hover-Anfragen (Default: 120)
  --hover-ms N           Abstand der Hover-Anfragen (Default: 10)
  --preview-ms N         Arbeit je Preview (Default: 40)
  --user-ms N            Arbeit je Dateioperation (Default: 8)
  --user-every-ms N      Abstand der Dateioperationen (Default: 25)
  --listing-ms N         Arbeit des Listing-Jobs (Default: 60)
  --chunk-ms N           nicht-unterbrechbare Arbeitseinheit (Default: 4)
  --preview-workers N    Worker der Preview-Lane (Default: 2)
  --file-workers N       Worker der Datei-Lane (Default: 2)
  --listing-workers N    Worker der Listing-Lane (Default: 1)
  --repeats N            Wiederholungen der Abbruch-Messung (Default: 5)
  --spin                 CPU belegen statt schlafen (CPU-Konkurrenz)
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
                .ok_or_else(|| format!("{name} erwartet einen Wert"))
        };
        let mut number = |name: &str| -> Result<u64, String> {
            let raw = value(name)?;
            raw.parse()
                .map_err(|_| format!("{name}: ungültige Zahl '{raw}'"))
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
            other => return Err(format!("Unbekannte Option: {other}")),
        }
        index += 1;
    }

    if config.hovers == 0 || config.preview_workers == 0 || config.file_workers == 0 {
        return Err("hovers und Worker-Zahlen müssen > 0 sein".into());
    }
    if config.chunk.is_zero() || config.hover_interval.is_zero() {
        return Err("chunk-ms und hover-ms müssen > 0 sein".into());
    }
    if *repeats == 0 {
        return Err("repeats muss > 0 sein".into());
    }
    Ok(())
}

fn print_config(config: &StormConfig) {
    println!("# Scheduler-Spike");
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
