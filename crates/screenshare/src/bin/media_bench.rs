//! `media-bench`: Stage 17A's repeatable media-path benchmark. It runs one source through the
//! SAME capture -> raw-frame queue -> AV1 encoder -> `MediaObject` path the sharer uses (same
//! `Av1Config` construction, same `DropOldest` policy as `Sharer::run`), drains the objects like a
//! publisher would, and reports the quality counters, CPU and memory - with no network, Holochain
//! or browser involved, so what it shows is the publisher side alone.
//!
//! ```text
//! media-bench --source synthetic --width 1280 --height 720 --fps 15 --seconds 20
//! media-bench --source synthetic --unpaced ...      # the encoder's raw capacity (no pacing)
//! media-bench --source screen    --width 1920 --height 1080 --fps 30
//! media-bench --source file --file ./clip.mp4 --width 1280 --height 720 --fps 15
//! ```
//!
//! Measurement only: nothing here tunes the encoder or changes what the pipeline produces.

use anyhow::{bail, Context, Result};
use clap::{Parser, ValueEnum};
use holochain_moq_codec_av1::{
    cpu_count, cpu_percent, drm_video_engine_percent, process_sample, rapl_watts,
    sample_drm_fdinfo, sample_rapl_package, Av1Config, Av1Source, EncoderKind, QueuePolicy,
    StatsSnapshot,
};
use holochain_moq_realtime::MediaObjectSource;
use holochain_moq_screen_linux::{ScreenConfig, ScreenSource};
use holochain_moq_video::{
    RawVideoFrame, SyntheticVideoFrameSource, VideoFrameSource, VideoSourceError,
};
use holochain_moq_video_file::{FileVideoConfig, FileVideoSource};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, ValueEnum, Debug)]
enum Source {
    Synthetic,
    Screen,
    File,
    StaticDesktop,
    ScrollingText,
    MovingContent,
}

#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
enum EncoderChoice {
    Rav1e,
    Svt,
}

struct ControlledPatternSource {
    kind: Source,
    width: usize,
    height: usize,
    fps: u32,
    next: u64,
    pace: Option<Duration>,
    next_at: Option<tokio::time::Instant>,
}

#[async_trait::async_trait]
impl VideoFrameSource for ControlledPatternSource {
    async fn next_frame(&mut self) -> Result<Option<RawVideoFrame>, VideoSourceError> {
        if let Some(interval) = self.pace {
            let now = tokio::time::Instant::now();
            let target = self.next_at.unwrap_or(now);
            if target > now {
                tokio::time::sleep_until(target).await;
            }
            self.next_at = Some(target + interval);
        }
        let n = self.next;
        self.next += 1;
        let (w, h) = (self.width, self.height);
        let mut y = vec![24u8; w * h];
        let mut u = vec![128u8; (w / 2) * (h / 2)];
        let mut v = vec![128u8; (w / 2) * (h / 2)];
        match self.kind {
            Source::StaticDesktop => {
                for row in 0..h {
                    let base = row * w;
                    if row < 32 {
                        y[base..base + w].fill(42);
                    } else {
                        for col in 0..w {
                            if col < w / 6 {
                                y[base + col] = 32;
                            } else if (row % 20) < 10 && (col % 14) < 9 && col < (w * 4 / 5) {
                                y[base + col] = 185;
                            }
                        }
                    }
                }
                let cx = w.saturating_sub(80) + ((n as usize * 3) % 32);
                let cy = 6;
                for row in cy..(cy + 18).min(h) {
                    for col in cx..(cx + 28).min(w) {
                        y[row * w + col] = 230;
                    }
                }
            }
            Source::ScrollingText => {
                let scroll = (n as usize * 4) % h.max(1);
                for row in 0..h {
                    let src_row = (row + scroll) % h.max(1);
                    let is_line = (src_row % 24) >= 6 && (src_row % 24) < 18;
                    let line_len = (w / 3) + ((src_row / 24 * 97) % (w / 2).max(1));
                    let base = row * w;
                    for col in 0..w {
                        if is_line && col >= 40 && col < line_len && ((col + src_row) % 9) < 6 {
                            y[base + col] = 235;
                        } else {
                            y[base + col] = 18;
                        }
                    }
                }
            }
            Source::MovingContent => {
                let bx = (n as usize * 11) % w.saturating_sub(120).max(1);
                let by = (n as usize * 7) % h.saturating_sub(90).max(1);
                for row in 0..h {
                    let base = row * w;
                    for col in 0..w {
                        let in_box = col >= bx && col < bx + 120 && row >= by && row < by + 90;
                        y[base + col] = if in_box {
                            (((col - bx) * 2 + (row - by) + n as usize * 5) % 200 + 30) as u8
                        } else {
                            (((col + row * 2 + n as usize * 3) % 180) + 25) as u8
                        };
                    }
                }
                for crow in 0..h / 2 {
                    for ccol in 0..w / 2 {
                        u[crow * (w / 2) + ccol] = ((ccol + n as usize * 2) % 160 + 48) as u8;
                        v[crow * (w / 2) + ccol] = ((crow + n as usize * 3) % 160 + 48) as u8;
                    }
                }
            }
            _ => unreachable!(),
        }
        Ok(Some(RawVideoFrame {
            width: w,
            height: h,
            sequence: n,
            capture_timestamp_ms: n * 1000 / self.fps.max(1) as u64,
            y,
            u,
            v,
        }))
    }
}

