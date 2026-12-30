//! Video preview (ADR-0002 §6, FR-PRV-007): frame + duration.
//!
//! A `playbin` decodes the file, and an `appsink` grabs a
//! *visible* frame (forced to RGB so the pixels can go straight into a
//! texture). The probe seeks to the **middle** of the video (50 % of
//! the duration, `preview_seek_time`): a middle frame is (nearly)
//! always real content, so leading black frames — fade-ins from black,
//! camera warmup, long opening sequences — simply do not matter. After
//! the seek the probe still waits for a non-black frame for up to 3 s
//! of stream time (decoder warmup) and keeps the latest frame as a
//! fallback when the stream ends or the deadline fires. The probe runs
//! on a dedicated worker thread with its own `glib::MainContext`,
//! because GStreamer's asynchronous state changes need a running main
//! loop. A deadline source (5 s) guarantees the loop always
//! terminates, and the caller applies an external timeout on top. Any
//! failure — missing GStreamer, missing decoder, corrupt file,
//! timeout — returns `None` and the binary preview takes over, so a
//! misnamed file never shows an empty preview.

use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gdk_pixbuf::prelude::*;
use gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gstreamer::prelude::*;
use gstreamer::{
    Caps, ClockTime, ElementFactory, FlowSuccess, Format, GenericFormattedValue, MessageType,
    SeekFlags, State,
};
use gstreamer_app::{AppSink, AppSinkCallbacks};
use zuki_core::i18n::{Value, t};
use zuki_fs::format_size;

use crate::{Preview, PreviewImage, PreviewLimits, PreviewMode, target_dimensions};

/// Internal deadline of the GStreamer probe: the main loop is quit
/// unconditionally after this.
const PROBE_BUDGET: Duration = Duration::from_secs(5);
/// External budget of [`video_preview`]: the worker terminates by itself
/// well before this (0.5 s state wait + 5 s budget + 0.5 s teardown),
/// the timeout only guards against pathological hangs.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// How long, in stream time past the seek target, we keep waiting for a
/// visible (non-black) frame before accepting the latest frame as-is
/// (decoder warmup frames right after a seek can still be black).
const VISIBLE_WAIT_MS: u64 = 3000;

struct VideoFrame {
    width: u32,
    height: u32,
    stride: u32,
    /// Row-major RGB8 pixels, tightly packed to `width * 3` per row.
    pixels: Vec<u8>,
}

#[derive(Default)]
struct ProbeResult {
    frame: Option<VideoFrame>,
    duration: Option<ClockTime>,
}

/// Detects video containers by extension. `.ts` is deliberately
/// excluded (it would collide with TypeScript), and audio-only
/// extensions are out of scope (no frame to show).
pub fn has_video_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp4"
                    | "m4v"
                    | "mkv"
                    | "webm"
                    | "avi"
                    | "mov"
                    | "ogv"
                    | "ogm"
                    | "m2ts"
                    | "mpg"
                    | "mpeg"
                    | "mpe"
                    | "vob"
                    | "wmv"
                    | "asf"
                    | "flv"
                    | "3gp"
                    | "3g2"
                    | "f4v"
            )
        })
}

/// Formats seconds as `M:SS` or `H:MM:SS` — locale-neutral, used in the
/// preview subtitle.
pub fn format_duration(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            (seconds % 3600) / 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// Builds a `file://` URI with percent-encoding for non-ASCII and
/// special characters. `pub(crate)` — the audio probe shares it.
pub(crate) fn file_uri(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    let mut uri = String::with_capacity(path.len() + 8);
    uri.push_str("file://");
    for c in path.chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '.' | '_' | '~' | '/' => uri.push(c),
            _ => {
                for byte in c.encode_utf8(&mut [0u8; 4]).bytes() {
                    uri.push_str(&format!("%{byte:02X}"));
                }
            }
        }
    }
    Some(uri)
}

/// The stream position to seek to before grabbing the frame: the
/// middle of the video. A middle frame is (nearly) always visible
/// content — leading black intros, fade-ins and camera warmup simply
/// do not matter — and the position scales with the video's length.
/// Streams of unknown length start from the beginning (no seek).
fn preview_seek_time(duration: Option<ClockTime>) -> Option<ClockTime> {
    duration.map(|duration| ClockTime::from_mseconds(duration.mseconds() / 2))
}

