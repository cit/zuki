//! Entry point: GTK application, configuration and window construction.

use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use libadwaita as adw;

use zuki_config::{AppConfig, ConfigPaths, KeyEvent, Keymap, KeymapConfig, TargetOs, parse_key};
use zuki_core::AppState;
use zuki_ui::UiOptions;

#[derive(Clone, Debug, Default)]
struct Options {
    path: Option<PathBuf>,
    smoke_ms: Option<u64>,
    smoke_keys: Vec<KeyEvent>,
}

fn main() -> glib::ExitCode {
    let argv = std::env::args().collect::<Vec<_>>();
    let options = match parse_args(&argv[1..]) {
        Ok(Some(options)) => options,
        Ok(None) => {
            usage(&argv[0]);
            return glib::ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("zuki: {error}\n");
            usage(&argv[0]);
            return glib::ExitCode::FAILURE;
        }
    };

    let keymap = load_keymap();
    let config = load_config();
    init_locale(&config);
    let office_preview = config.preview.office;

    let app = adw::Application::builder()
        .application_id("io.github.yazi_gtk.Yzg")
        .flags(if options.smoke_ms.is_some() {
            // Smoke tests run in Xvfb and should not cling to a possibly
            // running user instance (single instance would
            // otherwise only route the window there and our run would
            // end immediately without output).
            gio::ApplicationFlags::NON_UNIQUE
        } else {
            gio::ApplicationFlags::empty()
        })
        .build();

    let keymap = Rc::new(keymap);
    let options = Rc::new(options);
    app.connect_activate(move |app| {
        let options = options.clone();
        let keymap = keymap.clone();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let cwd = options
            .path
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("/"));
        // Absolute, symlink-free paths keep the history and the parent column
        // consistent (otherwise, e.g., "." would have no meaningful parent directory).
        let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);

        let window = zuki_ui::build(
            app,
            UiOptions {
                state: AppState::new(cwd),
                keymap: (*keymap).clone(),
                home,
                smoke_keys: options.smoke_keys.clone(),
                smoke_ms: options.smoke_ms,
                office_preview,
            },
        );
        window.present();
    });

    // GTK only gets the arguments it knows (program name + GTK flags).
    app.run_with_args(&gtk_args(&argv))
}

fn load_keymap() -> KeymapConfig {
    let paths = ConfigPaths::discover();
    match KeymapConfig::load(&paths, TargetOs::current()) {
        Ok(config) => {
            for diagnostic in &config.diagnostics {
                eprintln!("zuki: {diagnostic}");
            }
            config
        }
        Err(error) => {
            eprintln!("zuki: cannot load keymap: {error}; using built-in default");
            let keymap =
                Keymap::load_default(TargetOs::current()).expect("built-in keymap must parse");
            KeymapConfig {
                keymap,
                diagnostics: Vec::new(),
                imported_from: None,
            }
        }
    }
}

/// Loads `config.toml` once; a broken file falls back to the defaults.
fn load_config() -> AppConfig {
    AppConfig::load(&ConfigPaths::discover()).unwrap_or_else(|error| {
        eprintln!("zuki: cannot load config.toml: {error}; using defaults");
        AppConfig::default()
    })
}

/// Selects the UI language before any translated string is produced
/// (the initial state already carries a status text): the `language`
/// setting from `config.toml` wins over the locale environment.
fn init_locale(config: &AppConfig) {
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let locale = zuki_core::i18n::resolve_locale(
        config.language.as_deref(),
        env("LC_ALL").as_deref(),
        env("LC_MESSAGES").as_deref(),
        env("LANG").as_deref(),
    );
    zuki_core::i18n::init(locale);
}

fn gtk_args(argv: &[String]) -> Vec<String> {
    let mut args = vec![argv[0].clone()];
    let mut index = 1;
    while index < argv.len() {
        match argv[index].as_str() {
            "--smoke-ms" | "--smoke-keys" | "--path" => index += 2,
            flag if flag.starts_with('-') => {
                args.push(flag.to_string());
                index += 1;
            }
            // The start directory and other positional arguments belong to us.
            _ => index += 1,
        }
    }
    args
}

fn parse_args(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-h" | "--help" => return Ok(None),
            "--smoke-ms" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--smoke-ms expects milliseconds".to_string())?;
                options.smoke_ms = Some(
                    value
                        .parse()
                        .map_err(|_| format!("--smoke-ms: invalid number '{value}'"))?,
                );
            }
            "--path" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--path expects a directory".to_string())?;
                options.path = Some(PathBuf::from(value));
            }
            "--smoke-keys" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--smoke-keys expects keys".to_string())?;
                options.smoke_keys = parse_smoke_keys(value)?;
            }
            flag if flag.starts_with('-') => {
                // GTK flags (e.g. --display=…) are passed through.
            }
            value => options.path = Some(PathBuf::from(value)),
        }
        index += 1;
    }
    Ok(Some(options))
}

fn parse_smoke_keys(value: &str) -> Result<Vec<KeyEvent>, String> {
    let mut keys = Vec::new();
    for part in value.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let key = parse_key(part)
            .map_err(|error| format!("--smoke-keys: invalid key '{part}': {error}"))?;
        keys.push(key);
    }
    Ok(keys)
}

fn usage(program: &str) {
    println!(
        concat!(
            "{program} [OPTIONS] [DIRECTORY]\n",
            "\n",
            "Zuki – native GTK file manager (yazi workflow)\n",
            "\n",
            "Options:\n",
            "  --path DIR       start directory\n",
            "  --smoke-ms N     exit after N milliseconds (UI smoke test)\n",
            "  --smoke-keys K   send comma-separated keys after loading\n",
            "  -h, --help       show this help"
        ),
        program = program
    );
}
