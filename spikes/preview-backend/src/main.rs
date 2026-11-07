//! Preview-Backend-Spike: Text, Bild, PDF, Archiv und Video in GTK4.
//!
//! Jeder Lauf lädt genau eine Vorschau, zeigt sie in einem Fenster und
//! protokolliert Ladezeit, First Tick und RSS. Der Prozess beendet sich nach
//! dem ersten Frame selbst, sofern nicht `--hold` gesetzt ist.

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gtk4 as gtk;
// Re-exportiert auch `gtk::prelude::*`; daher kein separater GTK-Import.
use sourceview5::prelude::*;
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Metrics = Vec<(&'static str, String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Empty,
    Text,
    Image,
    Pdf,
    Archive,
    Video,
}

impl Kind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "empty" => Some(Self::Empty),
            "text" => Some(Self::Text),
            "image" => Some(Self::Image),
            "pdf" => Some(Self::Pdf),
            "archive" => Some(Self::Archive),
            "video" => Some(Self::Video),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Text => "text",
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Archive => "archive",
            Self::Video => "video",
        }
    }
}

struct Options {
    kind: Kind,
    file: Option<PathBuf>,
    size_mb: f64,
    language: String,
    highlight: bool,
    page: usize,
    scale: f64,
    max_entries: usize,
    max_dim: Option<u32>,
    hold: bool,
}

fn main() -> glib::ExitCode {
    let options = match parse_args() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("error: {error}\n\n{}", usage());
            std::process::exit(2);
        }
    };

    let started = Instant::now();
    let app = gtk::Application::builder()
        .application_id("org.yazi.YaziGtk.PreviewSpike")
        .build();
    let options = Rc::new(options);
    app.connect_activate(move |app| activate(app, &options, started));
    // Die Spike-Optionen sind bereits geparst; GTK darf sie nicht sehen.
    app.run_with_args::<&str>(&[])
}

fn activate(app: &gtk::Application, options: &Options, started: Instant) {
    let title = format!("preview-spike: {}", options.kind.as_str());
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title(&title)
        .default_width(1200)
        .default_height(800)
        .build();

    let load_started = Instant::now();
    let built = match options.kind {
        Kind::Empty => build_empty(),
        Kind::Text => build_text(options),
        Kind::Image => build_image(options),
        Kind::Pdf => build_pdf(options),
        Kind::Archive => build_archive(options),
        Kind::Video => build_video(options),
    };
    let load_time = load_started.elapsed();

    let (child, mut metrics) = match built {
        Ok(built) => built,
        Err(error) => {
            eprintln!("error: {error}");
            app.quit();
            return;
        }
    };

    metrics.push(("load_ms", format_ms(load_time)));
    metrics.push((
        "gtk_version",
        format!(
            "{}.{}.{}",
            gtk::major_version(),
            gtk::minor_version(),
            gtk::micro_version()
        ),
    ));
    window.set_child(Some(&child));
    window.present();

    let quit_after_frame = !options.hold;
    let app = app.clone();
    let printed = Rc::new(Cell::new(false));
    let metrics = Rc::new(RefCell::new(metrics));
    window.add_tick_callback(move |_window, _clock| {
        if !printed.replace(true) {
            let mut metrics = metrics.borrow_mut();
            metrics.push(("first_tick_ms", format_ms(started.elapsed())));
            metrics.push(("rss_mib", format!("{:.1}", rss_mib())));
            for (key, value) in metrics.iter() {
                println!("{key}: {value}");
            }

            if quit_after_frame {
                let app = app.clone();
                glib::timeout_add_local_once(Duration::from_millis(100), move || app.quit());
            }
        }
        glib::ControlFlow::Continue
    });
}

// ---------------------------------------------------------------- Backends

fn build_empty() -> Result<(gtk::Widget, Metrics)> {
    let label = gtk::Label::new(Some("empty preview"));
    Ok((label.upcast(), vec![("kind", "empty".into())]))
}