/// Video preview: first frame as image + duration in the subtitle.
/// Returns `None` (→ binary fallback) on any probe failure.
pub(crate) fn video_preview(
    path: &Path,
    title: &str,
    metadata: &std::fs::Metadata,
    limits: &PreviewLimits,
) -> Option<Preview> {
    if !has_video_extension(path) {
        return None;
    }
    if metadata.len() > limits.max_video_bytes {
        return None;
    }

    let result = probe_first_frame(path)?;
    let frame = result.frame?;
    let source_width = frame.width as i32;
    let source_height = frame.height as i32;

    let pixbuf = Pixbuf::from_mut_slice(
        frame.pixels,
        Colorspace::Rgb,
        false,
        8,
        source_width,
        source_height,
        frame.stride as i32,
    );
    let (target_width, target_height) = target_dimensions(
        source_width,
        source_height,
        limits.max_image_dimension,
        limits.max_image_pixels,
    );
    let pixbuf = if (target_width, target_height) != (source_width, source_height) {
        pixbuf.scale_simple(target_width, target_height, InterpType::Bilinear)?
    } else {
        pixbuf
    };

    let format = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_uppercase())
        .unwrap_or_else(|| "video".into());
    let size = format_size(metadata.len()).to_string();
    let subtitle = match result.duration {
        Some(duration) => t(
            "y-preview-video",
            &[
                ("format", Value::str(format)),
                ("duration", Value::str(format_duration(duration.seconds()))),
                ("width", Value::num(frame.width as i64)),
                ("height", Value::num(frame.height as i64)),
                ("size", Value::str(size)),
            ],
        ),
        None => t(
            "y-preview-video-noduration",
            &[
                ("format", Value::str(format)),
                ("width", Value::num(frame.width as i64)),
                ("height", Value::num(frame.height as i64)),
                ("size", Value::str(size)),
            ],
        ),
    };

    Some(Preview {
        mode: PreviewMode::Video,
        title: title.to_string(),
        subtitle,
        body: String::new(),
        image: Some(PreviewImage {
            width: pixbuf.width(),
            height: pixbuf.height(),
            rowstride: pixbuf.rowstride() as usize,
            has_alpha: pixbuf.has_alpha(),
            pixels: pixbuf.read_pixel_bytes().as_ref().to_vec(),
        }),
        truncated: false,
        language: None,
        pdf: None,
    })
}

/// Runs the GStreamer probe on a worker thread and waits up to
/// [`PROBE_TIMEOUT`] for the result.
fn probe_first_frame(path: &Path) -> Option<ProbeResult> {
    let uri = file_uri(path)?;
    // Initializes the GStreamer registry once per process (idempotent,
    // thread-safe). Without plugins the elements below simply fail.
    if gstreamer::init().is_err() {
        return None;
    }

    let (tx, rx) = mpsc::channel::<ProbeResult>();
    let Ok(handle) = std::thread::Builder::new()
        .name("zuki-video-probe".into())
        .spawn(move || {
            // catch_unwind: a panic in the probe plumbing (caps math,
            // mutex lock) must not abort the process. Note: panics
            // INSIDE GStreamer-called-back Rust callbacks cannot be
            // caught (the unwind would cross C frames), so the callback
            // body stays panic-free by construction.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_probe(&uri)))
                .unwrap_or_default();
            let _ = tx.send(result);
        })
    else {
        return None;
    };
    let result = rx.recv_timeout(PROBE_TIMEOUT).ok();
    // Join only when the worker answered: then it is done (or about to
    // return) and the join reaps it and its GStreamer resources. If it
    // did NOT answer within PROBE_TIMEOUT it is stuck (e.g. a plugin
    // deadlock in a state change) — joining would block the preview
    // lane forever, so it is detached instead.
    if result.is_some() {
        let _ = handle.join();
    }
    result
}

