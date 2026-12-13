//! Audio preview (since feat/audio-preview): waveform + duration.
//!
//! A `playbin` decodes the file, and an `appsink` grabs the raw samples
//! (forced to S16LE mono, so the rendering is independent of the source
//! format). The probe decodes only the first `WAVE_WINDOW_MS` of the
//! stream — decoding a whole track would stall the preview lane for
//! minutes — and folds it into peak buckets, which are drawn as a
//! cairo waveform onto a transparent canvas (the pane background shows
//! through, the ink follows the color scheme like the font specimen).
//! The probe runs on a dedicated worker thread with its own
//! `glib::MainContext` — the same machinery as `video.rs`, because
//! GStreamer's asynchronous state changes need a running main loop. A
//! deadline source guarantees the loop always terminates, and the
//! caller applies an external timeout on top. Any failure — missing
//! GStreamer, missing decoder, corrupt file, timeout — returns `None`
//! and the binary preview takes over, so a misnamed file never shows
//! an empty preview.

use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cairo::{Antialias, Context, Format, ImageSurface};
use gstreamer::prelude::*;
use gstreamer::{
    Caps, ClockTime, ElementFactory, FlowSuccess, Format as GstFormat, MessageType, State,
};
use gstreamer_app::{AppSink, AppSinkCallbacks};
use zuki_core::i18n::{Value, t};
use zuki_fs::format_size;

use crate::video::{file_uri, format_duration};
use crate::{Preview, PreviewImage, PreviewLimits, PreviewMode};

/// Internal deadline of the GStreamer probe: the main loop is quit
/// unconditionally after this.
const PROBE_BUDGET: Duration = Duration::from_secs(5);
/// External budget of [`audio_preview`]: the worker terminates by
/// itself well before this (0.5 s state wait + 5 s budget + 0.5 s
/// teardown), the timeout only guards against pathological hangs.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// How much stream time the waveform covers: the beginning of the
/// track. Decoding a whole track is out of the question for long
/// files (a 4-minute song would stall the preview lane).
const WAVE_WINDOW_MS: u64 = 5000;
/// Peak buckets for the full window (shorter files get proportionally
/// fewer, clamped).
const WAVE_BUCKETS_MAX: usize = 200;

/// Waveform canvas. Wide and short, like the font specimen: the
/// preview pane is tall, and the image is top-anchored.
const WAVE_WIDTH: i32 = 1024;
const WAVE_HEIGHT: i32 = 360;
const MARGIN_X: f64 = 48.0;
/// Minimum bar height in canvas pixels — a fully silent track still
/// shows a (flat) waveform instead of an empty canvas.
const MIN_BAR: f64 = 3.0;

#[derive(Default)]
struct ProbeResult {
    duration: Option<ClockTime>,
    /// Per-bucket peak amplitude, 0.0–1.0. Pre-sized before the probe
    /// runs, so it is *not* the "did we get audio" signal — that is
    /// `received`.
    buckets: Vec<f64>,
    /// Samples the appsink actually delivered. Zero when the probe
    /// never decoded audio (missing decoder, bus error, no audio
    /// track, corrupt file) — then the binary fallback must take over.
    received: u64,
}

/// Detects audio containers by extension. `.ts` is deliberately
/// excluded (TypeScript collision, same rule as the video preview),
/// and `.mid`/`.midi` stay out too — MIDI carries no samples, so a
/// waveform is impossible.
pub fn has_audio_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp3"
                    | "wav"
                    | "wave"
                    | "flac"
                    | "ogg"
                    | "oga"
                    | "opus"
                    | "m4a"
                    | "m4b"
                    | "aac"
                    | "mka"
            )
        })
}