fn build_text(options: &Options) -> Result<(gtk::Widget, Metrics)> {
    let target = (options.size_mb.max(0.0) * 1024.0 * 1024.0) as usize;
    let content = generate_text(target);

    let buffer = sourceview5::Buffer::new(None);
    buffer.set_highlight_syntax(options.highlight);
    buffer.set_max_undo_levels(0);
    if options.highlight {
        let manager = sourceview5::LanguageManager::default();
        if let Some(language) = manager.language(&options.language) {
            buffer.set_language(Some(&language));
        }
    }

    let set_text_started = Instant::now();
    buffer.set_text(&content);
    let set_text = set_text_started.elapsed();

    let view = sourceview5::View::with_buffer(&buffer);
    view.set_show_line_numbers(true);
    view.set_monospace(true);
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&view)
        .hexpand(true)
        .vexpand(true)
        .build();

    Ok((
        scrolled.upcast(),
        vec![
            ("kind", "text".into()),
            ("size_mib", format!("{:.1}", options.size_mb)),
            ("highlight", options.highlight.to_string()),
            ("language", options.language.clone()),
            ("set_text_ms", format_ms(set_text)),
            (
                "generated_mib",
                format!("{:.1}", content.len() as f64 / 1048576.0),
            ),
        ],
    ))
}

fn generate_text(target: usize) -> String {
    use std::fmt::Write;

    let mut out = String::with_capacity(target + 256);
    let mut index = 0usize;
    while out.len() < target {
        let _ = writeln!(
            out,
            "fn func_{index}(value: u32) -> u32 {{ value.wrapping_add({index}) }}"
        );
        index += 1;
    }
    out
}

fn build_image(options: &Options) -> Result<(gtk::Widget, Metrics)> {
    let path = options
        .file
        .as_deref()
        .ok_or("--file is required for image")?;

    let decode_started = Instant::now();
    let texture = match options.max_dim {
        Some(max) => {
            let pixbuf =
                gdk_pixbuf::Pixbuf::from_file_at_scale(path, max as i32, max as i32, true)?;
            gtk::gdk::Texture::for_pixbuf(&pixbuf)
        }
        None => gtk::gdk::Texture::from_filename(path)?,
    };
    let decode = decode_started.elapsed();

    let width = texture.width();
    let height = texture.height();
    let picture = gtk::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    Ok((
        picture.upcast(),
        vec![
            ("kind", "image".into()),
            ("file", path.display().to_string()),
            ("decode_ms", format_ms(decode)),
            (
                "downscale",
                options
                    .max_dim
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "none".into()),
            ),
            ("pixel_width", width.to_string()),
            ("pixel_height", height.to_string()),
            (
                "decoded_mib",
                format!(
                    "{:.1}",
                    f64::from(width) * f64::from(height) * 4.0 / 1048576.0
                ),
            ),
        ],
    ))
}

fn build_pdf(options: &Options) -> Result<(gtk::Widget, Metrics)> {
    let path = options
        .file
        .as_deref()
        .ok_or("--file is required for pdf")?;
    let uri = glib::filename_to_uri(path, None)?;

    let open_started = Instant::now();
    let document = poppler::Document::from_file(uri.as_str(), None)?;
    let opened = open_started.elapsed();
    let pages = document.n_pages();
    let page_index = options.page.saturating_sub(1) as i32;
    let page = document
        .page(page_index)
        .ok_or_else(|| format!("page {} out of range (1..={pages})", options.page))?;

    let (page_width, page_height) = page.size();
    let scale = options.scale.max(0.05);
    let pixel_width = ((page_width * scale).ceil() as i32).max(1);
    let pixel_height = ((page_height * scale).ceil() as i32).max(1);

    let render_started = Instant::now();
    let mut surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, pixel_width, pixel_height)?;
    {
        let context = cairo::Context::new(&surface)?;
        context.set_source_rgb(1.0, 1.0, 1.0);
        context.paint()?;
        context.scale(scale, scale);
        page.render(&context);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let bytes = {
        let data = surface.data()?;
        glib::Bytes::from(&data[..])
    };
    let texture = gtk::gdk::MemoryTexture::new(
        pixel_width,
        pixel_height,
        gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        stride,
    );
    let rendered = render_started.elapsed();

    let picture = gtk::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    Ok((
        picture.upcast(),
        vec![
            ("kind", "pdf".into()),
            ("file", path.display().to_string()),
            ("pages", pages.to_string()),
            ("page", options.page.to_string()),
            ("scale", format!("{scale:.2}")),
            ("open_ms", format_ms(opened)),
            ("render_ms", format_ms(rendered)),
            ("pixel_width", pixel_width.to_string()),
            ("pixel_height", pixel_height.to_string()),
            ("page_points", format!("{page_width:.0}x{page_height:.0}")),
        ],
    ))
}

