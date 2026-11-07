//! M0-Spike: Skalierung von `GtkListView` mit sehr großen Modellen.
//!
//! Misst:
//! - Zeit bis zum ersten Frame (ab Prozessstart),
//! - Aufbauzeit des Modells,
//! - RSS nach First Paint und am Ende,
//! - FPS und maximale Frame-Lücke beim programmatischen Scrollen.
//!
//! Das ist Wegwerf-Code, kein Produktcode.

use gtk::prelude::*;
use gtk::{
    Application, ApplicationWindow, ListView, ScrolledWindow, SignalListItemFactory,
    SingleSelection, StringList, StringObject, glib,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct Config {
    items: usize,
    scroll: bool,
    settle: Duration,
    duration: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            items: 10_000,
            scroll: true,
            settle: Duration::from_millis(500),
            duration: Duration::from_millis(3_000),
        }
    }
}

fn parse_args() -> Config {
    let mut cfg = Config::default();
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--items" => {
                if let Some(v) = args.next() {
                    cfg.items = v.parse().expect("--items braucht eine Zahl");
                }
            }
            "--no-scroll" => cfg.scroll = false,
            "--settle-ms" => {
                if let Some(v) = args.next() {
                    let ms: u64 = v.parse().expect("--settle-ms braucht eine Zahl");
                    cfg.settle = Duration::from_millis(ms);
                }
            }
            "--duration-ms" => {
                if let Some(v) = args.next() {
                    let ms: u64 = v.parse().expect("--duration-ms braucht eine Zahl");
                    cfg.duration = Duration::from_millis(ms);
                }
            }
            "--help" | "-h" => {
                println!(
                    "spike-listview-perf [--items N] [--no-scroll] \
                     [--settle-ms N] [--duration-ms N]"
                );
                std::process::exit(0);
            }
            other => eprintln!("Unbekanntes Argument: {other}"),
        }
    }

    cfg
}

fn rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn hwm_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

#[derive(Default)]
struct Metrics {
    first_tick: Cell<Option<Instant>>,
    first_paint_ms: Cell<Option<f64>>,
    scrolling: Cell<bool>,
    scroll_start: Cell<Option<Instant>>,
    scroll_end: Cell<Option<Instant>>,
    last_tick: Cell<Option<Instant>>,
    frames: Cell<u64>,
    max_gap_ms: Cell<f64>,
    gaps_ms: RefCell<Vec<f64>>,
}

fn report(metrics: &Metrics, build_ms: f64, first_paint_ms: Option<f64>, items: usize) {
    let rss = rss_kib().map(|v| format!("{:.1} MiB", v as f64 / 1024.0));
    let hwm = hwm_kib().map(|v| format!("{:.1} MiB", v as f64 / 1024.0));

    let frames = metrics.frames.get();
    let scroll_secs = match (metrics.scroll_start.get(), metrics.scroll_end.get()) {
        (Some(start), Some(end)) => end.duration_since(start).as_secs_f64().max(0.001),
        _ => 0.0,
    };
    let fps = if scroll_secs > 0.0 {
        frames as f64 / scroll_secs
    } else {
        0.0
    };

    println!("RESULT");
    println!("items={items}");
    println!("model_build_ms={build_ms:.2}");
    println!(
        "first_paint_ms={}",
        first_paint_ms
            .map(|v| format!("{v:.2}"))
            .unwrap_or_default()
    );
    println!("rss={}", rss.unwrap_or_else(|| "?".into()));
    println!("rss_hwm={}", hwm.unwrap_or_else(|| "?".into()));
    println!("scroll_frames={frames}");
    println!("scroll_secs={scroll_secs:.3}");
    println!("fps={fps:.2}");
    println!("max_frame_gap_ms={:.2}", metrics.max_gap_ms.get());

    let mut gaps = metrics.gaps_ms.borrow().clone();
    gaps.sort_by(|a, b| a.total_cmp(b));
    let percentile = |p: f64| -> f64 {
        if gaps.is_empty() {
            return 0.0;
        }
        let idx = ((gaps.len() - 1) as f64 * p).round() as usize;
        gaps[idx]
    };
    println!("frame_gap_p95_ms={:.2}", percentile(0.95));
    println!("frame_gap_p99_ms={:.2}", percentile(0.99));
    println!(
        "frame_gaps_over_16_7ms={}",
        gaps.iter().filter(|g| **g > 16.7).count()
    );
    println!(
        "frame_gaps_over_33_3ms={}",
        gaps.iter().filter(|g| **g > 33.3).count()
    );
    println!(
        "gtk={}.{}.{}",
        gtk::major_version(),
        gtk::minor_version(),
        gtk::micro_version()
    );
}