/// Audio preview: waveform image + duration in the subtitle. Returns
/// `None` (→ binary fallback) on any probe failure.
pub(crate) fn audio_preview(
    path: &Path,
    title: &str,
    metadata: &std::fs::Metadata,
    limits: &PreviewLimits,
    dark: bool,
) -> Option<Preview> {
    if !has_audio_extension(path) {
        return None;
    }
    if metadata.len() > limits.max_audio_bytes {
        return None;
    }

    let result = probe_waveform(path)?;
    // The probe ran but never decoded a single sample (no decoder
    // element, bus error, no audio track, corrupt file): the binary
    // fallback is the answer. (Buckets alone cannot signal this — they
    // are pre-sized before the probe runs.)
    if result.received == 0 {
        return None;
    }
    // The probe fills the full 5 s window; for a shorter track the
    // buckets past the end of the file are zero. Fold the grid back to
    // the real duration so the waveform spans the whole canvas.
    let buckets = match result.duration {
        Some(duration) => {
            let duration_ms = duration.mseconds().min(WAVE_WINDOW_MS);
            if 0 < duration_ms && duration_ms < WAVE_WINDOW_MS {
                downsample_peaks(&result.buckets, WAVE_WINDOW_MS, duration_ms)
            } else {
                result.buckets
            }
        }
        None => result.buckets,
    };

    let pixels = draw_waveform(&buckets, dark)?;

    let format = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_uppercase())
        .unwrap_or_else(|| "audio".into());
    let size = format_size(metadata.len()).to_string();
    let subtitle = match result.duration {
        Some(duration) => t(
            "y-preview-audio",
            &[
                ("format", Value::str(format)),
                ("duration", Value::str(format_duration(duration.seconds()))),
                ("size", Value::str(size)),
            ],
        ),
        None => t(
            "y-preview-audio-noduration",
            &[("format", Value::str(format)), ("size", Value::str(size))],
        ),
    };

    Some(Preview {
        mode: PreviewMode::Audio,
        title: title.to_string(),
        subtitle,
        body: String::new(),
        image: Some(PreviewImage {
            width: WAVE_WIDTH,
            height: WAVE_HEIGHT,
            rowstride: (WAVE_WIDTH * 4) as usize,
            has_alpha: true,
            pixels,
        }),
        truncated: false,
        language: None,
        pdf: None,
    })
}

/// Bucket index for a stream time — pure, unit-testable.
fn bucket_index(ms: u64, window_ms: u64, buckets: usize) -> usize {
    if buckets == 0 {
        return 0;
    }
    let index = (ms as u128 * buckets as u128) / window_ms.max(1) as u128;
    index.min(buckets as u128 - 1) as usize
}

/// Number of buckets for the capture window: proportional to the
/// window, clamped so short files still get a readable waveform.
fn bucket_count(window_ms: u64) -> usize {
    let proportional = (WAVE_BUCKETS_MAX as u64 * window_ms) / WAVE_WINDOW_MS;
    proportional.clamp(16, WAVE_BUCKETS_MAX as u64) as usize
}

/// Folds the peak grid of a `src_window_ms` capture into a grid that
/// spans the shorter `target_window_ms`. Each target bucket takes the
/// max over every source bucket overlapping its time range, so a short
/// file that only fills the front of the full-window grid keeps its
/// envelope. A source bucket straddling a target boundary may lift both
/// neighbors (acceptable: the waveform is a visual peak envelope, not
/// data).
fn downsample_peaks(src: &[f64], src_window_ms: u64, target_window_ms: u64) -> Vec<f64> {
    let target = bucket_count(target_window_ms);
    let n = src.len();
    let mut out = vec![0.0f64; target];
    if n == 0 || src_window_ms == 0 {
        return out;
    }
    for (i, slot) in out.iter_mut().enumerate() {
        let start_ms = i as u128 * target_window_ms as u128 / target as u128;
        let end_ms = (i + 1) as u128 * target_window_ms as u128 / target as u128;
        let j0 = (start_ms * n as u128 / src_window_ms as u128).min(n as u128 - 1) as usize;
        let j1 = ((end_ms - 1) * n as u128 / src_window_ms as u128).min(n as u128 - 1) as usize;
        *slot = src[j0..=j1].iter().copied().fold(0.0f64, f64::max);
    }
    out
}