fn build_archive(options: &Options) -> Result<(gtk::Widget, Metrics)> {
    let path = options
        .file
        .as_deref()
        .ok_or("--file is required for archive")?;

    let list_started = Instant::now();
    let mut archive = libarchive2::ReadArchive::open(path)?;
    let mut entries = Vec::new();
    let mut total_bytes = 0i64;
    let mut truncated = false;
    while let Some(entry) = archive.next_entry()? {
        if entries.len() >= options.max_entries {
            truncated = true;
            break;
        }
        if let Some(name) = entry.pathname() {
            entries.push(name);
        }
        total_bytes = total_bytes.saturating_add(entry.size());
    }
    let listed = list_started.elapsed();

    let refs = entries.iter().map(String::as_str).collect::<Vec<_>>();
    let model = gtk::StringList::new(&refs);
    let selection = gtk::SingleSelection::new(Some(model));
    let factory = gtk::SignalListItemFactory::new();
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
        let text = item
            .item()
            .and_downcast::<gtk::StringObject>()
            .expect("StringObject");
        item.child()
            .and_downcast::<gtk::Label>()
            .expect("Label")
            .set_label(&text.string());
    });
    let list = gtk::ListView::builder()
        .model(&selection)
        .factory(&factory)
        .build();
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&list)
        .hexpand(true)
        .vexpand(true)
        .build();

    Ok((
        scrolled.upcast(),
        vec![
            ("kind", "archive".into()),
            ("file", path.display().to_string()),
            ("entry_count", entries.len().to_string()),
            ("truncated", truncated.to_string()),
            ("listed_ms", format_ms(listed)),
            (
                "entry_bytes_mib",
                format!("{:.1}", total_bytes as f64 / 1048576.0),
            ),
        ],
    ))
}

fn build_video(options: &Options) -> Result<(gtk::Widget, Metrics)> {
    let path = options
        .file
        .as_deref()
        .ok_or("--file is required for video")?;
    gst::init()?;

    let playbin = gst::ElementFactory::make("playbin").build()?;
    let convert = gst::ElementFactory::make("videoconvert").build()?;
    let caps = gst::ElementFactory::make("capsfilter")
        .property(
            "caps",
            gst::Caps::builder("video/x-raw")
                .field("format", "RGBA")
                .build(),
        )
        .build()?;
    let sink = gst::ElementFactory::make("appsink")
        .property("max-buffers", 1u32)
        .property("drop", true)
        .property("sync", false)
        .build()?;
    let appsink = sink
        .clone()
        .downcast::<gst_app::AppSink>()
        .map_err(|_| "appsink downcast failed")?;
    let fakesink = gst::ElementFactory::make("fakesink").build()?;

    let video_bin = gst::Bin::new();
    video_bin.add(&convert)?;
    video_bin.add(&caps)?;
    video_bin.add(&sink)?;
    gst::Element::link_many([&convert, &caps, &sink])?;
    // playbin erwartet am video-sink einen Bin mit einem Sink-Pad.
    let target = convert
        .static_pad("sink")
        .ok_or("videoconvert has no sink pad")?;
    let ghost = gst::GhostPad::with_target(&target)?;
    video_bin.add_pad(&ghost)?;

    let uri = glib::filename_to_uri(path, None)?;
    playbin.set_property("uri", uri.as_str());
    playbin.set_property("video-sink", &video_bin);
    playbin.set_property("audio-sink", &fakesink);

    let decode_started = Instant::now();
    playbin
        .set_state(gst::State::Playing)
        .map_err(|error| format!("failed to start pipeline: {error:?}"))?;

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut sample = None;
    while sample.is_none() && Instant::now() < deadline {
        sample = appsink.try_pull_sample(gst::ClockTime::from_mseconds(100));
    }
    let decoded = decode_started.elapsed();
    let sample = sample.ok_or("timed out waiting for the first video frame")?;

    let caps = sample.caps().ok_or("video sample has no caps")?;
    let info = gst_video::VideoInfo::from_caps(caps)?;
    let buffer = sample.buffer().ok_or("video sample has no buffer")?;
    let frame = gst_video::VideoFrame::from_buffer_readable(buffer.to_owned(), &info)
        .map_err(|_| "failed to map video frame")?;

    let width = info.width() as usize;
    let height = info.height() as usize;
    let stride = info.stride()[0] as usize;
    let data = frame.plane_data(0)?;
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in data.chunks(stride).take(height) {
        rgba.extend_from_slice(&row[..width * 4]);
    }
    let bytes = glib::Bytes::from_owned(rgba);
    let texture = gtk::gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        width * 4,
    );
    playbin
        .set_state(gst::State::Null)
        .map_err(|error| format!("failed to stop pipeline: {error:?}"))?;

    let picture = gtk::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    Ok((
        picture.upcast(),
        vec![
            ("kind", "video".into()),
            ("file", path.display().to_string()),
            ("decode_ms", format_ms(decoded)),
            ("pixel_width", width.to_string()),
            ("pixel_height", height.to_string()),
            ("gst_version", gst::version_string().to_string()),
        ],
    ))
}