fn main() -> glib::ExitCode {
    let cfg = parse_args();
    let items = cfg.items;
    let process_start = Instant::now();

    println!(
        "spike-listview-perf: items={items}, scroll={}, gtk={}.{}.{}",
        cfg.scroll,
        gtk::major_version(),
        gtk::minor_version(),
        gtk::micro_version()
    );
    println!(
        "DISPLAY={:?} WAYLAND_DISPLAY={:?}",
        std::env::var("DISPLAY").ok(),
        std::env::var("WAYLAND_DISPLAY").ok()
    );
    if let Some(rss) = rss_kib() {
        println!("rss_before={:.1} MiB", rss as f64 / 1024.0);
    }

    let app = Application::builder()
        .application_id("dev.yazigtk.SpikeListview")
        .build();

    app.connect_activate(move |app| {
        let model_start = Instant::now();
        let strings: Vec<String> = (0..items).map(|i| format!("file-{i:07}.dat")).collect();
        let refs: Vec<&str> = strings.iter().map(String::as_str).collect();
        let model = StringList::new(&refs);
        let build_ms = model_start.elapsed().as_secs_f64() * 1000.0;
        drop(refs);
        drop(strings);

        let selection = SingleSelection::new(Some(model.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);

        let factory = SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            item.downcast_ref::<gtk::ListItem>()
                .expect("ListItem")
                .set_child(Some(&label));
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("ListItem");
            let obj = item
                .item()
                .and_downcast::<StringObject>()
                .expect("StringObject");
            let label = item.child().and_downcast::<gtk::Label>().expect("Label");
            label.set_label(obj.string().as_str());
        });

        let list_view = ListView::new(Some(selection.clone()), Some(factory.clone()));
        list_view.set_show_separators(false);
        list_view.set_single_click_activate(false);

        let scrolled = ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&list_view)
            .build();

        let window = ApplicationWindow::builder()
            .application(app)
            .title(format!("GtkListView spike – {items} Einträge"))
            .default_width(1000)
            .default_height(700)
            .child(&scrolled)
            .build();

        let metrics = Rc::new(Metrics::default());

        // First-Paint messen. Der Tick-Callback wird danach entfernt (Break),
        // damit die App im Leerlauf nicht dauerhaft Frames anfordert.
        let first_metrics = metrics.clone();
        let first_cfg = cfg.clone();
        let first_app = app.clone();
        let first_window = window.clone();
        window.add_tick_callback(move |_window, _clock| {
            first_metrics.first_tick.set(Some(Instant::now()));
            let first_ms = process_start.elapsed().as_secs_f64() * 1000.0;
            first_metrics.first_paint_ms.set(Some(first_ms));
            println!("first_tick_ms={first_ms:.2}");
            if let Some(rss) = rss_kib() {
                println!("rss_after_first_paint={:.1} MiB", rss as f64 / 1024.0);
            }

            let settle_metrics = first_metrics.clone();
            let settle_cfg = first_cfg.clone();
            let settle_app = first_app.clone();
            let settle_window = first_window.clone();

            glib::timeout_add_local_once(settle_cfg.settle, move || {
                if !settle_cfg.scroll {
                    report(&settle_metrics, build_ms, Some(first_ms), items);
                    settle_app.quit();
                    return;
                }

                let start = Instant::now();
                settle_metrics.scroll_start.set(Some(start));
                settle_metrics
                    .scroll_end
                    .set(Some(start + settle_cfg.duration));
                settle_metrics.last_tick.set(None);
                settle_metrics.scrolling.set(true);

                let scroll_metrics = settle_metrics.clone();
                let adjustment = settle_window
                    .child()
                    .and_downcast::<ScrolledWindow>()
                    .map(|sw| sw.vadjustment());

                glib::timeout_add_local(Duration::from_millis(16), move || {
                    if !scroll_metrics.scrolling.get() {
                        return glib::ControlFlow::Break;
                    }
                    let Some(adj) = adjustment.as_ref() else {
                        return glib::ControlFlow::Break;
                    };
                    let next = adj.value() + 24.0;
                    if next >= adj.upper() - adj.page_size() {
                        adj.set_value(adj.lower());
                    } else {
                        adj.set_value(next);
                    }
                    glib::ControlFlow::Continue
                });

                let tick_metrics = settle_metrics.clone();
                let tick_app = settle_app.clone();
                settle_window.add_tick_callback(move |_window, _clock| {
                    let now = Instant::now();
                    if let Some(last) = tick_metrics.last_tick.get() {
                        let gap = now.duration_since(last).as_secs_f64() * 1000.0;
                        if gap > tick_metrics.max_gap_ms.get() {
                            tick_metrics.max_gap_ms.set(gap);
                        }
                        tick_metrics.gaps_ms.borrow_mut().push(gap);
                    }
                    tick_metrics.last_tick.set(Some(now));
                    tick_metrics.frames.set(tick_metrics.frames.get() + 1);

                    if tick_metrics.scroll_end.get().is_some_and(|end| now >= end) {
                        tick_metrics.scrolling.set(false);
                        report(
                            &tick_metrics,
                            build_ms,
                            tick_metrics.first_paint_ms.get(),
                            items,
                        );
                        tick_app.quit();
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            });

            glib::ControlFlow::Break
        });

        window.present();
    });

    app.run_with_args(&["spike-listview-perf"])
}