/// Runs the GStreamer probe on a worker thread and waits up to
/// [`PROBE_TIMEOUT`] for the result.
fn probe_waveform(path: &Path) -> Option<ProbeResult> {
    let uri = file_uri(path)?;
    // Initializes the GStreamer registry once per process (idempotent,
    // thread-safe). Without plugins the elements below simply fail.
    if gstreamer::init().is_err() {
        return None;
    }

    let (tx, rx) = mpsc::channel::<ProbeResult>();
    let Ok(handle) = std::thread::Builder::new()
        .name("zuki-audio-probe".into())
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

    // Deadline: quits the loop even when no sample and no EOS and no
    // error ever arrive (e.g. a stream without an audio track).
    let deadline_loop = loop_.clone();
    let _deadline = glib::timeout_source_new(
        PROBE_BUDGET,
        Some("zuki-audio-probe-deadline"),
        glib::Priority::default(),
        move || {
            deadline_loop.quit();
            glib::ControlFlow::Break
        },
    )
    .attach(Some(ctx));

    // 1) Elements. playbin covers every container/codec combination the
    //    system plugins provide; its internal converter negotiates the
    //    sink caps below. A video track in a misnamed audio file goes
    //    to playbin's internal fakesink — we only need the samples.
    let Ok(playbin) = ElementFactory::make("playbin").build() else {
        return ProbeResult::default();
    };
    // S16LE mono: the converter resamples/converts as needed (the wide
    // rate range keeps the native rate), and the little-endian format
    // makes the sample read unambiguous on any host endianness.
    let Ok(caps) = Caps::from_str("audio/x-raw,format=S16LE,channels=(int)1,rate=(int)[1,192000]")
    else {
        return ProbeResult::default();
    };

    // 2) AppSink: fold the samples into peak buckets. The capture ends
    //    when the stream time passes the window (or EOS/deadline);
    //    `sync(false)` means the pipeline decodes faster than real
    //    time, so the 5 s window costs well under a second of wall time.
    // The buckets are pre-sized to the full window BEFORE the pipeline
    // starts: a short file is decoded during the state-transition wait
    // below, and the callback (on the streaming thread) must never see
    // an empty vec — samples that arrive before a later resize would be
    // dropped (flat-line race found via screenshot review). If the
    // duration turns out shorter than the window, `audio_preview`
    // downsamples afterwards.
    let buckets = Arc::new(Mutex::new(vec![0.0f64; bucket_count(WAVE_WINDOW_MS)]));
    let rate_cell = Arc::new(AtomicU32::new(0));
    let received = Arc::new(AtomicU64::new(0));

    let buckets_cb = buckets.clone();
    let rate_cb = rate_cell.clone();
    let received_cb = received.clone();
    let sink_loop = loop_.clone();
    let callbacks = AppSinkCallbacks::builder()
        .new_sample(move |sink| {
            let Ok(sample) = sink.pull_sample() else {
                sink_loop.quit();
                return Ok(FlowSuccess::Ok);
            };
            let Some(buffer) = sample.buffer() else {
                sink_loop.quit();
                return Ok(FlowSuccess::Ok);
            };
            let Ok(mapped) = buffer.map_readable() else {
                sink_loop.quit();
                return Ok(FlowSuccess::Ok);
            };
            // Native rate from the negotiated caps (first sample wins).
            if let Some(structure) = sample.caps().and_then(|caps| caps.structure(0)) {
                let rate = structure
                    .get::<u32>("rate")
                    .ok()
                    .or_else(|| structure.get::<i32>("rate").ok().map(|v| v as u32))
                    .unwrap_or(0);
                let _ = rate_cb.compare_exchange(0, rate, Ordering::Relaxed, Ordering::Relaxed);
            }
            let rate = rate_cb.load(Ordering::Relaxed);
            let sample_count = mapped.as_slice().len() / 2;
            let received_count = received_cb.fetch_add(sample_count as u64, Ordering::Relaxed);
            // Streams without pts fall back to the sample count.
            let start_ms = buffer
                .pts()
                .map(|pts| pts.mseconds())
                .unwrap_or(received_count.saturating_mul(1000) / rate.max(1) as u64);
            let Ok(mut all) = buckets_cb.lock() else {
                return Ok(FlowSuccess::Ok);
            };
            let n = all.len();
            if n == 0 || rate == 0 || sample_count == 0 {
                return Ok(FlowSuccess::Ok);
            }
            // A buffer may cover a large span of stream time (a small
            // WAV arrives as a handful of buffers, each one a fraction
            // of the file), so the time must advance sample by sample —
            // mapping the whole buffer to its start pts would spike one
            // bucket and leave the rest silent.
            let rate128 = rate as u128;
            for (offset, pair) in mapped.as_slice().as_chunks::<2>().0.iter().enumerate() {
                let t_ms = start_ms.saturating_add((offset as u128 * 1000 / rate128) as u64);
                if t_ms >= WAVE_WINDOW_MS {
                    // The whole window is captured — the rest of the
                    // track would only fill the same buckets again.
                    sink_loop.quit();
                    break;
                }
                let index = bucket_index(t_ms, WAVE_WINDOW_MS, n);
                let peak = i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs() as f64 / 32768.0;
                if peak > all[index] {
                    all[index] = peak;
                }
            }
            Ok(FlowSuccess::Ok)
        })
        .build();

    let app_sink = AppSink::builder()
        .caps(&caps)
        .max_buffers(4)
        .drop(true)
        .sync(false)
        .callbacks(callbacks)
        .build();

    playbin.set_property("audio-sink", glib::Value::from(&app_sink));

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

    // 4) Start, then read the duration — it feeds the subtitle, and a
    //    track shorter than the 5 s window is folded back to its real
    //    duration in `audio_preview` (downsample_peaks).
    // The `uri` property (string) instead of `URIHandler::set_uri`: in
    // the full app process the GType interface check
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
        .query_duration_generic(GstFormat::Time)
        .and_then(|value| match value {
            gstreamer::GenericFormattedValue::Time(Some(time)) => Some(time),
            _ => None,
        });

    // No resize here: the buckets were pre-sized before playback (a
    // short file may already have been fully decoded by the time the
    // duration is known). Downsampling to the real duration happens in
    // `audio_preview`, after the probe returned.
    loop_.run();

    // 5) Teardown: back to NULL, wait briefly for the transition.
    let _ = playbin.set_state(State::Null);
    let _ = playbin.state(ClockTime::from_mseconds(500));

    let buckets = buckets.lock().unwrap().clone();
    ProbeResult {
        duration,
        buckets,
        received: received.load(Ordering::Relaxed),
    }
}