// ---------------------------------------------------------------- Helpers

fn format_ms(duration: Duration) -> String {
    format!("{:.1}", duration.as_secs_f64() * 1000.0)
}

fn rss_mib() -> f64 {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return 0.0;
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib = rest
                .split_whitespace()
                .next()
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.0);
            return kib / 1024.0;
        }
    }
    0.0
}

// ---------------------------------------------------------------- CLI

fn parse_args() -> std::result::Result<Options, String> {
    let mut options = Options {
        kind: Kind::Text,
        file: None,
        size_mb: 10.0,
        language: "rust".into(),
        highlight: true,
        page: 1,
        scale: 1.5,
        max_entries: 100_000,
        max_dim: None,
        hold: false,
    };

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--kind" => {
                let value = next_value(&mut args, "--kind")?;
                options.kind =
                    Kind::parse(&value).ok_or_else(|| format!("unknown kind '{value}'"))?;
            }
            "--file" => {
                let value = next_value(&mut args, "--file")?;
                // Poppler/GStreamer erwarten absolute Pfade bzw. URIs.
                let path = std::path::absolute(&value)
                    .map_err(|error| format!("invalid path '{value}': {error}"))?;
                options.file = Some(path);
            }
            "--size-mb" => {
                let value = next_value(&mut args, "--size-mb")?;
                options.size_mb = value
                    .parse()
                    .map_err(|_| format!("invalid size '{value}'"))?;
            }
            "--language" => options.language = next_value(&mut args, "--language")?,
            "--no-highlight" => options.highlight = false,
            "--page" => {
                let value = next_value(&mut args, "--page")?;
                options.page = value
                    .parse()
                    .map_err(|_| format!("invalid page '{value}'"))?;
            }
            "--scale" => {
                let value = next_value(&mut args, "--scale")?;
                options.scale = value
                    .parse()
                    .map_err(|_| format!("invalid scale '{value}'"))?;
            }
            "--max-dim" => {
                let value = next_value(&mut args, "--max-dim")?;
                options.max_dim = Some(
                    value
                        .parse()
                        .map_err(|_| format!("invalid max dimension '{value}'"))?,
                );
            }
            "--max-entries" => {
                let value = next_value(&mut args, "--max-entries")?;
                options.max_entries = value
                    .parse()
                    .map_err(|_| format!("invalid entry count '{value}'"))?;
            }
            "--hold" => options.hold = true,
            "--help" | "-h" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument '{other}' (try --help)")),
        }
    }

    Ok(options)
}

fn next_value(
    args: &mut impl Iterator<Item = String>,
    name: &str,
) -> std::result::Result<String, String> {
    args.next()
        .ok_or_else(|| format!("{name} requires a value"))
}

fn usage() -> &'static str {
    "preview-spike --kind <empty|text|image|pdf|archive|video> [options]

  --kind KIND        backend under test (default: text)
  --file PATH        input file (required for image/pdf/archive/video)
  --size-mb N        text only: generated size in MiB (default: 10)
  --language NAME    text only: GtkSourceView language (default: rust)
  --no-highlight     text only: disable syntax highlighting
  --page N           pdf only: 1-based page number (default: 1)
  --scale N          pdf only: render scale, 1.0 = 72 dpi (default: 1.5)
  --max-dim N        image only: downscale so width/height <= N
  --max-entries N    archive only: listing cap (default: 100000)
  --hold             keep the window open after the first frame
  -h, --help         show this help"
}