/// The probe itself. Runs on the worker thread, which owns `ctx`.
fn run_probe(uri: &str) -> ProbeResult {
    let ctx = glib::MainContext::new();
    // GStreamer schedules asynchronous element work (state changes, pad
    // negotiation) on the thread-default main context, so the context
    // must be pushed for the whole probe — RAII via `with_thread_default`.
    ctx.with_thread_default(|| run_probe_inner(&ctx, uri))
        .unwrap_or_default()
}

fn run_probe_inner(ctx: &glib::MainContext, uri: &str) -> ProbeResult {
    let loop_ = glib::MainLoop::new(Some(ctx), true);

    // Deadline: quits the loop even when no frame, no EOS and no error
    // ever arrives (e.g. a stream without a video track).
    let deadline_loop = loop_.clone();
    let _deadline = glib::timeout_source_new(
        PROBE_BUDGET,
        Some("zuki-video-probe-deadline"),
        glib::Priority::default(),
        move || {
            deadline_loop.quit();
            glib::ControlFlow::Break
        },
    )
    .attach(Some(ctx));

    let (frame_tx, frame_rx) = mpsc::channel::<VideoFrame>();
    // Seek target (stream ms), shared with the appsink callback (step 2).
    // Written once the duration is known (step 4); defaults to 0 — then
    // the visibility wait is measured from the start of the stream.
    let seek_ms = Arc::new(AtomicU64::new(0));

    // 1) Elements. playbin covers every container/codec combination the
    //    system plugins provide; its internal converter negotiates the
    //    sink caps below. Audio goes to fakesink — we only need the frame.
    let Ok(playbin) = ElementFactory::make("playbin").build() else {
        return ProbeResult::default();
    };
    let Ok(fakesink) = ElementFactory::make("fakesink").build() else {
        return ProbeResult::default();
    };
    // Force RGB so the frame maps 1:1 onto the texture, and cap the
    // resolution for memory.
    let Ok(caps) =
        Caps::from_str("video/x-raw,format=RGB,width=(int)[1,2560],height=(int)[1,2560]")
    else {
        return ProbeResult::default();
    };

    // 2) AppSink: grab frames and wait for a visible one. The frames
    //    right after the seek are often (nearly) all black — decoder
    //    warmup frames, fades — so each black frame is kept as a
    //    fallback and the probe keeps waiting until a visible frame
    //    arrives or VISIBLE_WAIT_MS (stream time, relative to the seek
    //    target) is passed. The seek target is written in step 4,
    //    after the duration is known; the first frame cannot arrive
    //    before that, because the seek happens after the write.
    let frame_tx_cb = frame_tx.clone();
    let sink_loop = loop_.clone();
    let latest_frame = Arc::new(Mutex::new(None::<VideoFrame>));
    let latest_cb = latest_frame.clone();
    let seek_cb = seek_ms.clone();
    let callbacks = AppSinkCallbacks::builder()
        .new_sample(move |sink| {
            let Ok(sample) = sink.pull_sample() else {
                sink_loop.quit();
                return Ok(FlowSuccess::Ok);
            };
            let Some(frame) = frame_from_sample(&sample) else {
                // Not decodable into a frame; keep going, the deadline
                // and EOS bound the probe.
                return Ok(FlowSuccess::Ok);
            };
            let visible = !is_mostly_black(&frame);
            // Streams without a running time (no pts) get their first
            // frame after the seek.
            let wait_until =
                ClockTime::from_mseconds(seek_cb.load(Ordering::Relaxed) + VISIBLE_WAIT_MS);
            let past_wait = sample
                .buffer()
                .and_then(|buffer| buffer.pts())
                .map(|pts| pts >= wait_until)
                .unwrap_or(true);
            if visible || past_wait {
                let _ = frame_tx_cb.send(frame);
                sink_loop.quit();
            } else {
                // Panic-free by construction (this closure runs called
                // back from GStreamer's C stack — a panic here could not
                // be caught and would abort the process).
                if let Ok(mut latest) = latest_cb.lock() {
                    *latest = Some(frame);
                }
            }
            Ok(FlowSuccess::Ok)
        })
        .build();

    let app_sink = AppSink::builder()
        .caps(&caps)
        .max_buffers(1)
        .drop(true)
        .sync(false)
        .callbacks(callbacks)
        .build();

    playbin.set_property("audio-sink", glib::Value::from(&fakesink));
    playbin.set_property("video-sink", glib::Value::from(&app_sink));

    // 3) Bus: error (undecodable file, missing plugin) and EOS quit the
    //    loop as soon as they arrive.
    //    A bus WATCH on the thread-default context (this worker's
    //    `ctx`): `connect_message` alone never fired — it needs
    //    `add_signal_watch()`, which was missing, so every corrupt or
    //    undecodable file waited out the whole probe budget (5 s).
    //    The guard removes the watch when the probe returns.
    let bus_loop = loop_.clone();
    let _bus_watch = playbin.bus().and_then(|bus| {
        bus.add_watch_local(move |_, message| {
            if matches!(message.type_(), MessageType::Error | MessageType::Eos) {
                bus_loop.quit();
            }
            glib::ControlFlow::Continue
        })
        .ok()
    });

    // 4) Start, then read the duration — it feeds the subtitle and the
    //    seek target (step 2).
    // The `uri` property (string) instead of `URIHandler::set_uri`: in the
    // full app process the GType interface check
    // (`g_type_is_a(GstPlayBin, GstURIHandler)`) can report false even
    // though both types are registered under the correct names, which
    // would make every dynamic interface cast fail. The plain string
    // property sidesteps the interface check entirely.
    playbin.set_property("uri", uri);
    let _ = playbin.set_state(State::Playing);
    // Wait for the (asynchronous) transition: only once the pipeline is
    // actually playing is the source open and the duration query
    // reliable. The wait runs before `loop_.run()`, so it is outside
    // the probe budget — PROBE_TIMEOUT covers it.
    let _ = playbin.state(ClockTime::from_mseconds(500));
    let duration = playbin
        .query_duration_generic(Format::Time)
        .and_then(|value| match value {
            GenericFormattedValue::Time(Some(time)) => Some(time),
            _ => None,
        });

    // 4b) Seek to the middle of the video: a middle frame is (nearly)
    //     always visible content, so leading black intros do not
    //     matter. Streams of unknown length simply start from the
    //     beginning.
    let seek_time = preview_seek_time(duration);
    seek_ms.store(
        seek_time.map(|seek| seek.mseconds()).unwrap_or(0),
        Ordering::Relaxed,
    );
    if let Some(seek_time) = seek_time {
        let _ = playbin.seek_simple(SeekFlags::FLUSH, seek_time);
    }
    loop_.run();

    // 5) Collect the frame (sent before the quit) — or the latest one
    //    the callback kept, when the loop ended on EOS or the deadline
    //    instead of on a visible frame.
    let frame = frame_rx
        .try_recv()
        .ok()
        .or_else(|| latest_frame.lock().unwrap().take());

    // 6) Teardown: back to NULL, wait briefly for the transition.
    let _ = playbin.set_state(State::Null);
    let _ = playbin.state(ClockTime::from_mseconds(500));

    ProbeResult { frame, duration }
}

