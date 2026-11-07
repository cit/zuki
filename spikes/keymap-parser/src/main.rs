use keymap_spike::{Context, KeyEvent, Keymap, TargetOs, format_chord, parse_key};
use std::path::PathBuf;
use std::process::ExitCode;

struct Options {
    preset: PathBuf,
    user: Option<PathBuf>,
    target: TargetOs,
    which: Option<(Context, Vec<KeyEvent>)>,
    resolve: Option<(Context, Vec<KeyEvent>)>,
    actions: bool,
    quiet: bool,
    bench_load: Option<u32>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let options = parse_args()?;

    if let Some(iterations) = options.bench_load {
        let text = std::fs::read_to_string(&options.preset)
            .map_err(|error| format!("{}: {error}", options.preset.display()))?;
        // Warmup, damit der erste Parse nicht die Messung dominiert.
        let _ =
            Keymap::load_preset_str(&text, options.target).map_err(|error| error.to_string())?;

        let start = std::time::Instant::now();
        for _ in 0..iterations {
            let map = Keymap::load_preset_str(&text, options.target)
                .map_err(|error| error.to_string())?;
            std::hint::black_box(map);
        }
        let elapsed = start.elapsed();
        let per_op = elapsed.as_secs_f64() / f64::from(iterations) * 1e6;
        println!(
            "load preset: {iterations} iterations in {:.1} ms ({per_op:.1} us/op, {:.0} ops/s)",
            elapsed.as_secs_f64() * 1e3,
            1e6 / per_op
        );
        return Ok(());
    }

    let mut keymap = Keymap::load_preset_file(&options.preset, options.target)
        .map_err(|error| format!("{}: {error}", options.preset.display()))?;

    let mut diagnostics = Vec::new();
    if let Some(path) = &options.user {
        diagnostics = keymap
            .apply_user_file(path, options.target)
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }

    if !options.quiet {
        print_stats(&keymap, &options, &diagnostics);
    }
    for diagnostic in &diagnostics {
        println!("{diagnostic}");
    }

    if options.actions {
        print_actions(&keymap);
    }
    if let Some((context, keys)) = &options.which {
        print_which(&keymap, *context, keys);
    }
    if let Some((context, keys)) = &options.resolve {
        print_resolve(&keymap, *context, keys);
    }

    Ok(())
}

fn parse_args() -> Result<Options, String> {
    let default_preset = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fixtures/yazi-keymap-26.9.1.toml"
    ));
    let mut options = Options {
        preset: default_preset,
        user: None,
        target: TargetOs::current(),
        which: None,
        resolve: None,
        actions: false,
        quiet: false,
        bench_load: None,
    };

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--preset" => options.preset = PathBuf::from(next_value(&mut args, "--preset")?),
            "--user" => {
                options.user = Some(PathBuf::from(next_value(&mut args, "--user")?));
            }
            "--target" => {
                let value = next_value(&mut args, "--target")?;
                options.target = TargetOs::parse(&value)
                    .ok_or_else(|| format!("unknown target OS '{value}'"))?;
            }
            "--which" => {
                let value = next_value(&mut args, "--which")?;
                options.which = Some(parse_selector(&value)?);
            }
            "--resolve" => {
                let value = next_value(&mut args, "--resolve")?;
                options.resolve = Some(parse_selector(&value)?);
            }
            "--actions" => options.actions = true,
            "--quiet" => options.quiet = true,
            "--bench-load" => {
                let value = next_value(&mut args, "--bench-load")?;
                options.bench_load = Some(
                    value
                        .parse()
                        .map_err(|_| format!("invalid iteration count '{value}'"))?,
                );
            }
            "--help" | "-h" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument '{other}' (try --help)")),
        }
    }

    Ok(options)
}

fn next_value(args: &mut impl Iterator<Item = String>, name: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{name} requires a value"))
}