fn git_sha_short() -> String {
    if let Some(s) = option_env!("GIT_SHA") {
        return s.to_string();
    }
    std::process::Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum, default_value_t = Source::Synthetic)]
    source: Source,
    #[arg(long)]
    file: Option<PathBuf>,
    #[arg(long, default_value_t = 1280)]
    width: u32,
    #[arg(long, default_value_t = 720)]
    height: u32,
    #[arg(long, default_value_t = 15)]
    fps: u32,
    /// How long to run, in seconds.
    #[arg(long, default_value_t = 20)]
    seconds: u64,
    /// Synthetic/pattern only: no real-time pacing and a lossless queue - the encoder's raw capacity.
    #[arg(long)]
    unpaced: bool,
    /// Stop after this many encoded objects (for comparing runs over exactly the same frames).
    #[arg(long)]
    frames: Option<u64>,
    /// Print one JSON object instead of the table.
    #[arg(long)]
    json: bool,
    /// Stage 17B: rav1e threads for one frame's work (default: the production default).
    #[arg(long)]
    threads: Option<usize>,
    /// Stage 17B: target tiles per frame (default: the production default; 1 = untiled).
    #[arg(long)]
    tiles: Option<usize>,
    /// Encoder backend (default: `rav1e`, the production default).
    #[arg(long, value_enum, default_value_t = EncoderChoice::Rav1e)]
    encoder: EncoderChoice,
    /// SVT-AV1 preset when `--encoder svt` is selected.
    #[arg(long, default_value_t = 10)]
    svt_preset: i8,
    /// SVT-AV1 CRF when `--encoder svt` is selected.
    #[arg(long, default_value_t = 35)]
    svt_crf: u32,
    /// Optional keyframe interval override (in frames).
    #[arg(long)]
    keyint: Option<u64>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[tokio::main]