/// Renders the peak buckets as a centered bar waveform on a
/// transparent 1024×360 canvas and returns straight (unpremultiplied)
/// RGBA pixels — the cairo/pixel mechanics are the font specimen's.
fn draw_waveform(buckets: &[f64], dark: bool) -> Option<Vec<u8>> {
    let (ink_r, ink_g, ink_b) = if dark {
        (0.88, 0.88, 0.88)
    } else {
        (0.13, 0.13, 0.13)
    };

    // The context is scoped so it is dropped before `surface.data()`:
    // cairo-rs refuses to hand out the pixel buffer while the surface's
    // reference count is above 1, and the context references it.
    let mut surface = ImageSurface::create(Format::ARgb32, WAVE_WIDTH, WAVE_HEIGHT).ok()?;
    {
        let ctx = Context::new(&surface).ok()?;
        // `Antialias::Default` picks SUBPIXEL (LCD) antialiasing for
        // 3-channel targets, which fringes every edge blue/green/red —
        // force grayscale.
        ctx.set_antialias(Antialias::Good);
        ctx.set_source_rgb(ink_r, ink_g, ink_b);

        let mid = WAVE_HEIGHT as f64 / 2.0;
        let max_half = mid - 48.0;
        let usable = WAVE_WIDTH as f64 - 2.0 * MARGIN_X;
        let n = buckets.len().max(1);
        let slot = usable / n as f64;
        for (i, &peak) in buckets.iter().enumerate() {
            let x = MARGIN_X + i as f64 * slot;
            let height = MIN_BAR.max(peak * 2.0 * max_half);
            ctx.rectangle(x, mid - height / 2.0, slot * 0.6, height);
        }
        let _ = ctx.fill();
    }

    // Cairo stores ARgb32 pixels as native-endian 32-bit words
    // (0xAARRGGBB) with PREMULTIPLIED alpha — B,G,R,A bytes on
    // little-endian. The texture expects straight (non-premultiplied)
    // R,G,B,A, so partially covered pixels are unpremultiplied.
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    let mut pixels = Vec::with_capacity((WAVE_WIDTH * WAVE_HEIGHT * 4) as usize);
    for row in 0..WAVE_HEIGHT {
        let start = (row as usize) * stride;
        for col in 0..WAVE_WIDTH {
            let offset = start + (col as usize) * 4;
            let alpha = data[offset + 3];
            if alpha == 0 {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            } else if alpha == 255 {
                pixels.push(data[offset + 2]); // R
                pixels.push(data[offset + 1]); // G
                pixels.push(data[offset]); // B
                pixels.push(255);
            } else {
                let alpha32 = alpha as u32;
                let unmul = |v: u8| ((v as u32 * 255 + alpha32 / 2) / alpha32).min(255) as u8;
                pixels.push(unmul(data[offset + 2])); // R
                pixels.push(unmul(data[offset + 1])); // G
                pixels.push(unmul(data[offset])); // B
                pixels.push(alpha);
            }
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn audio_extension_detection() {
        assert!(has_audio_extension(Path::new("/music/tune.mp3")));
        assert!(has_audio_extension(Path::new("/music/track.WAV")));
        assert!(has_audio_extension(Path::new("/music/track.wave")));
        assert!(has_audio_extension(Path::new("/music/lossless.flac")));
        assert!(has_audio_extension(Path::new("/music/vorbis.ogg")));
        assert!(has_audio_extension(Path::new("/music/vorbis.oga")));
        assert!(has_audio_extension(Path::new("/music/codec.opus")));
        assert!(has_audio_extension(Path::new("/music/aac-track.m4a")));
        assert!(has_audio_extension(Path::new("/music/podcast.m4b")));
        assert!(has_audio_extension(Path::new("/music/raw.aac")));
        assert!(has_audio_extension(Path::new("/music/matroska.mka")));
        // `.ts` collides with TypeScript — deliberately not audio.
        assert!(!has_audio_extension(Path::new("/music/stream.ts")));
        // MIDI carries no samples — no waveform possible.
        assert!(!has_audio_extension(Path::new("/music/tune.mid")));
        // A video container with sound is the video preview's job.
        assert!(!has_audio_extension(Path::new("/videos/clip.m4v")));
        assert!(!has_audio_extension(Path::new("/plain/noext")));
    }

    #[test]
    fn bucket_index_math() {
        // First sample → first bucket, last moment → last bucket.
        assert_eq!(bucket_index(0, 5000, 200), 0);
        assert_eq!(bucket_index(4999, 5000, 200), 199);
        // Midpoint maps to the middle bucket.
        assert_eq!(bucket_index(2500, 5000, 200), 100);
        // Beyond the window stays clamped (no out-of-bounds).
        assert_eq!(bucket_index(9000, 5000, 200), 199);
        // Time inside a tiny window maps within range.
        assert_eq!(bucket_index(0, 1, 16), 0);
        // Degenerate bucket count.
        assert_eq!(bucket_index(100, 5000, 0), 0);
    }

    #[test]
    fn bucket_count_scales_with_window() {
        assert_eq!(bucket_count(5000), 200);
        assert_eq!(bucket_count(1000), 40);
        // Clamped for tiny windows.
        assert_eq!(bucket_count(1), 16);
    }

    #[test]
    fn downsample_peaks_folds_to_duration() {
        let mut src = vec![0.0f64; 200];
        src[10] = 1.0; // 250–275 ms of the 5 s grid
        // 1 s of a 5 s grid: 40 buckets of 25 ms — the peak lands
        // exactly in bucket 10, no leak.
        let out = downsample_peaks(&src, 5000, 1000);
        assert_eq!(out.len(), 40);
        assert_eq!(out.iter().filter(|&&v| v > 0.0).count(), 1);
        assert_eq!(out[10], 1.0);
        // Identity: the full window keeps the grid unchanged.
        assert_eq!(downsample_peaks(&src, 5000, 5000), src);
        // Clamped target grid (16 buckets of 6.25 ms for 100 ms) is
        // finer than the 25 ms source grid: the peak at 0–25 ms lifts
        // its four overlapping target buckets.
        let mut front = vec![0.0f64; 200];
        front[0] = 1.0;
        let out2 = downsample_peaks(&front, 5000, 100);
        assert_eq!(out2.len(), 16);
        assert!(out2.iter().take(4).all(|&v| v == 1.0));
        assert!(out2.iter().skip(4).all(|&v| v == 0.0));
    }

    /// Writes a RIFF/WAVE file (PCM16 mono) — the same hand-rolled
    /// fixture pattern as the archive tests, no external tools.
    fn write_wav(path: &Path, rate: u32, seconds: u32, frequency: f64, amplitude: i16) {
        let samples = (rate as usize) * (seconds as usize);
        let data_len = samples * 2;
        let mut out = Vec::with_capacity(44 + data_len);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36u64 + data_len as u64) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
        out.extend_from_slice(&2u16.to_le_bytes()); // block align
        out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());
        for i in 0..samples {
            let value = (amplitude as f64
                * (2.0 * std::f64::consts::PI * frequency * i as f64 / rate as f64))
                as i16;
            out.extend_from_slice(&value.to_le_bytes());
        }
        std::fs::write(path, out).unwrap();
    }

    fn wav_fixture(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("zuki-preview-audio-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{label}.wav"));
        // 1 s of a 440 Hz sine at half amplitude, 8 kHz — small file,
        // rate within the probe caps, duration exactly 0:01.
        write_wav(&path, 8000, 1, 440.0, 16000);
        path
    }

    fn preview_fixture(label: &str, dark: bool) -> Option<Preview> {
        if gstreamer::init().is_err() {
            eprintln!("note: GStreamer unavailable, skipping audio probe test");
            return None;
        }
        let path = wav_fixture(label);
        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits::default();
        let preview = audio_preview(
            &path,
            path.file_name().unwrap().to_str().unwrap(),
            &metadata,
            &limits,
            dark,
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        preview
    }

    #[test]
    fn wav_fixture_renders_waveform() {
        let Some(preview) = preview_fixture("probe", false) else {
            return; // soft skip: no GStreamer/wavparse on this machine
        };
        assert_eq!(preview.mode, PreviewMode::Audio);
        let image = preview.image.expect("waveform image");
        assert_eq!((image.width, image.height), (WAVE_WIDTH, WAVE_HEIGHT));
        assert!(image.has_alpha, "canvas must be transparent");
        assert_eq!(image.rowstride, (WAVE_WIDTH * 4) as usize);
        // 1 s sine at half amplitude: every bucket peaks near 0.5, so
        // the canvas must carry a substantial amount of dark ink.
        // (Threshold is far above the ~2 k px a flat MIN_BAR line
        // would leave behind — that is how the pre-resize race showed
        // up in the screenshot.)
        let total = image.pixels.len() / 4;
        let transparent = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 0)
            .count();
        let ink = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 255 && px[0] < 60)
            .count();
        assert!(transparent > total / 2, "transparent background expected");
        assert!(ink > 20_000, "waveform ink expected, got {ink}");
        // Grayscale antialiasing keeps every pixel neutral; subpixel
        // (LCD) antialiasing would fringe the edges blue/green/red.
        assert_eq!(fringed_pixels(&image.pixels, 4), 0, "no subpixel fringing");
        // The 8 kHz fixture is exactly 1 s long.
        assert!(
            preview.subtitle.contains("WAV"),
            "subtitle: {}",
            preview.subtitle
        );
        assert!(
            preview.subtitle.contains("0:01"),
            "subtitle: {}",
            preview.subtitle
        );
    }

    /// Counts pixels whose RGB channels differ by more than `tol`.
    fn fringed_pixels(pixels: &[u8], tol: u8) -> usize {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| {
                let rgb = &px[..3];
                let max = *rgb.iter().max().unwrap_or(&0);
                let min = *rgb.iter().min().unwrap_or(&0);
                max - min > tol
            })
            .count()
    }

    #[test]
    fn dark_palette_renders_light_ink() {
        let Some(preview) = preview_fixture("dark", true) else {
            return; // soft skip: no GStreamer/wavparse on this machine
        };
        let image = preview.image.expect("waveform image");
        let total = image.pixels.len() / 4;
        let transparent = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 0)
            .count();
        let ink = image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 255 && px[0] > 200)
            .count();
        assert!(transparent > total / 2, "transparent background expected");
        assert!(ink > 20_000, "light ink expected, got {ink}");
    }

    #[test]
    fn corrupt_audio_falls_back() {
        let path = std::env::temp_dir().join(format!(
            "zuki-audio-probe-corrupt-{}.mp3",
            std::process::id()
        ));
        std::fs::write(&path, b"this is not an mp3 stream at all").unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits::default();
        let started = std::time::Instant::now();
        assert!(
            audio_preview(&path, "corrupt.mp3", &metadata, &limits, false).is_none(),
            "a corrupt .mp3 must fall back to the binary preview"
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

    #[test]
    fn oversized_audio_falls_back() {
        let path = wav_fixture("big");
        let metadata = std::fs::metadata(&path).unwrap();
        let limits = PreviewLimits {
            max_audio_bytes: 16,
            ..PreviewLimits::default()
        };
        assert!(
            audio_preview(&path, "big.wav", &metadata, &limits, false).is_none(),
            "an oversized audio file must fall back to the binary preview"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