/// Reads a caps field as a non-negative integer. Video caps carry
/// width/height/stride as `int` (i32), so the plain u32 read fails and
/// the i32 fallback covers the real case.
fn caps_dimension(structure: &gstreamer::StructureRef, name: &str) -> Option<u32> {
    structure
        .get::<u32>(name)
        .ok()
        .or_else(|| structure.get::<i32>(name).ok().map(|value| value as u32))
}

/// Row stride of a packed-RGB frame whose caps carry no `stride`
/// (raw video caps never do). GStreamer's default layout pads every
/// RGB row to a multiple of 4 bytes, so `width * 3` is only right when
/// it is already a multiple of 4 — for e.g. 854 px it would be 2562
/// instead of 2564 and every row would shift (a sheared picture). The
/// buffer size decides between padded and tight rows.
fn rgb_row_stride(width: u32, height: u32, buffer_len: usize) -> u32 {
    let tight = width * 3;
    let padded = tight.div_ceil(4) * 4;
    let rows = height as usize;
    if buffer_len >= padded as usize * rows || buffer_len != tight as usize * rows {
        padded
    } else {
        tight
    }
}

/// Extracts one RGB frame from an appsink sample.
fn frame_from_sample(sample: &gstreamer::Sample) -> Option<VideoFrame> {
    let structure = sample.caps()?.structure(0)?;
    let width = caps_dimension(structure, "width")?;
    let height = caps_dimension(structure, "height")?;
    let buffer = sample.buffer()?;
    let mapped = buffer.map_readable().ok()?;
    let bytes = mapped.as_slice();
    let stride = caps_dimension(structure, "stride")
        .unwrap_or_else(|| rgb_row_stride(width, height, bytes.len()));

    // The buffer must hold the whole frame.
    let frame_size =
        ((stride as u64) * ((height.saturating_sub(1)) as u64) + (width as u64) * 3) as usize;
    if frame_size > bytes.len() {
        return None;
    }

    if stride == width * 3 {
        Some(VideoFrame {
            width,
            height,
            stride,
            pixels: bytes.to_vec(),
        })
    } else {
        // Pack the rows tightly for the pixbuf.
        let row_bytes = (width * 3) as usize;
        let mut pixels = Vec::with_capacity((width as u64 * 3 * height as u64) as usize);
        for y in 0..height {
            let start = (y as u64 * stride as u64) as usize;
            pixels.extend_from_slice(&bytes[start..start + row_bytes]);
        }
        Some(VideoFrame {
            width,
            height,
            stride: width * 3,
            pixels,
        })
    }
}

