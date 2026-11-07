//! Einstiegspunkt: GTK-Anwendung, Konfiguration und Fensteraufbau.

use std::path::PathBuf;
use std::rc::Rc;

use gio;
use gtk4::prelude::*;
use libadwaita as adw;

use yzg_config::{ConfigPaths, KeyEvent, Keymap, KeymapConfig, TargetOs, parse_key};
use yzg_core::AppState;
use yzg_ui::UiOptions;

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
            eprintln!("yzg: {error}\n");
            usage(&argv[0]);
            return glib::ExitCode::FAILURE;
        }
    };

    let keymap = load_keymap();

    let app = adw::Application::builder()
        .application_id("io.github.yazi_gtk.Yzg")
        .flags(if options.smoke_ms.is_some() {
            // Smoke-Tests laufen im Xvfb und sollen sich nicht an eine evtl.
            // laufende Instanz des Users klammern (Single-Instance würde
            // sonst nur das Fenster dorthin routen und unser Run würde
            // sofort ohne Output beendet).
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
        // Absolute, symlinkfreie Pfade halten die History und die Elternspalte
        // konsistent (sonst hätte z. B. "." kein sinnvolles Elternverzeichnis).
        let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);

        let window = yzg_ui::build(
            app,
            UiOptions {
                state: AppState::new(cwd),
                keymap: (*keymap).clone(),
                home,
                smoke_keys: options.smoke_keys.clone(),
                smoke_ms: options.smoke_ms,
            },
        );
        window.present();
    });

    // GTK bekommt nur die Argumente, die es kennt (Programmname + GTK-Flags).
    app.run_with_args(&gtk_args(&argv))
}

fn load_keymap() -> KeymapConfig {
    let paths = ConfigPaths::discover();
    match KeymapConfig::load(&paths, TargetOs::current()) {
        Ok(config) => {
            for diagnostic in &config.diagnostics {
                eprintln!("yzg: {diagnostic}");
            }
            config
        }
        Err(error) => {
            eprintln!("yzg: cannot load keymap: {error}; using built-in default");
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
            // Startverzeichnis und andere Positional-Argumente gehören uns.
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
                    .ok_or_else(|| "--smoke-ms erwartet Millisekunden".to_string())?;
                options.smoke_ms = Some(
                    value
                        .parse()
                        .map_err(|_| format!("--smoke-ms: ungültige Zahl '{value}'"))?,
                );
            }
            "--path" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--path erwartet ein Verzeichnis".to_string())?;
                options.path = Some(PathBuf::from(value));
            }
            "--smoke-keys" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--smoke-keys erwartet Tasten".to_string())?;
                options.smoke_keys = parse_smoke_keys(value)?;
            }
            flag if flag.starts_with('-') => {
                // GTK-Flags (z. B. --display=…) werden durchgereicht.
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
            .map_err(|error| format!("--smoke-keys: ungültige Taste '{part}': {error}"))?;
        keys.push(key);
    }
    Ok(keys)
}

fn usage(program: &str) {
    println!(
        concat!(
            "{program} [OPTIONEN] [VERZEICHNIS]\n",
            "\n",
            "Yazi GTK – nativer Dateimanager\n",
            "\n",
            "Optionen:\n",
            "  --path DIR       Startverzeichnis\n",
            "  --smoke-ms N     Nach N Millisekunden beenden (UI-Smoke-Test)\n",
            "  --smoke-keys K   Kommagetrennte Tasten nach dem Laden senden\n",
            "  -h, --help       Diese Hilfe anzeigen"
        ),
        program = program
    );
}