fn parse_selector(input: &str) -> Result<(Context, Vec<KeyEvent>), String> {
    let (context, keys) = input
        .split_once(':')
        .ok_or("expected <context>:<keys>, e.g. mgr:g g")?;
    let context = Context::parse(context).ok_or_else(|| format!("unknown context '{context}'"))?;
    let keys = keys
        .split_whitespace()
        .map(parse_key)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok((context, keys))
}

fn print_stats(keymap: &Keymap, options: &Options, diagnostics: &[keymap_spike::Diagnostic]) {
    println!("preset: {}", options.preset.display());
    if let Some(user) = &options.user {
        println!("user:   {}", user.display());
    }
    println!("target: {}", options.target);
    println!("contexts: {}", keymap.bindings.len());
    println!("bindings: {}", keymap.total_bindings());
    println!("sequences: {}", keymap.total_sequences());
    println!("unique actions: {}", keymap.action_counts().len());
    println!("diagnostics: {}", diagnostics.len());
    println!();

    for context in Context::ALL {
        let bindings = keymap.context_bindings(context);
        let sequences = bindings
            .iter()
            .filter(|binding| binding.chord.len() > 1)
            .count();
        println!(
            "{:<8} {:>4} bindings, {:>3} sequences",
            context.as_str(),
            bindings.len(),
            sequences
        );
    }
}

fn print_actions(keymap: &Keymap) {
    println!();
    println!("actions:");
    let mut counts = keymap.action_counts().into_iter().collect::<Vec<_>>();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (name, count) in counts {
        println!("  {count:>4}  {name}");
    }
}

fn print_which(keymap: &Keymap, context: Context, prefix: &[KeyEvent]) {
    let label = if prefix.is_empty() {
        "<root>".to_string()
    } else {
        format_chord(prefix)
    };
    println!();
    println!("which-key [{context}] prefix \"{label}\":");

    let resolution = keymap.resolve(context, prefix);
    if resolution.is_empty() {
        println!("  (no bindings)");
        return;
    }

    if let Some(binding) = resolution.exact {
        println!(
            "  {:<8} {}  (desc: {}, source: {})",
            "<exact>",
            binding.action_string(),
            binding.desc.as_deref().unwrap_or("-"),
            binding.source
        );
    }
    for continuation in &resolution.continuations {
        println!(
            "  {:<8} {:<32} {} ({} key(s) left, source: {})",
            continuation.next.to_string(),
            continuation.binding.action_string(),
            continuation.binding.desc.as_deref().unwrap_or("-"),
            continuation.remaining,
            continuation.binding.source
        );
    }
}

fn print_resolve(keymap: &Keymap, context: Context, keys: &[KeyEvent]) {
    let sequence = format_chord(keys);
    let resolution = keymap.resolve(context, keys);
    println!();
    println!("resolve [{context}] \"{sequence}\":");
    match resolution.exact {
        Some(binding) => println!(
            "  exact -> {}  (desc: {}, source: {})",
            binding.action_string(),
            binding.desc.as_deref().unwrap_or("-"),
            binding.source
        ),
        None => println!("  exact -> unbound"),
    }
    if !resolution.continuations.is_empty() {
        println!(
            "  prefix of {} continuation(s):",
            resolution.continuations.len()
        );
        for continuation in &resolution.continuations {
            println!(
                "    {:<8} -> {}  ({} key(s) left, source: {})",
                continuation.next.to_string(),
                continuation.binding.action_string(),
                continuation.remaining,
                continuation.binding.source
            );
        }
    }
}

fn usage() -> &'static str {
    "keymap-spike [options]

  --preset PATH          Yazi preset keymap (default: fixtures/yazi-keymap-26.9.1.toml)
  --user PATH            user keymap.toml to merge
  --target OS            linux|macos|windows|unix (default: current)
  --which CTX:PREFIX     show which-key continuations, e.g. --which 'mgr:g'
  --resolve CTX:KEYS     resolve a sequence, e.g. --resolve 'mgr:g g'
  --actions              print action inventory with counts
  --bench-load N         parse the preset N times and print throughput
  --quiet                suppress statistics
  -h, --help             show this help"
}