async fn main() -> Result<()> {
    // Release builds refuse to run with SSLKEYLOGFILE set (TLS secrets would reach disk).
    holochain_moq_realtime::quic_transport::refuse_if_sslkeylogfile_set()?;
    let args = Args::parse();
    let (source, label, fps, policy): (Box<dyn VideoFrameSource>, String, u32, QueuePolicy) =
        match args.source {
            Source::Synthetic => {
                let s = SyntheticVideoFrameSource::new(
                    args.width as usize,
                    args.height as usize,
                    args.fps,
                    u64::MAX,
                );
                if args.unpaced {
                    (
                        Box::new(s),
                        "synthetic (unpaced)".into(),
                        args.fps,
                        QueuePolicy::Lossless,
                    )
                } else {
                    (
                        Box::new(s.paced()),
                        "synthetic".into(),
                        args.fps,
                        QueuePolicy::DropOldest,
                    )
                }
            }
            Source::Screen => (
                Box::new(
                    ScreenSource::open(ScreenConfig {
                        width: args.width,
                        height: args.height,
                        fps: args.fps,
                        display: None,
                    })
                    .await?,
                ),
                "screen".into(),
                args.fps,
                QueuePolicy::DropOldest,
            ),
            Source::File => {
                let path = args.file.clone().context("--source file needs --file")?;
                let mut fc = FileVideoConfig::new(&path);
                fc.max_width = args.width;
                fc.max_height = args.height;
                fc.max_fps = args.fps;
                let src = FileVideoSource::open(&fc)?;
                let (w, h) = src.size();
                let rate = src.fps();
                (
                    Box::new(src),
                    format!("file {w}x{h}"),
                    rate,
                    QueuePolicy::DropOldest,
                )
            }
            kind @ (Source::StaticDesktop | Source::ScrollingText | Source::MovingContent) => {
                let name = match kind {
                    Source::StaticDesktop => "static-desktop",
                    Source::ScrollingText => "scrolling-text",
                    Source::MovingContent => "moving-content",
                    _ => unreachable!(),
                };
                let (pace, policy, label) = if args.unpaced {
                    (None, QueuePolicy::Lossless, format!("{name} (unpaced)"))
                } else {
                    (
                        Some(Duration::from_secs_f64(1.0 / args.fps.max(1) as f64)),
                        QueuePolicy::DropOldest,
                        name.to_string(),
                    )
                };
                (
                    Box::new(ControlledPatternSource {
                        kind,
                        width: args.width as usize,
                        height: args.height as usize,
                        fps: args.fps.max(1),
                        next: 0,
                        pace,
                        next_at: None,
                    }),
                    label,
                    args.fps.max(1),
                    policy,
                )
            }
        };
    if args.seconds == 0 {
        bail!("--seconds must be > 0");
    }
    // Production settings: `Av1Config { fps, ..Default::default() }` as the CLI and the web app
    // build it (so its quantizer, keyframe interval, threads and tiles are the shipped ones),
    // unless --threads/--tiles/--encoder/--keyint override them for an experiment.
    let defaults = Av1Config::default();
    let encoder_kind = match args.encoder {
        EncoderChoice::Rav1e => EncoderKind::Rav1e,
        EncoderChoice::Svt => EncoderKind::SvtAv1 {
            preset: args.svt_preset,
            crf: args.svt_crf,
            in_flight: 1,
            level_of_parallelism: 0,
        },
    };
    let encoder_label = match args.encoder {
        EncoderChoice::Rav1e => "rav1e".to_string(),
        EncoderChoice::Svt => format!("svt-av1(p={},crf={})", args.svt_preset, args.svt_crf),
    };
    let cfg = Av1Config {
        fps,
        threads: args.threads.unwrap_or(defaults.threads),
        tiles: args.tiles.unwrap_or(defaults.tiles),
        keyframe_interval: args.keyint.unwrap_or(defaults.keyframe_interval),
        encoder: encoder_kind,
        ..defaults
    };
    let (quantizer, keyframe_interval, raw_queue) =
        (cfg.quantizer, cfg.keyframe_interval, cfg.raw_queue_capacity);
    let mut av1 = Av1Source::from_video_source(cfg, source, policy)?;
    let stats = av1.stats();
    // What the encoder actually holds (not what was asked for), so a setting that never arrives
    // cannot be mistaken for one that was applied.
    let (eff_threads, eff_tiles) = (av1.config().threads, av1.config().tiles);

    let started = Instant::now();
    let cpu0 = process_sample();
    let drm0 = sample_drm_fdinfo(None);
    let rapl0 = sample_rapl_package();
    let mut cpu_samples: Vec<f64> = vec![];
    let mut rss_max = 0u64;
    let mut last_cpu = cpu0;
    let mut next_sample = started + Duration::from_secs(1);
    let mut objects = 0u64;
    let mut ended = "duration reached";
    let mut first_at: Option<Duration> = None;
    let deadline = started + Duration::from_secs(args.seconds);
    while Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(200), av1.next_object()).await {
            Ok(Ok(Some(_))) => {
                objects += 1;
                first_at.get_or_insert(started.elapsed());
                if args.frames.is_some_and(|n| objects >= n) {
                    ended = "frame count reached";
                    break;
                }
            }
            Ok(Ok(None)) => {
                ended = "the source ended";
                break;
            }
            Ok(Err(e)) => bail!("the pipeline failed: {e:#}"),
            Err(_) => {}
        }
        if Instant::now() >= next_sample {
            next_sample += Duration::from_secs(1);
            if let (Some(prev), Some(now)) = (last_cpu, process_sample()) {
                cpu_samples.push(cpu_percent(&prev, &now));
                rss_max = rss_max.max(now.rss_bytes);
                last_cpu = Some(now);
            }
        }
    }
    let wall = started.elapsed();
    let drm1 = sample_drm_fdinfo(None);
    let rapl1 = sample_rapl_package();
    let gpu_video_pct = match (drm0.as_ref(), drm1.as_ref()) {
        (Some(a), Some(b)) => drm_video_engine_percent(a, b),
        _ => None,
    };
    let rapl_w = match (rapl0.as_ref(), rapl1.as_ref()) {
        (Some(a), Some(b)) => rapl_watts(a, b),
        _ => None,
    };
    let git_sha = git_sha_short();
    let s: StatsSnapshot = stats.snapshot();
    let cpu_total = match (cpu0, process_sample()) {
        (Some(a), Some(b)) => cpu_percent(&a, &b),
        _ => 0.0,
    };
    // Steady state = every sample after the first second (the encoder is starting up).
    let steady: &[f64] = if cpu_samples.len() > 2 {
        &cpu_samples[1..]
    } else {
        &cpu_samples
    };
    let cpu_steady = steady.iter().sum::<f64>() / steady.len().max(1) as f64;
    let frames = s.encoded_frames.max(1) as f64;
    let target_fps = fps as f64;
    let report = serde_like(&[
        ("benchmark_scope", "\"publisher_pipeline\"".into()),
        ("git_sha", format!("\"{git_sha}\"")),
        ("encoder", format!("\"{encoder_label}\"")),
        ("source", format!("\"{label}\"")),
        ("resolution", format!("\"{}x{}\"", args.width, args.height)),
        ("target_fps", fps.to_string()),
        ("run_seconds", format!("{:.1}", wall.as_secs_f64())),
        ("ended", format!("\"{ended}\"")),
        ("threads", eff_threads.to_string()),
        ("tiles", eff_tiles.to_string()),
        ("quantizer", quantizer.to_string()),
        ("keyframe_interval_frames", keyframe_interval.to_string()),
        ("raw_queue_capacity", raw_queue.to_string()),
        ("frames_captured", s.captured_frames.to_string()),
        ("frames_encoded", s.encoded_frames.to_string()),
        ("objects_published", s.published_objects.to_string()),
        ("capture_fps", format!("{:.2}", s.capture_fps)),
        ("encode_fps", format!("{:.2}", s.encode_fps)),
        ("output_fps", format!("{:.2}", s.output_fps)),
        (
            "fps_vs_target_pct",
            format!("{:.0}", 100.0 * s.output_fps / target_fps),
        ),
        ("encode_avg_ms", format!("{:.1}", ms(s.avg_encode))),
        ("encode_p50_ms", format!("{:.1}", ms(s.p50_encode))),
        ("encode_p95_ms", format!("{:.1}", ms(s.p95_encode))),
        ("encode_max_ms", format!("{:.1}", ms(s.max_encode))),
        ("encode_key_avg_ms", format!("{:.1}", ms(s.avg_key_encode))),
        (
            "encode_inter_avg_ms",
            format!("{:.1}", ms(s.avg_inter_encode)),
        ),
        ("frame_budget_ms", format!("{:.1}", 1000.0 / target_fps)),
        (
            "queue_wait_avg_ms",
            format!("{:.1}", ms(s.avg_capture_to_encode)),
        ),
        (
            "queue_wait_max_ms",
            format!("{:.1}", ms(s.max_capture_to_encode)),
        ),
        ("raw_queue_depth_end", s.raw_queue_depth.to_string()),
        ("dropped_source", s.source_dropped_frames.to_string()),
        ("dropped_encoder_queue", s.dropped_raw_frames.to_string()),
        ("bitrate_kbps", format!("{:.0}", s.bitrate_bps / 1000.0)),
        (
            "rolling_bitrate_kbps",
            format!("{:.0}", s.rolling_bitrate_bps / 1000.0),
        ),
        (
            "bytes_per_frame",
            format!("{:.0}", s.encoded_bytes as f64 / frames),
        ),
        ("keyframes", s.encoder_keyframes.to_string()),
        (
            "keyframe_interval_ms",
            format!("{:.0}", s.keyframe_interval_ms),
        ),
        ("avg_keyframe_bytes", format!("{:.0}", s.avg_key_bytes)),
        ("avg_interframe_bytes", format!("{:.0}", s.avg_inter_bytes)),
        (
            "time_to_first_object_ms",
            first_at
                .map(|d| format!("{:.0}", ms(d)))
                .unwrap_or("null".into()),
        ),
        (
            "first_keyframe_ms",
            s.first_keyframe
                .map(|d| format!("{:.0}", ms(d)))
                .unwrap_or("null".into()),
        ),
        ("cpu_percent_steady", format!("{cpu_steady:.0}")),
        ("cpu_percent_total", format!("{cpu_total:.0}")),
        ("cpu_cores", cpu_count().to_string()),
        (
            "gpu_video_engine_percent",
            gpu_video_pct
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "rapl_watts",
            rapl_w
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("rss_mb", format!("{:.0}", rss_max as f64 / 1_048_576.0)),
        ("objects_drained", objects.to_string()),
    ]);
    if args.json {
        println!("{report}");
    } else {
        println!(
            "media-bench: {label} {}x{} target {fps} fps for {:.1}s ({ended})",
            args.width,
            args.height,
            wall.as_secs_f64()
        );
        for line in report.trim_matches(|c| c == '{' || c == '}').split(", ") {
            println!("  {}", line.replace("\":", "\" =").replace('"', ""));
        }
    }
    Ok(())
}

/// A flat JSON object from already-formatted values (no serde dependency needed for this).
fn serde_like(fields: &[(&str, String)]) -> String {
    let body: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("\"{k}\": {v}"))
        .collect();
    format!("{{{}}}", body.join(", "))
}