/// Mean RGB value (0–255) of a sparsely sampled frame — a cheap
/// brightness check used to detect leading black frames.
fn mean_luminance(pixels: &[u8], width: u32, height: u32, stride: u32) -> u32 {
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in 0..height {
        let row_start = (y as u64 * stride as u64) as usize;
        for x in (0..width as usize).step_by(32) {
            let p = row_start + x * 3;
            sum += (pixels[p] as u64) + (pixels[p + 1] as u64) + (pixels[p + 2] as u64);
            count += 3;
        }
    }
    sum.checked_div(count).unwrap_or(0) as u32
}

/// True when the frame is (nearly) all black. A leading black frame
/// makes a useless thumbnail, so the probe keeps waiting for a
/// visible one. The threshold (16 ≈ 6 % of full scale) also rejects
/// the darkest part of a fade-in from black.
fn is_mostly_black(frame: &VideoFrame) -> bool {
    mean_luminance(&frame.pixels, frame.width, frame.height, frame.stride) < 16
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn video_extension_detection() {
        assert!(has_video_extension(Path::new("/videos/movie.mp4")));
        assert!(has_video_extension(Path::new("/videos/Clip.MKV")));
        assert!(has_video_extension(Path::new("/videos/clip.webm")));
        assert!(has_video_extension(Path::new("/videos/recording.m2ts")));
        // `.ts` collides with TypeScript — deliberately not a video.
        assert!(!has_video_extension(Path::new("/src/script.ts")));
        // Audio-only extensions are out of scope.
        assert!(!has_video_extension(Path::new("/music/tune.mp3")));
        assert!(!has_video_extension(Path::new("/plain/noext")));
    }

    #[test]
    fn duration_format() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(59), "0:59");
        assert_eq!(format_duration(60), "1:00");
        assert_eq!(format_duration(3599), "59:59");
        assert_eq!(format_duration(3600), "1:00:00");
        assert_eq!(format_duration(3661), "1:01:01");
    }

    #[test]
    fn file_uri_encodes_specials_and_utf8() {
        assert_eq!(
            file_uri(Path::new("/tmp/a b/ü.mp4")).as_deref(),
            Some("file:///tmp/a%20b/%C3%BC.mp4")
        );
        assert_eq!(
            file_uri(Path::new("/v/x.mp4")).as_deref(),
            Some("file:///v/x.mp4")
        );
        assert_eq!(file_uri(Path::new("")).as_deref(), Some("file://"));
    }

    #[test]
    fn corrupt_video_falls_back() {
        let path = std::env::temp_dir().join(format!(
            "zuki-video-probe-corrupt-{}.mp4",
            std::process::id()
        ));
        std::fs::write(&path, b"this is not an mp4 container at all").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits::default();
        let started = std::time::Instant::now();
        assert!(
            video_preview(&path, "corrupt.mp4", &metadata, &limits).is_none(),
            "a corrupt .mp4 must fall back to the binary preview"
        );
        // The bus error must end the probe at once. Without a working
        // bus watch every corrupt file waited out the 5 s budget.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "corrupt file took {:?}",
            started.elapsed()
        );
        let _ = std::fs::remove_file(&path);
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../spikes/preview-backend/fixtures/generated")
            .join(name)
    }

    #[test]
    fn first_frame_of_repo_fixture() {
        let path = fixture("video-1080p.mp4");
        if !path.exists() {
            eprintln!("note: video fixture missing, skipping probe test");
            return;
        }
        if gstreamer::init().is_err() {
            eprintln!("note: GStreamer unavailable, skipping probe test");
            return;
        }

        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits::default();
        let preview = video_preview(&path, "video-1080p.mp4", &metadata, &limits);

        // Soft skip on the result: without an H.264 decoder element
        // (`openh264dec` from gst-plugins-bad, or `avdec_h264` from
        // ffmpeg) the pipeline cannot produce a frame, and the clean
        // fallback (None → binary preview) is the correct result.
        // Checking the decoder by factory name is unreliable — the
        // openh264 *plugin* is not an element factory — so the probe
        // result itself is the source of truth.
        let Some(preview) = preview else {
            eprintln!("note: no H.264 decoder available, skipping frame assertions");
            return;
        };

        assert_eq!(preview.mode, PreviewMode::Video);
        assert_eq!(preview.title, "video-1080p.mp4");
        let image = preview.image.expect("the video preview carries the frame");
        // 1080p is below both image budgets, so the frame is unscaled.
        assert_eq!((image.width, image.height), (1920, 1080));
        assert!(!image.has_alpha);
        assert_eq!(image.pixels.len(), image.rowstride * image.height as usize);
        assert!(preview.subtitle.contains("MP4"));
        // The fixture is exactly 20 s long.
        assert!(
            preview.subtitle.contains("0:20"),
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn rgb_rows_are_padded_to_four_bytes() {
        // 1920 * 3 is already a multiple of 4: no padding.
        assert_eq!(rgb_row_stride(1920, 2, 1920 * 3 * 2), 5760);
        // 854 * 3 = 2562 -> 2564 per row.
        assert_eq!(rgb_row_stride(854, 2, 2564 * 2), 2564);
        // A tightly packed buffer (exactly width*3*height) is honoured.
        assert_eq!(rgb_row_stride(854, 2, 2562 * 2), 2562);
        // Unknown size: the GStreamer default (padded).
        assert_eq!(rgb_row_stride(5, 3, 999), 16);
    }

    #[test]
    fn odd_width_frame_is_not_sheared() {
        // 854 px RGB rows are padded to 2564 bytes (multiple of 4), not
        // 2562: reading them with width*3 shifted every row by 2 bytes
        // and sheared the picture. SMPTE bars are vertical, so a column
        // must keep its colour from top to bottom of the bar area.
        let path = fixture("video-854-bars.mp4");
        if !path.exists() {
            eprintln!("note: video fixture missing, skipping probe test");
            return;
        }
        if gstreamer::init().is_err() {
            eprintln!("note: GStreamer unavailable, skipping probe test");
            return;
        }
        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits::default();
        let Some(preview) = video_preview(&path, "bars.mp4", &metadata, &limits) else {
            eprintln!("note: no H.264 decoder available, skipping frame assertions");
            return;
        };
        let image = preview.image.expect("frame");
        assert_eq!((image.width, image.height), (854, 480));
        let pixel = |x: usize, y: usize| {
            let i = y * image.rowstride + x * 3;
            [image.pixels[i], image.pixels[i + 1], image.pixels[i + 2]]
        };
        // Centres of the 7 top bars, compared near the top and near the
        // bottom of the bar area (the bars cover ~2/3 of the height).
        for bar in 0..7 {
            let x = bar * 854 / 7 + 854 / 14;
            let (top, bottom) = (pixel(x, 20), pixel(x, 280));
            for c in 0..3 {
                assert!(
                    top[c].abs_diff(bottom[c]) < 40,
                    "bar {bar} at x={x}: top {top:?} vs bottom {bottom:?} (sheared)"
                );
            }
        }
    }

    #[test]
    fn black_start_fixture_yields_visible_frame() {
        let path = fixture("video-black-start.mp4");
        if !path.exists() {
            eprintln!("note: video fixture missing, skipping probe test");
            return;
        }
        if gstreamer::init().is_err() {
            eprintln!("note: GStreamer unavailable, skipping probe test");
            return;
        }

        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits::default();
        // The first two seconds of this fixture are pure black
        // (fade-in from black). The probe must skip past them and
        // deliver a visible frame instead of a black thumbnail.
        let Some(preview) = video_preview(&path, "video-black-start.mp4", &metadata, &limits)
        else {
            eprintln!("note: no H.264 decoder available, skipping frame assertions");
            return;
        };
        assert_eq!(preview.mode, PreviewMode::Video);
        let image = preview.image.expect("the video preview carries the frame");
        let mean = mean_luminance(
            &image.pixels,
            image.width as u32,
            image.height as u32,
            image.rowstride as u32,
        );
        assert!(
            mean > 30,
            "the frame must not be the leading black (mean luminance {mean})"
        );
        assert!(preview.subtitle.contains("MP4"));
        assert!(
            preview.subtitle.contains("0:10"),
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn long_black_intro_yields_visible_frame() {
        let path = fixture("video-long-intro.mp4");
        if !path.exists() {
            eprintln!("note: video fixture missing, skipping probe test");
            return;
        }
        if gstreamer::init().is_err() {
            eprintln!("note: GStreamer unavailable, skipping probe test");
            return;
        }

        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits::default();
        // The first four seconds of this fixture are pure black
        // (fade-in from black). The probe seeks to the middle of the
        // video and must deliver a visible frame instead of a black
        // thumbnail.
        let Some(preview) = video_preview(&path, "video-long-intro.mp4", &metadata, &limits) else {
            eprintln!("note: no H.264 decoder available, skipping frame assertions");
            return;
        };
        assert_eq!(preview.mode, PreviewMode::Video);
        let image = preview.image.expect("the video preview carries the frame");
        let mean = mean_luminance(
            &image.pixels,
            image.width as u32,
            image.height as u32,
            image.rowstride as u32,
        );
        assert!(
            mean > 30,
            "the frame must not be the leading black (mean luminance {mean})"
        );
        assert!(preview.subtitle.contains("MP4"));
        assert!(
            preview.subtitle.contains("0:20"),
            "subtitle: {}",
            preview.subtitle
        );
    }

    #[test]
    fn preview_seek_time_is_the_midpoint() {
        assert_eq!(preview_seek_time(None), None, "unknown duration: no seek");
        assert_eq!(
            preview_seek_time(Some(ClockTime::from_seconds(10))).map(|seek| seek.mseconds()),
            Some(5000)
        );
        assert_eq!(
            preview_seek_time(Some(ClockTime::from_seconds(20))).map(|seek| seek.mseconds()),
            Some(10000)
        );
        assert_eq!(
            preview_seek_time(Some(ClockTime::from_seconds(3600))).map(|seek| seek.mseconds()),
            Some(1_800_000)
        );
    }

    #[test]
    fn black_frame_detection() {
        let black = VideoFrame {
            width: 8,
            height: 4,
            stride: 24,
            pixels: vec![0u8; 24 * 4],
        };
        assert!(is_mostly_black(&black), "an all-black frame is black");

        let dim = VideoFrame {
            width: 8,
            height: 4,
            stride: 24,
            pixels: vec![5u8; 24 * 4],
        };
        assert!(
            is_mostly_black(&dim),
            "a nearly black frame (fade-in) counts as black"
        );

        let threshold_edge = VideoFrame {
            width: 8,
            height: 4,
            stride: 24,
            pixels: vec![15u8; 24 * 4],
        };
        assert!(
            is_mostly_black(&threshold_edge),
            "a frame just below the threshold counts as black"
        );

        let bright = VideoFrame {
            width: 8,
            height: 4,
            stride: 24,
            pixels: vec![200u8; 24 * 4],
        };
        assert!(!is_mostly_black(&bright), "a bright frame is not black");
    }
}
