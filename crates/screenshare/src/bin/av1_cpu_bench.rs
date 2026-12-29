//! `av1-cpu-bench`: Stage 17E's CPU AV1 encoder comparison harness (measurement only).
//!
//! Both encoders are fed the *same frames*: `dump` writes the frames a real `VideoFrameSource`
//! produces to a raw I420 file, `rav1e` replays that file through the PRODUCTION
//! `Av1Source` (same `Av1Config` construction as the sharer), and `scripts/svt_bench.py` replays
//! the same file through GStreamer's `svtav1enc`. `quality` decodes either encoder's output with
//! the one repository decoder and compares it with the source frames.
//!
//! ```text
//! av1-cpu-bench dump    --source synthetic --width 1280 --height 720 --fps 15 --frames 150 --out s720.i420
//! av1-cpu-bench dump    --source file --file clip.mp4 --width 1280 --height 720 --fps 15 --frames 150 --out f720.i420
//! av1-cpu-bench rav1e   --input s720.i420 --unpaced --out s720.rav1e.frames --json
//! av1-cpu-bench rav1e   --input s720.i420 --fps 15 --seconds 30 --json          # real-time, looped
//! av1-cpu-bench quality --input s720.i420 --stream s720.rav1e.frames
//! ```
//!
//! Stream files (`*.frames`) are `[key u8][len u32 LE][payload]` per encoded frame, the same for
//! both encoders. Nothing here tunes the production encoder or changes what it produces.

use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use holochain_moq_codec_av1::{
    cpu_count, cpu_percent,
    dav1d_dl::NativeDav1dDecoder,
    drm_render_engine_percent, drm_video_engine_percent,
    hw::{
        probe_hardware_capabilities,
        vaapi_decode::{VaapiAv1Decoder, VaapiOutputMode},
        vaapi_h264_encode::{
            verify_h264_vaapi_device, AnnexBAuSplitter, H264Profile, H264RateControl,
            VaapiH264Config, VaapiH264Encoder,
        },
        DecoderBackendKind, RequestedDecoder,
    },
    process_sample, process_sample_pid, rapl_watts, sample_drm_fdinfo, sample_rapl_package,
    svt::{SvtConfig, SvtEncoder, SvtLibrary},
    validate_access_unit, Av1Config, Av1Source, DecodedFrame, DecodedI420Frame, Decoder,
    EncoderKind, QueuePolicy,
};
use holochain_moq_realtime::{KeyframeRequests, MediaObjectSource, PublisherStage};
use holochain_moq_video::{
    RawVideoFrame, SyntheticVideoFrameSource, VideoFrameSource, VideoSourceError,
};
use holochain_moq_video_file::{FileVideoConfig, FileVideoSource};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const MAGIC: &[u8; 4] = b"I420";

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum, Debug)]
enum Src {
    Synthetic,
    File,
    /// Controlled static desktop: fixed UI grid with a small moving cursor/clock region.
    StaticDesktop,
    /// Controlled scrolling text: sharp high-contrast horizontal text bands scrolling upward.
    ScrollingText,
    /// Controlled moving content: moving geometric regions over a textured gradient.
    MovingContent,
}

/// Which encoder the production `Av1Source` runs (Stage 17G).
#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
enum EncoderChoice {
    Rav1e,
    Svt,
}

/// The Stage 17G knobs: encoder, SVT pictures in flight, and a periodic subscriber keyframe request.
#[derive(Clone, Copy, Debug)]
struct Pipe {
    encoder: EncoderChoice,
    in_flight: usize,
    lp: u32,
    keyint: Option<u64>,
    request_keys_every: Option<u64>,
}

/// H.264 profile choices for `hw-encode-bench`.
#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
enum H264ProfileChoice {
    Baseline,
    Main,
    High,
}

impl From<H264ProfileChoice> for H264Profile {
    fn from(p: H264ProfileChoice) -> Self {
        match p {
            H264ProfileChoice::Baseline => H264Profile::ConstrainedBaseline,
            H264ProfileChoice::Main => H264Profile::Main,
            H264ProfileChoice::High => H264Profile::High,
        }
    }
}

/// Rate control choices for `hw-encode-bench`.
#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
enum H264RcChoice {
    Cbr,
    Vbr,
}

impl From<H264RcChoice> for H264RateControl {
    fn from(rc: H264RcChoice) -> Self {
        match rc {
            H264RcChoice::Cbr => H264RateControl::Cbr,
            H264RcChoice::Vbr => H264RateControl::Vbr,
        }
    }
}

/// Pipeline tier for `hw-encode-bench` (to isolate Tier 1 CPU upload overhead).
#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
enum HwEncodeTier {
    /// Tier 1: raw I420 frames piped from CPU -> format=nv12,hwupload -> h264_vaapi.
    CpuUpload,
    /// Synthetic GPU-upload isolation: ffmpeg lavfi testsrc2 generated in-process -> h264_vaapi.
    GpuSynthetic,
}

/// Decoder choices for `decode-bench`.
#[derive(Clone, Copy, ValueEnum, Debug, PartialEq, Eq)]
enum DecoderChoice {
    Rav1d,
    Dav1d,
    Vaapi,
    Auto,
}

impl From<DecoderChoice> for RequestedDecoder {
    fn from(c: DecoderChoice) -> Self {
        match c {
            DecoderChoice::Rav1d => RequestedDecoder::Rav1d,
            DecoderChoice::Dav1d => RequestedDecoder::NativeDav1d,
            DecoderChoice::Vaapi => RequestedDecoder::IntelVaApi,
            DecoderChoice::Auto => RequestedDecoder::Auto,
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Probe hardware video encode/decode backends and software fallbacks on this host.
    HwProbe {
        /// Print a single JSON object instead of the human-readable summary.
        #[arg(long)]
        json: bool,
    },
    /// Decoder-only benchmark comparing rav1d, native libdav1d, and Intel VA-API on the exact
    /// same `*.frames` bitstream.
    DecodeBench {
        #[arg(long)]
        stream: PathBuf,
        /// Optional raw I420 dump produced by `av1-cpu-bench dump` for source PSNR.
        #[arg(long)]
        reference: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = DecoderChoice::Rav1d)]
        decoder: DecoderChoice,
        /// Decoder thread count (used by native `libdav1d`; `rav1d` stays 1 for low-delay safety).
        #[arg(long, default_value_t = 1)]
        threads: i32,
        /// Optional frame-rate pacing for sustained decode runs (ignored with `--unpaced`).
        #[arg(long)]
        fps: Option<u32>,
        /// Duration for paced sustained runs, looping the stream.
        #[arg(long)]
        seconds: Option<u64>,
        /// Decode every access unit in the stream as fast as possible (no pacing).
        #[arg(long)]
        unpaced: bool,
        /// VA-API only: keep decoded surfaces on GPU without downloading luma bytes to CPU.
        #[arg(long)]
        no_readback: bool,
        /// Decode and verify full planar I420 (Y, U, V) instead of luma-only.
        #[arg(long)]
        full_color: bool,
        /// Also decode the same stream with `rav1d` and report exact pixel difference & PSNR.
        #[arg(long)]
        compare_rav1d: bool,
        /// Print one JSON object instead of the human-readable table.
        #[arg(long)]
        json: bool,
    },
    /// Write the frames a real source produces to a raw I420 file.
    Dump {
        #[arg(long, value_enum, default_value_t = Src::Synthetic)]
        source: Src,
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long, default_value_t = 1280)]
        width: u32,
        #[arg(long, default_value_t = 720)]
        height: u32,
        #[arg(long, default_value_t = 15)]
        fps: u32,
        #[arg(long, default_value_t = 150)]
        frames: u64,
        #[arg(long)]
        out: PathBuf,
    },
    /// Encode a dump with the production rav1e path.
    Rav1e {
        #[arg(long)]
        input: PathBuf,
        /// Override the dump's frame rate (the encoder time base and the pacing).
        #[arg(long)]
        fps: Option<u32>,
        /// No pacing, lossless queue: the encoder's raw capacity over exactly the dump's frames.
        #[arg(long)]
        unpaced: bool,
        /// Paced only: run this long, looping the dump.
        #[arg(long, default_value_t = 30)]
        seconds: u64,
        /// EXPERIMENT (default: the production value).
        #[arg(long)]
        quantizer: Option<usize>,
        /// EXPERIMENT: optional target bitrate in kbps (enables CBR for rav1e/svt).
        #[arg(long)]
        bitrate_kbps: Option<u32>,
        /// EXPERIMENT (default: the production value).
        #[arg(long)]
        threads: Option<usize>,
        /// EXPERIMENT (default: the production value).
        #[arg(long)]
        tiles: Option<usize>,
        /// Which encoder the production `Av1Source` runs. rav1e is the production default.
        #[arg(long, value_enum, default_value_t = EncoderChoice::Rav1e)]
        encoder: EncoderChoice,
        /// SVT-AV1 only: pictures allowed in flight (1 = Stage 17F's one-at-a-time).
        #[arg(long, default_value_t = 1)]
        in_flight: usize,
        /// SVT-AV1 only, EXPERIMENT: `level_of_parallelism` (0 = the library chooses).
        #[arg(long, default_value_t = 0)]
        lp: u32,
        /// EXPERIMENT: periodic keyframe interval in frames (default: the production 5). A large
        /// value leaves subscriber requests as the only source of keyframes after the first.
        #[arg(long)]
        keyint: Option<u64>,
        /// Have a simulated subscriber request a keyframe every N encoded frames (through the same
        /// `KeyframeRequests` hub the live path uses) and report request -> keyframe latency.
        #[arg(long)]
        request_keys_every: Option<u64>,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Stage 17F probe: the in-process SVT-AV1 library wrapper (`codec_av1::svt`), frame by frame.
    Svt {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        fps: Option<u32>,
        /// Real-time pacing for `--seconds`, looping the dump (default: every frame once, as fast
        /// as the encoder goes).
        #[arg(long)]
        paced: bool,
        #[arg(long, default_value_t = 30)]
        seconds: u64,
        #[arg(long, default_value_t = 10)]
        preset: i8,
        #[arg(long, default_value_t = 35)]
        crf: u32,
        /// Optional CBR target bitrate in kbps (`None` keeps CRF mode).
        #[arg(long)]
        bitrate_kbps: Option<u32>,
        /// `level_of_parallelism` (0 = the library chooses).
        #[arg(long, default_value_t = 0)]
        lp: u32,
        /// Force a keyframe at frame 0 and every N frames, the way the rav1e worker does (the
        /// library never starts one itself).
        #[arg(long, default_value_t = 5)]
        keyint: u64,
        /// Let the LIBRARY schedule an IDR every N frames instead of forcing them.
        #[arg(long)]
        intra_period: Option<u32>,
        /// Extra keyframes forced at these frame indices (comma separated).
        #[arg(long, value_delimiter = ',')]
        force_at: Vec<u64>,
        #[arg(long)]
        frames: Option<u64>,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Decode an encoder's stream and compare it with the source frames.
    Quality {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        stream: PathBuf,
        /// Also write the source and decoded luma of this frame as binary PGM files (for visual
        /// inspection).
        #[arg(long)]
        dump_frame: Option<usize>,
        #[arg(long)]
        dump_dir: Option<PathBuf>,
    },
    /// Offline Intel/AMD VA-API H.264 hardware encode benchmark (independent of MediaObject wire).
    HwEncodeBench {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value_t = 2500)]
        bitrate_kbps: u32,
        #[arg(long)]
        fps: Option<u32>,
        #[arg(long)]
        seconds: Option<u64>,
        #[arg(long)]
        unpaced: bool,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        low_power: bool,
        #[arg(long, value_enum, default_value_t = H264ProfileChoice::Main)]
        profile: H264ProfileChoice,
        #[arg(long, value_enum, default_value_t = H264RcChoice::Cbr)]
        rc_mode: H264RcChoice,
        #[arg(long)]
        keyint: Option<u32>,
        #[arg(long, value_enum, default_value_t = HwEncodeTier::CpuUpload)]
        pipeline_tier: HwEncodeTier,
        #[arg(long)]
        out: Option<PathBuf>,
        /// Decode output H.264 offline via ffmpeg to measure Y/U/V PSNR and Y SSIM vs `--input`.
        #[arg(long)]
        measure_quality: bool,
        #[arg(long)]
        json: bool,
    },
    /// Offline benchmark driver for a newer SVT-AV1 `SvtAv1EncApp` binary (e.g. v4.3.0 --rtc).
    Svt4Bench {
        /// Path to `SvtAv1EncApp` executable (its directory is added to `LD_LIBRARY_PATH`).
        #[arg(long)]
        svt_app: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value_t = 10)]
        preset: i8,
        #[arg(long)]
        bitrate_kbps: Option<u32>,
        #[arg(long)]
        crf: Option<u32>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        rtc: bool,
        #[arg(long)]
        scm: Option<u8>,
        #[arg(long, default_value_t = 0)]
        lp: u32,
        #[arg(long)]
        fps: Option<u32>,
        #[arg(long)]
        seconds: Option<u64>,
        #[arg(long)]
        unpaced: bool,
        #[arg(long)]
        keyint: Option<u32>,
        /// Optional output `*.frames` stream file in standard `[key u8][len u32 LE][payload]` format.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Decode output with `rav1d` `decode_i420` to verify contract + Y/U/V PSNR and Y SSIM.
        #[arg(long)]
        measure_quality: bool,
        #[arg(long)]
        json: bool,
    },
}

// ---------------------------------------------------------------------------------------------
// raw I420 dump
// ---------------------------------------------------------------------------------------------

struct Dump {
    w: usize,
    h: usize,
    fps: u32,
    frames: Vec<u8>,
    n: u64,
}

impl Dump {
    fn frame_len(&self) -> usize {
        self.w * self.h * 3 / 2
    }
    fn read(path: &Path) -> Result<Self> {
        let d = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        ensure!(
            d.len() >= 16 && &d[..4] == MAGIC,
            "not an av1-cpu-bench dump"
        );
        let w = u32::from_le_bytes(d[4..8].try_into().unwrap()) as usize;
        let h = u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
        let fps = u32::from_le_bytes(d[12..16].try_into().unwrap());
        let body = d[16..].to_vec();
        let fl = w * h * 3 / 2;
        ensure!(
            fl > 0 && body.len() % fl == 0,
            "dump is not a whole number of frames"
        );
        Ok(Self {
            w,
            h,
            fps,
            n: (body.len() / fl) as u64,
            frames: body,
        })
    }
    fn frame(&self, i: u64) -> &[u8] {
        let fl = self.frame_len();
        let k = (i % self.n) as usize * fl;
        &self.frames[k..k + fl]
    }
}

struct ControlledPatternSource {
    kind: Src,
    width: usize,
    height: usize,
    fps: u32,
    next: u64,
}

#[async_trait::async_trait]
impl VideoFrameSource for ControlledPatternSource {
    async fn next_frame(&mut self) -> Result<Option<RawVideoFrame>, VideoSourceError> {
        let n = self.next;
        self.next += 1;
        let (w, h) = (self.width, self.height);
        let mut y = vec![24u8; w * h];
        let mut u = vec![128u8; (w / 2) * (h / 2)];
        let mut v = vec![128u8; (w / 2) * (h / 2)];

        match self.kind {
            Src::StaticDesktop => {
                // Static dark desktop with top bar, sidebar, and code lines; only a 48x24
                // clock/cursor region updates each frame.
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
                // Small animated cursor/clock badge in top-right.
                let cx = w.saturating_sub(80) + ((n as usize * 3) % 32);
                let cy = 6;
                for row in cy..(cy + 18).min(h) {
                    for col in cx..(cx + 28).min(w) {
                        y[row * w + col] = 230;
                    }
                }
            }
            Src::ScrollingText => {
                // Sharp high-contrast text-like bands scrolling upward by 4 px/frame.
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
            Src::MovingContent => {
                // Moving high-motion blocks + drifting gradient + chroma motion.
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
            capture_timestamp_ms: n * 1000 / self.fps as u64,
            y,
            u,
            v,
        }))
    }
}

async fn dump(
    source: Src,
    file: Option<PathBuf>,
    width: u32,
    height: u32,
    fps: u32,
    frames: u64,
    out: PathBuf,
) -> Result<()> {
    let mut src: Box<dyn VideoFrameSource> = match source {
        Src::Synthetic => Box::new(SyntheticVideoFrameSource::new(
            width as usize,
            height as usize,
            fps,
            u64::MAX,
        )),
        Src::File => {
            let path = file.context("--source file needs --file")?;
            let mut fc = FileVideoConfig::new(&path);
            fc.max_width = width;
            fc.max_height = height;
            fc.max_fps = fps;
            Box::new(FileVideoSource::open(&fc)?)
        }
        kind @ (Src::StaticDesktop | Src::ScrollingText | Src::MovingContent) => {
            Box::new(ControlledPatternSource {
                kind,
                width: width as usize,
                height: height as usize,
                fps,
                next: 0,
            })
        }
    };
    let mut body: Vec<u8> = vec![];
    let (mut w, mut h, mut n) = (0usize, 0usize, 0u64);
    while n < frames {
        let Some(f) = src.next_frame().await? else {
            break;
        };
        if n == 0 {
            (w, h) = (f.width, f.height);
        }
        ensure!(
            (f.width, f.height) == (w, h),
            "the source changed size mid-stream"
        );
        body.extend_from_slice(&f.y);
        body.extend_from_slice(&f.u);
        body.extend_from_slice(&f.v);
        n += 1;
    }
    ensure!(n > 0, "the source produced no frames");
    let mut o = std::fs::File::create(&out)?;
    o.write_all(MAGIC)?;
    for v in [w as u32, h as u32, fps] {
        o.write_all(&v.to_le_bytes())?;
    }
    o.write_all(&body)?;
    println!(
        "{{\"dump\": \"{}\", \"width\": {w}, \"height\": {h}, \"fps\": {fps}, \"frames\": {n}}}",
        out.display()
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// replay source: the dump as a `VideoFrameSource`
// ---------------------------------------------------------------------------------------------

struct Replay {
    dump: Arc<Dump>,
    idx: u64,
    /// `None`: every frame exactly once. `Some(n)`: stop after `n` frames (looping the dump).
    limit: Option<u64>,
    pace: Option<Duration>,
    next: Option<tokio::time::Instant>,
    fps: u32,
}

#[async_trait::async_trait]
impl VideoFrameSource for Replay {
    async fn next_frame(&mut self) -> Result<Option<RawVideoFrame>, VideoSourceError> {
        let end = self.limit.unwrap_or(self.dump.n);
        if self.idx >= end {
            return Ok(None);
        }
        if let Some(p) = self.pace {
            let at = *self.next.get_or_insert_with(tokio::time::Instant::now);
            tokio::time::sleep_until(at).await;
            self.next = Some(at + p);
        }
        let d = &self.dump;
        let raw = d.frame(self.idx);
        let (ys, cs) = (d.w * d.h, d.w * d.h / 4);
        let f = RawVideoFrame {
            width: d.w,
            height: d.h,
            sequence: self.idx,
            capture_timestamp_ms: self.idx * 1000 / self.fps as u64,
            y: raw[..ys].to_vec(),
            u: raw[ys..ys + cs].to_vec(),
            v: raw[ys + cs..].to_vec(),
        };
        self.idx += 1;
        Ok(Some(f))
    }
}

// ---------------------------------------------------------------------------------------------
// rav1e (the production path)
// ---------------------------------------------------------------------------------------------

fn ms(us: f64) -> f64 {
    us / 1000.0
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn stat(mut v: Vec<f64>) -> (f64, f64, f64, f64) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = v.iter().sum::<f64>() / v.len().max(1) as f64;
    (
        avg,
        pct(&v, 0.5),
        pct(&v, 0.95),
        v.last().copied().unwrap_or(f64::NAN),
    )
}

#[allow(clippy::too_many_arguments)]
/// `[avg, p50, p95, p99, max]` of a set of millisecond samples.
fn dist(mut v: Vec<f64>) -> String {
    if v.is_empty() {
        return "null".into();
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = v.iter().sum::<f64>() / v.len() as f64;
    format!(
        "[{avg:.1}, {:.1}, {:.1}, {:.1}, {:.1}]",
        pct(&v, 0.5),
        pct(&v, 0.95),
        pct(&v, 0.99),
        v.last().unwrap()
    )
}

async fn rav1e(
    input: PathBuf,
    fps: Option<u32>,
    unpaced: bool,
    seconds: u64,
    quantizer: Option<usize>,
    bitrate_kbps: Option<u32>,
    threads: Option<usize>,
    tiles: Option<usize>,
    pipe: Pipe,
    out: Option<PathBuf>,
    json: bool,
) -> Result<()> {
    let dump = Arc::new(Dump::read(&input)?);
    let fps = fps.unwrap_or(dump.fps);
    let defaults = Av1Config::default();
    let cfg = Av1Config {
        fps,
        quantizer: quantizer.unwrap_or(defaults.quantizer),
        bitrate_kbps,
        threads: threads.unwrap_or(defaults.threads),
        tiles: tiles.unwrap_or(defaults.tiles),
        keyframe_interval: pipe.keyint.unwrap_or(defaults.keyframe_interval),
        // Explicit, not from the environment: this harness compares the two encoders.
        encoder: match pipe.encoder {
            EncoderChoice::Rav1e => EncoderKind::Rav1e,
            EncoderChoice::Svt => match EncoderKind::svt().with_in_flight(pipe.in_flight) {
                EncoderKind::SvtAv1 {
                    preset,
                    crf,
                    in_flight,
                    ..
                } => EncoderKind::SvtAv1 {
                    preset,
                    crf,
                    level_of_parallelism: pipe.lp,
                    in_flight,
                },
                other => other,
            },
        },
        ..defaults
    };
    let (q, kf, thr, til) = (cfg.quantizer, cfg.keyframe_interval, cfg.threads, cfg.tiles);
    let (source, policy) = if unpaced {
        (
            Replay {
                dump: dump.clone(),
                idx: 0,
                limit: None,
                pace: None,
                next: None,
                fps,
            },
            QueuePolicy::Lossless,
        )
    } else {
        (
            Replay {
                dump: dump.clone(),
                idx: 0,
                limit: Some(u64::MAX),
                pace: Some(Duration::from_micros(1_000_000 / fps as u64)),
                next: None,
                fps,
            },
            QueuePolicy::DropOldest,
        )
    };
    let hub = pipe
        .request_keys_every
        .map(|_| KeyframeRequests::new(Duration::ZERO, Duration::ZERO));
    let mut av1 = Av1Source::from_video_source(cfg, Box::new(source), policy)?;
    if let Some(h) = &hub {
        av1 = av1.with_keyframe_requests(h.clone());
    }
    let stats = av1.stats();

    let started = Instant::now();
    let cpu0 = process_sample();
    let (mut cpu_samples, mut rss_max, mut last_cpu) = (vec![], 0u64, cpu0);
    let mut next_sample = started + Duration::from_secs(1);
    let deadline = started + Duration::from_secs(seconds);
    // Per-object timings, merged from the encoder's bounded ring as the run proceeds.
    let mut timings: BTreeMap<u64, holochain_moq_codec_av1::ObjectTiming> = BTreeMap::new();
    let mut next_merge = started + Duration::from_millis(500);
    let mut stream: Vec<(bool, Vec<u8>)> = vec![];
    let mut ended = "duration reached";
    let mut objects = 0u64;
    loop {
        if !unpaced && Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(200), av1.next_object()).await {
            Ok(Ok(Some(o))) => {
                objects += 1;
                if let (Some(h), Some(n)) = (&hub, pipe.request_keys_every) {
                    if o.sequence > 0 && o.sequence % n == 0 {
                        h.request();
                    }
                }
                if out.is_some() {
                    stream.push((o.random_access, o.payload.to_vec()));
                }
            }
            Ok(Ok(None)) => {
                ended = "the source ended";
                break;
            }
            Ok(Err(e)) => bail!("the pipeline failed: {e:#}"),
            Err(_) => {}
        }
        let now = Instant::now();
        if now >= next_merge {
            next_merge += Duration::from_millis(500);
            for t in stats.timings() {
                timings.insert(t.media_ts_ms, t);
            }
        }
        if now >= next_sample {
            next_sample += Duration::from_secs(1);
            if let (Some(prev), Some(cur)) = (last_cpu, process_sample()) {
                cpu_samples.push(cpu_percent(&prev, &cur));
                rss_max = rss_max.max(cur.rss_bytes);
                last_cpu = Some(cur);
            }
        }
    }
    let wall = started.elapsed();
    for t in stats.timings() {
        timings.insert(t.media_ts_ms, t);
    }
    let s = stats.snapshot();
    let cpu_total = match (cpu0, process_sample()) {
        (Some(a), Some(b)) => cpu_percent(&a, &b),
        _ => 0.0,
    };
    let steady: &[f64] = if cpu_samples.len() > 2 {
        &cpu_samples[1..]
    } else {
        &cpu_samples
    };
    let cpu_steady = steady.iter().sum::<f64>() / steady.len().max(1) as f64;

    // Latencies from the per-object stage timestamps: queue wait, encoder entry -> packet out,
    // and source-frame arrival -> packet out.
    let t: Vec<_> = timings.values().collect();
    let enc: Vec<f64> = t
        .iter()
        .map(|x| ms(x.encode_done_unix_us.saturating_sub(x.encode_start_unix_us) as f64))
        .collect();
    let wait: Vec<f64> = t
        .iter()
        .map(|x| ms(x.encode_start_unix_us.saturating_sub(x.captured_unix_us) as f64))
        .collect();
    let e2e: Vec<f64> = t
        .iter()
        .map(|x| ms(x.encode_done_unix_us.saturating_sub(x.captured_unix_us) as f64))
        .collect();
    let (ea, e50, e95, emax) = stat(enc);
    let (wa, _, _, wmax) = stat(wait);
    let (_, p50, p95, pmax) = stat(e2e.clone());
    let third = e2e.len() / 3;
    let head = e2e[..third.max(1)].iter().sum::<f64>() / third.max(1) as f64;
    let tail = e2e[e2e.len() - third.max(1)..].iter().sum::<f64>() / third.max(1) as f64;
    let first_key_ms = t
        .iter()
        .find(|x| x.key)
        .map(|x| ms(x.encode_done_unix_us.saturating_sub(x.encode_start_unix_us) as f64));
    let frames = s.encoded_frames.max(1) as f64;

    let mut f: Vec<(&str, String)> = vec![
        (
            "encoder",
            match pipe.encoder {
                EncoderChoice::Rav1e => "\"rav1e (production Av1Source)\"".to_string(),
                EncoderChoice::Svt => {
                    format!(
                        "\"SVT-AV1 (production Av1Source), {} in flight\"",
                        pipe.in_flight
                    )
                }
            },
        ),
        (
            "input",
            format!("\"{}\"", input.file_name().unwrap().to_string_lossy()),
        ),
        ("resolution", format!("\"{}x{}\"", dump.w, dump.h)),
        (
            "mode",
            format!("\"{}\"", if unpaced { "unpaced" } else { "paced" }),
        ),
        ("target_fps", fps.to_string()),
        ("run_seconds", format!("{:.1}", wall.as_secs_f64())),
        ("ended", format!("\"{ended}\"")),
        ("quantizer", q.to_string()),
        ("threads", thr.to_string()),
        ("tiles", til.to_string()),
        ("keyframe_interval_frames", kf.to_string()),
        ("frames_from_source", s.captured_frames.to_string()),
        ("frames_encoded", s.encoded_frames.to_string()),
        ("objects_out", objects.to_string()),
        ("dropped_encoder_queue", s.dropped_raw_frames.to_string()),
        ("dropped_source", s.source_dropped_frames.to_string()),
        ("raw_queue_depth_end", s.raw_queue_depth.to_string()),
        ("encode_fps", format!("{:.2}", s.encode_fps)),
        ("output_fps", format!("{:.2}", s.output_fps)),
        ("enc_latency_avg_ms", format!("{ea:.1}")),
        ("enc_latency_p50_ms", format!("{e50:.1}")),
        ("enc_latency_p95_ms", format!("{e95:.1}")),
        ("enc_latency_max_ms", format!("{emax:.1}")),
        ("queue_wait_avg_ms", format!("{wa:.1}")),
        ("queue_wait_max_ms", format!("{wmax:.1}")),
        ("e2e_p50_ms", format!("{p50:.1}")),
        ("e2e_p95_ms", format!("{p95:.1}")),
        ("e2e_max_ms", format!("{pmax:.1}")),
        ("e2e_first_third_avg_ms", format!("{head:.1}")),
        ("e2e_last_third_avg_ms", format!("{tail:.1}")),
        (
            "first_keyframe_latency_ms",
            first_key_ms
                .map(|v| format!("{v:.1}"))
                .unwrap_or("null".into()),
        ),
        (
            "worker_call_avg_ms_17a",
            format!("{:.1}", s.avg_encode.as_secs_f64() * 1000.0),
        ),
        (
            "worker_call_p95_ms_17a",
            format!("{:.1}", s.p95_encode.as_secs_f64() * 1000.0),
        ),
        ("total_bytes", s.encoded_bytes.to_string()),
        ("bitrate_kbps", format!("{:.0}", s.bitrate_bps / 1000.0)),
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
        ("cpu_percent_steady", format!("{cpu_steady:.0}")),
        ("cpu_percent_total", format!("{cpu_total:.0}")),
        ("cpu_cores", cpu_count().to_string()),
        ("rss_mb", format!("{:.0}", rss_max as f64 / 1_048_576.0)),
    ];

    // ---- Stage 17G: pipelining, keyframes, queues ----
    let enc_of = |x: &&holochain_moq_codec_av1::ObjectTiming| {
        ms(x.encode_done_unix_us.saturating_sub(x.encode_start_unix_us) as f64)
    };
    let e2e_of = |x: &&holochain_moq_codec_av1::ObjectTiming| {
        ms(x.encode_done_unix_us.saturating_sub(x.captured_unix_us) as f64)
    };
    let pick = |key: bool,
                g: &dyn Fn(&&holochain_moq_codec_av1::ObjectTiming) -> f64|
     -> Vec<f64> { t.iter().filter(|x| x.key == key).map(g).collect() };
    // Request -> keyframe: each RequestReceived paired with the next KeyframeEncoded.
    let mut req_to_key: Vec<f64> = vec![];
    if let Some(h) = &hub {
        let mut open: Option<Instant> = None;
        for (stage, at, _) in h.timeline() {
            match stage {
                PublisherStage::RequestReceived => {
                    open.get_or_insert(at);
                }
                PublisherStage::KeyframeEncoded => {
                    if let Some(r) = open.take() {
                        req_to_key.push(at.saturating_duration_since(r).as_secs_f64() * 1000.0);
                    }
                }
                _ => {}
            }
        }
        let hs = h.stats();
        f.push(("kf_requests_received", hs.received.to_string()));
        f.push(("kf_requests_forced", hs.forced.to_string()));
        f.push(("kf_requests_coalesced", hs.coalesced.to_string()));
        f.push((
            "kf_request_to_encoded_avg_p50_p95_p99_max_ms",
            dist(req_to_key),
        ));
    }
    let dump_mb = dump.frames.len() as f64 / 1_048_576.0;
    f.push(("input_fps", format!("{:.2}", s.capture_fps)));
    f.push((
        "dropped_input_total",
        (s.dropped_raw_frames + s.source_dropped_frames).to_string(),
    ));
    f.push(("in_flight_max", s.in_flight_max.to_string()));
    f.push(("in_flight_avg", format!("{:.2}", s.in_flight_avg)));
    f.push(("output_ready_max", s.output_ready_max.to_string()));
    f.push(("raw_queue_capacity", s.raw_queue_capacity.to_string()));
    f.push((
        "submit_wait_avg_max_ms",
        format!(
            "[{:.1}, {:.1}]",
            s.submit_wait_avg.as_secs_f64() * 1000.0,
            s.submit_wait_max.as_secs_f64() * 1000.0
        ),
    ));
    f.push(("submits_that_waited", s.submits_that_waited.to_string()));
    f.push((
        "enc_lat_key_avg_p50_p95_p99_max_ms",
        dist(pick(true, &enc_of)),
    ));
    f.push((
        "enc_lat_inter_avg_p50_p95_p99_max_ms",
        dist(pick(false, &enc_of)),
    ));
    f.push((
        "e2e_lat_key_avg_p50_p95_p99_max_ms",
        dist(pick(true, &e2e_of)),
    ));
    f.push((
        "e2e_lat_inter_avg_p50_p95_p99_max_ms",
        dist(pick(false, &e2e_of)),
    ));
    f.push((
        "e2e_lat_all_avg_p50_p95_p99_max_ms",
        dist(t.iter().map(e2e_of).collect()),
    ));
    f.push(("dump_in_ram_mb", format!("{dump_mb:.0}")));
    f.push((
        "rss_excl_dump_mb",
        format!("{:.0}", rss_max as f64 / 1_048_576.0 - dump_mb),
    ));

    if let Some(o) = out {
        write_stream(&o, &stream)?;
        f.push(("stream_file", format!("\"{}\"", o.display())));
    }
    let body: Vec<String> = f.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect();
    let report = format!("{{{}}}", body.join(", "));
    if json {
        println!("{report}");
    } else {
        for (k, v) in &f {
            println!("  {k} = {}", v.replace('"', ""));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// svt: the Stage 17F library probe
// ---------------------------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn svt_probe(
    input: PathBuf,
    fps: Option<u32>,
    paced: bool,
    seconds: u64,
    preset: i8,
    crf: u32,
    bitrate_kbps: Option<u32>,
    lp: u32,
    keyint: u64,
    intra_period: Option<u32>,
    force_at: Vec<u64>,
    frames_limit: Option<u64>,
    out: Option<PathBuf>,
    json: bool,
) -> Result<()> {
    let dump = Dump::read(&input)?;
    let fps = fps.unwrap_or(dump.fps);
    let lib = SvtLibrary::load()?;
    let mut cfg = SvtConfig::new(dump.w, dump.h, fps);
    cfg.preset = preset;
    cfg.crf = crf;
    cfg.target_bitrate_kbps = bitrate_kbps;
    cfg.level_of_parallelism = lp;
    cfg.intra_period = intra_period;
    let mut enc = SvtEncoder::new(&lib, &cfg)?;

    let total = if paced {
        u64::MAX
    } else {
        frames_limit.unwrap_or(dump.n).min(dump.n)
    };
    let period = Duration::from_micros(1_000_000 / fps as u64);
    let (ys, cs) = (dump.w * dump.h, dump.w * dump.h / 4);
    let started = Instant::now();
    let cpu0 = process_sample();
    let (mut cpu_samples, mut rss_max, mut last_cpu) = (vec![], 0u64, cpu0);
    let mut next_sample = started + Duration::from_secs(1);
    // (frame, key requested, key reported, latency ms, bytes)
    let mut rec: Vec<(u64, bool, bool, f64, usize)> = vec![];
    let mut stream: Vec<(bool, Vec<u8>)> = vec![];
    let (mut since_key, mut mismatches) = (0u64, 0u64);
    let mut i = 0u64;
    while i < total {
        if paced {
            if started.elapsed() >= Duration::from_secs(seconds) {
                break;
            }
            let due = started + period * i as u32;
            if let Some(w) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(w);
            }
        }
        let raw = dump.frame(i);
        let f = RawVideoFrame {
            width: dump.w,
            height: dump.h,
            sequence: i,
            capture_timestamp_ms: i * 1000 / fps as u64,
            y: raw[..ys].to_vec(),
            u: raw[ys..ys + cs].to_vec(),
            v: raw[ys + cs..].to_vec(),
        };
        // The rav1e worker's policy: periodic every `keyint` frames (counted from the last
        // keyframe, forced or not), and whatever else was requested.
        let periodic = intra_period.is_none() && (i == 0 || since_key >= keyint);
        let key = periodic || force_at.contains(&i) || (i == 0);
        since_key = if key { 1 } else { since_key + 1 };
        let t0 = Instant::now();
        let p = enc
            .encode(&f, i as i64, key)
            .with_context(|| format!("frame {i}"))?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        // With library-scheduled keyframes "requested" is what the schedule implies.
        let expect = key || intra_period.is_some_and(|n| i % n as u64 == 0);
        if expect != p.key {
            mismatches += 1;
        }
        rec.push((i, expect, p.key, ms, p.data.len()));
        if out.is_some() {
            stream.push((p.key, p.data));
        }
        i += 1;
        let now = Instant::now();
        if now >= next_sample {
            next_sample += Duration::from_secs(1);
            if let (Some(prev), Some(cur)) = (last_cpu, process_sample()) {
                cpu_samples.push(cpu_percent(&prev, &cur));
                rss_max = rss_max.max(cur.rss_bytes);
                last_cpu = Some(cur);
            }
        }
    }
    let tail = enc.finish()?;
    let wall = started.elapsed();
    let cpu_total = match (cpu0, process_sample()) {
        (Some(a), Some(b)) => cpu_percent(&a, &b),
        _ => 0.0,
    };
    if let Some(s) = process_sample() {
        rss_max = rss_max.max(s.rss_bytes);
    }
    let steady: &[f64] = if cpu_samples.len() > 2 {
        &cpu_samples[1..]
    } else {
        &cpu_samples
    };
    let cpu_steady = steady.iter().sum::<f64>() / steady.len().max(1) as f64;

    let all: Vec<f64> = rec.iter().map(|r| r.3).collect();
    let keys: Vec<f64> = rec.iter().filter(|r| r.2).map(|r| r.3).collect();
    let inter: Vec<f64> = rec.iter().filter(|r| !r.2).map(|r| r.3).collect();
    let (aa, a50, a95, amax) = stat(all);
    let (ka, k50, k95, kmax) = stat(keys.clone());
    let (ia, i50, i95, imax) = stat(inter.clone());
    let total_bytes: usize = rec.iter().map(|r| r.4).sum();
    let key_bytes: usize = rec.iter().filter(|r| r.2).map(|r| r.4).sum();
    let media_s = rec.len() as f64 / fps as f64;
    let key_idx: Vec<u64> = rec.iter().filter(|r| r.2).map(|r| r.0).collect();
    let mut gaps: Vec<u64> = key_idx.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort();
    gaps.dedup();
    let n = rec.len().max(1) as f64;
    let mut f: Vec<(&str, String)> = vec![
        (
            "encoder",
            format!(
                "\"SVT-AV1 {} via codec_av1::svt (library API)\"",
                lib.version()
            ),
        ),
        (
            "input",
            format!("\"{}\"", input.file_name().unwrap().to_string_lossy()),
        ),
        ("resolution", format!("\"{}x{}\"", dump.w, dump.h)),
        (
            "mode",
            format!("\"{}\"", if paced { "paced" } else { "unpaced" }),
        ),
        ("target_fps", fps.to_string()),
        ("preset", preset.to_string()),
        ("crf", crf.to_string()),
        (
            "target_bitrate_kbps",
            bitrate_kbps
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "level_of_parallelism",
            if lp == 0 {
                "\"auto\"".into()
            } else {
                lp.to_string()
            },
        ),
        (
            "keyframe_policy",
            if let Some(n) = intra_period {
                format!("\"library IDR every {n}\"")
            } else {
                format!("\"forced every {keyint} + at {force_at:?}\"")
            },
        ),
        ("run_seconds", format!("{:.1}", wall.as_secs_f64())),
        ("frames_encoded", rec.len().to_string()),
        ("tail_packets_at_flush", tail.len().to_string()),
        ("encode_fps", format!("{:.1}", n / wall.as_secs_f64())),
        (
            "lat_all_avg_p50_p95_max_ms",
            format!("[{aa:.1}, {a50:.1}, {a95:.1}, {amax:.1}]"),
        ),
        (
            "lat_inter_avg_p50_p95_max_ms",
            format!("[{ia:.1}, {i50:.1}, {i95:.1}, {imax:.1}]"),
        ),
        (
            "lat_key_avg_p50_p95_max_ms",
            format!("[{ka:.1}, {k50:.1}, {k95:.1}, {kmax:.1}]"),
        ),
        (
            "first_keyframe_latency_ms",
            format!("{:.1}", rec.first().map(|r| r.3).unwrap_or(f64::NAN)),
        ),
        ("keyframes", key_idx.len().to_string()),
        ("keyframe_gaps_frames", format!("{gaps:?}")),
        ("keyframe_request_mismatches", mismatches.to_string()),
        ("total_bytes", total_bytes.to_string()),
        (
            "bitrate_kbps",
            format!("{:.0}", total_bytes as f64 * 8.0 / media_s / 1000.0),
        ),
        (
            "avg_keyframe_bytes",
            format!("{:.0}", key_bytes as f64 / keys.len().max(1) as f64),
        ),
        (
            "avg_interframe_bytes",
            format!(
                "{:.0}",
                (total_bytes - key_bytes) as f64 / inter.len().max(1) as f64
            ),
        ),
        ("bytes_per_frame", format!("{:.0}", total_bytes as f64 / n)),
        ("cpu_percent_steady", format!("{cpu_steady:.0}")),
        ("cpu_percent_total", format!("{cpu_total:.0}")),
        ("cpu_cores", cpu_count().to_string()),
        ("rss_mb", format!("{:.0}", rss_max as f64 / 1_048_576.0)),
    ];
    if let Some(o) = out {
        write_stream(&o, &stream)?;
        f.push(("stream_file", format!("\"{}\"", o.display())));
    }
    let body: Vec<String> = f.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect();
    if json {
        println!("{{{}}}", body.join(", "));
    } else {
        for (k, v) in &f {
            println!("  {k} = {}", v.replace('"', ""));
        }
    }
    Ok(())
}

fn write_stream(path: &Path, frames: &[(bool, Vec<u8>)]) -> Result<()> {
    let mut o = std::io::BufWriter::new(std::fs::File::create(path)?);
    for (k, p) in frames {
        o.write_all(&[*k as u8])?;
        o.write_all(&(p.len() as u32).to_le_bytes())?;
        o.write_all(p)?;
    }
    Ok(())
}

fn read_stream(path: &Path) -> Result<Vec<(bool, Vec<u8>)>> {
    let d = std::fs::read(path)?;
    let (mut i, mut v) = (0usize, vec![]);
    while i < d.len() {
        ensure!(i + 5 <= d.len(), "truncated stream file");
        let key = d[i] != 0;
        let len = u32::from_le_bytes(d[i + 1..i + 5].try_into().unwrap()) as usize;
        ensure!(i + 5 + len <= d.len(), "truncated stream file");
        v.push((key, d[i + 5..i + 5 + len].to_vec()));
        i += 5 + len;
    }
    Ok(v)
}

// ---------------------------------------------------------------------------------------------
// quality: decode with the repository decoder, luma PSNR / SSIM against the source frames
// ---------------------------------------------------------------------------------------------

fn psnr_from_mse(mse: f64) -> f64 {
    if mse <= 0.0 {
        100.0
    } else {
        10.0 * (255.0f64 * 255.0 / mse).log10()
    }
}

/// Mean SSIM over 8x8 uniform windows at stride 4 (luma). C1/C2 are the standard
/// (0.01*255)^2 / (0.03*255)^2. This is a plain windowed SSIM, not MS-SSIM or VMAF.
fn ssim(a: &[u8], b: &[u8], w: usize, h: usize) -> f64 {
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let (mut total, mut n) = (0.0f64, 0u64);
    let mut y = 0;
    while y + 8 <= h {
        let mut x = 0;
        while x + 8 <= w {
            let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0f64, 0f64, 0f64, 0f64, 0f64);
            for j in 0..8 {
                let row = (y + j) * w + x;
                for i in 0..8 {
                    let (p, q) = (a[row + i] as f64, b[row + i] as f64);
                    sa += p;
                    sb += q;
                    saa += p * p;
                    sbb += q * q;
                    sab += p * q;
                }
            }
            let (ma, mb) = (sa / 64.0, sb / 64.0);
            let (va, vb, cov) = (
                saa / 64.0 - ma * ma,
                sbb / 64.0 - mb * mb,
                sab / 64.0 - ma * mb,
            );
            total += ((2.0 * ma * mb + c1) * (2.0 * cov + c2))
                / ((ma * ma + mb * mb + c1) * (va + vb + c2));
            n += 1;
            x += 4;
        }
        y += 4;
    }
    total / n.max(1) as f64
}

/// The OBU types of a low-overhead temporal unit, in order (`validate_access_unit` has already
/// vouched for the framing when this is used on a decoded stream).
fn obu_types(tu: &[u8]) -> Vec<u8> {
    let (mut i, mut v) = (0usize, vec![]);
    while i < tu.len() {
        let h = tu[i];
        v.push((h >> 3) & 0xF);
        i += 1 + ((h >> 2) & 1) as usize;
        if (h >> 1) & 1 == 0 {
            break;
        }
        let (mut size, mut shift) = (0usize, 0);
        while i < tu.len() {
            let b = tu[i];
            i += 1;
            size |= ((b & 0x7F) as usize) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                break;
            }
        }
        i += size;
    }
    v
}

/// Whether the first frame header in this unit is a KEY_FRAME, read from the bitstream itself
/// (`show_existing_frame = 0`, `frame_type = 0`: the top three bits of the first payload byte of the
/// first OBU_FRAME_HEADER / OBU_FRAME). Independent of whatever the encoder *reported*.
fn header_is_key(tu: &[u8]) -> bool {
    let mut i = 0usize;
    while i < tu.len() {
        let h = tu[i];
        let typ = (h >> 3) & 0xF;
        i += 1 + ((h >> 2) & 1) as usize;
        if (h >> 1) & 1 == 0 {
            return false;
        }
        let (mut size, mut shift) = (0usize, 0);
        while i < tu.len() {
            let b = tu[i];
            i += 1;
            size |= ((b & 0x7F) as usize) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                break;
            }
        }
        if typ == 3 || typ == 6 {
            return tu.get(i).is_some_and(|b| b & 0xE0 == 0);
        }
        i += size;
    }
    false
}

const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_TEMPORAL_DELIMITER: u8 = 2;

/// The stream-level parts of the existing encoded-media contract that do not need pixels:
/// every temporal unit opens with a temporal delimiter, every keyframe unit carries the sequence
/// header (so it is self-contained), and every keyframe group decodes on its own in a FRESH
/// decoder (what a late joiner or a recovering subscriber does).
struct Contract {
    td_first: usize,
    key_units: usize,
    key_units_with_seq: usize,
    groups: usize,
    groups_independent: usize,
    /// Units whose keyframe flag disagrees with the KEY_FRAME they actually contain.
    flag_vs_header_mismatches: usize,
    /// Units that are NOT flagged as keyframes but carry a sequence header.
    non_key_units_with_seq: usize,
}

fn check_contract(objs: &[(bool, Vec<u8>)]) -> Result<Contract> {
    let td_first = objs
        .iter()
        .filter(|(_, p)| obu_types(p).first() == Some(&OBU_TEMPORAL_DELIMITER))
        .count();
    let keys: Vec<usize> = objs
        .iter()
        .enumerate()
        .filter(|(_, (k, _))| *k)
        .map(|(i, _)| i)
        .collect();
    let key_units_with_seq = keys
        .iter()
        .filter(|&&i| obu_types(&objs[i].1).contains(&OBU_SEQUENCE_HEADER))
        .count();
    let mut groups_independent = 0;
    for (n, &start) in keys.iter().enumerate() {
        let end = keys.get(n + 1).copied().unwrap_or(objs.len());
        let mut d = Decoder::new()?;
        let mut frames = 0;
        let mut ok = true;
        for (_, p) in &objs[start..end] {
            match d.decode(p) {
                Ok(f) => frames += f.len(),
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && frames == end - start {
            groups_independent += 1;
        }
    }
    let flag_vs_header_mismatches = objs.iter().filter(|(k, p)| *k != header_is_key(p)).count();
    let non_key_units_with_seq = objs
        .iter()
        .filter(|(k, p)| !*k && obu_types(p).contains(&OBU_SEQUENCE_HEADER))
        .count();
    Ok(Contract {
        td_first,
        key_units: keys.len(),
        key_units_with_seq,
        groups: keys.len(),
        groups_independent,
        flag_vs_header_mismatches,
        non_key_units_with_seq,
    })
}

fn write_pgm(path: &Path, w: usize, h: usize, luma: &[u8]) -> Result<()> {
    let mut o = std::fs::File::create(path)?;
    write!(o, "P5\n{w} {h}\n255\n")?;
    o.write_all(luma)?;
    Ok(())
}

fn quality(
    input: PathBuf,
    stream: PathBuf,
    dump_frame: Option<usize>,
    dump_dir: Option<PathBuf>,
) -> Result<()> {
    let dump = Dump::read(&input)?;
    let objs = read_stream(&stream)?;
    let mut dec = Decoder::new()?;
    let mut decoded = vec![];
    for (i, (_, p)) in objs.iter().enumerate() {
        decoded.extend(
            dec.decode(p)
                .with_context(|| format!("decoding object {i}"))?,
        );
    }
    dec.flush();
    ensure!(
        decoded.len() == objs.len(),
        "decoded {} frames from {} objects (a frame-count mismatch makes the comparison invalid)",
        decoded.len(),
        objs.len()
    );
    ensure!(
        objs.len() as u64 <= dump.n,
        "stream has more frames than the dump"
    );
    let (mut psnrs, mut ssims, mut mse_sum) = (vec![], vec![], 0f64);
    let ys = dump.w * dump.h;
    for (i, d) in decoded.iter().enumerate() {
        ensure!(
            (d.width, d.height) == (dump.w, dump.h),
            "decoded size differs from the source"
        );
        let src = &dump.frame(i as u64)[..ys];
        let mse = src
            .iter()
            .zip(&d.luma)
            .map(|(a, b)| {
                let e = *a as f64 - *b as f64;
                e * e
            })
            .sum::<f64>()
            / ys as f64;
        mse_sum += mse;
        psnrs.push(psnr_from_mse(mse));
        ssims.push(ssim(src, &d.luma, dump.w, dump.h));
    }
    let n = psnrs.len() as f64;
    let c = check_contract(&objs)?;
    if let (Some(k), Some(dir)) = (dump_frame, dump_dir) {
        ensure!(
            k < decoded.len(),
            "--dump-frame {k} is beyond the {} decoded frames",
            decoded.len()
        );
        std::fs::create_dir_all(&dir)?;
        write_pgm(
            &dir.join(format!("frame{k}_src.pgm")),
            dump.w,
            dump.h,
            &dump.frame(k as u64)[..ys],
        )?;
        write_pgm(
            &dir.join(format!("frame{k}_dec.pgm")),
            dump.w,
            dump.h,
            &decoded[k].luma,
        )?;
    }
    let keys = objs.iter().filter(|(k, _)| *k).count();
    let bytes: usize = objs.iter().map(|(_, p)| p.len()).sum();
    let mut sp = psnrs.clone();
    sp.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "{{\"stream\": \"{}\", \"frames\": {}, \"keyframes\": {keys}, \"bytes\": {bytes}, \
         \"psnr_y_mean_db\": {:.2}, \"psnr_y_of_mean_mse_db\": {:.2}, \"psnr_y_min_db\": {:.2}, \
         \"ssim_y_mean\": {:.4}, \"ssim_y_min\": {:.4}, \"contract\": \"every object passed validate_access_unit and decoded 1:1\", \
         \"temporal_delimiter_first\": {}, \"key_units\": {}, \"key_units_with_sequence_header\": {}, \
         \"groups\": {}, \"groups_decodable_independently\": {}, \
         \"key_flag_vs_bitstream_mismatches\": {}, \"non_key_units_with_sequence_header\": {}}}",
        stream.file_name().unwrap().to_string_lossy(),
        objs.len(),
        psnrs.iter().sum::<f64>() / n,
        psnr_from_mse(mse_sum / n),
        sp[0],
        ssims.iter().sum::<f64>() / n,
        ssims.iter().cloned().fold(f64::INFINITY, f64::min),
        c.td_first,
        c.key_units,
        c.key_units_with_seq,
        c.groups,
        c.groups_independent,
        c.flag_vs_header_mismatches,
        c.non_key_units_with_seq,
    );
    Ok(())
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

fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn hw_probe_cmd(json: bool) -> Result<()> {
    let caps = probe_hardware_capabilities();
    if json {
        println!("{}", caps.to_json_string());
        return Ok(());
    }
    println!("platform: {}", caps.platform);
    println!(
        "hw_av1_decode: {} | hw_av1_encode: {} | recommended_av1_decoder: {}",
        caps.has_hw_decode(holochain_moq_codec_av1::hw::VideoCodec::Av1),
        caps.has_hw_encode(holochain_moq_codec_av1::hw::VideoCodec::Av1),
        caps.recommended_av1_decoder()
    );
    println!("\nHardware backends:");
    for b in &caps.backends {
        println!(
            "  - {} [{}]{}{}{}{}",
            b.backend,
            b.availability.status_str(),
            b.device_path
                .as_deref()
                .map(|d| format!(" device={d}"))
                .unwrap_or_default(),
            b.api_version
                .as_deref()
                .map(|v| format!(" api={v}"))
                .unwrap_or_default(),
            b.driver_vendor
                .as_deref()
                .map(|v| format!(" vendor=\"{v}\""))
                .unwrap_or_default(),
            b.availability
                .detail()
                .map(|d| format!(" ({d})"))
                .unwrap_or_default(),
        );
        for c in &b.codecs {
            let max_res = match (c.max_width, c.max_height) {
                (Some(w), Some(h)) => format!("{w}x{h}"),
                _ => "?".into(),
            };
            println!(
                "      {} {} enc={} dec={} max={max_res}",
                c.codec, c.profile, c.hw_encode, c.hw_decode
            );
        }
    }
    println!("\nSoftware fallbacks:");
    println!(
        "  rav1e={} rav1d={} svt_av1={} ({}) native_dav1d={} ({})",
        caps.software.rav1e_available,
        caps.software.rav1d_available,
        caps.software.svt_av1_available,
        caps.software.svt_av1_version.as_deref().unwrap_or("n/a"),
        caps.software.native_dav1d_available,
        caps.software
            .native_dav1d_version
            .as_deref()
            .unwrap_or("n/a"),
    );
    Ok(())
}

fn percentile_ms(samples: &mut [f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((samples.len() as f64 - 1.0) * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

fn compare_luma(a: &[u8], b: &[u8]) -> (u8, f64) {
    let mut max_diff = 0u8;
    let mut mse_sum = 0f64;
    let len = a.len().min(b.len());
    for i in 0..len {
        let d = a[i].abs_diff(b[i]);
        if d > max_diff {
            max_diff = d;
        }
        mse_sum += (d as f64) * (d as f64);
    }
    let mse = if len == 0 { 0.0 } else { mse_sum / len as f64 };
    (max_diff, psnr_from_mse(mse))
}

fn infer_stream_dims(objs: &[(bool, Vec<u8>)]) -> Result<(usize, usize)> {
    let mut dec = Decoder::new()?;
    for (_, p) in objs.iter().take(10) {
        let frames = dec.decode(p)?;
        if let Some(f) = frames.first() {
            return Ok((f.width, f.height));
        }
    }
    bail!("could not infer stream dimensions from first 10 access units");
}

#[allow(clippy::too_many_arguments)]
fn decode_bench(
    stream: PathBuf,
    reference: Option<PathBuf>,
    decoder: DecoderChoice,
    threads: i32,
    fps: Option<u32>,
    seconds: Option<u64>,
    unpaced: bool,
    no_readback: bool,
    full_color: bool,
    compare_rav1d: bool,
    json: bool,
) -> Result<()> {
    let objs = read_stream(&stream)?;
    ensure!(!objs.is_empty(), "stream file is empty");
    let dump = match reference.as_ref() {
        Some(p) => Some(Dump::read(p)?),
        None => None,
    };

    let (width, height) = match dump.as_ref() {
        Some(d) => (d.w, d.h),
        None => infer_stream_dims(&objs)?,
    };
    let target_fps = fps
        .or_else(|| dump.as_ref().map(|d| d.fps))
        .unwrap_or(30)
        .max(1);
    let paced = !unpaced && (fps.is_some() || seconds.is_some());
    let run_secs = seconds.unwrap_or(0);

    // Determine whether we can/should use VA-API streaming hardware decode.
    let requested: RequestedDecoder = decoder.into();
    let mut fallback_reason: Option<String> = None;
    let use_vaapi = match requested {
        RequestedDecoder::IntelVaApi => {
            // Verify hardware availability upfront; refuse silent fallback.
            let caps = probe_hardware_capabilities();
            if caps.vaapi_av1_decode_device().is_none() {
                let vaapi = caps
                    .backends
                    .iter()
                    .find(|b| {
                        matches!(
                            b.backend,
                            holochain_moq_codec_av1::hw::HwBackendKind::IntelVaApi
                                | holochain_moq_codec_av1::hw::HwBackendKind::AmdVaApiAmf
                        )
                    })
                    .map(|b| {
                        format!(
                            "{}: {}",
                            b.availability.status_str(),
                            b.availability.detail().unwrap_or("no AV1 VLD profile")
                        )
                    })
                    .unwrap_or_else(|| "no VA-API backend found".into());
                bail!("VA-API AV1 hardware decode unavailable ({vaapi}); refusing silent software fallback");
            }
            true
        }
        RequestedDecoder::Auto => {
            let caps = probe_hardware_capabilities();
            if caps.vaapi_av1_decode_device().is_some() {
                true
            } else {
                let vaapi = caps
                    .backends
                    .iter()
                    .find(|b| {
                        matches!(
                            b.backend,
                            holochain_moq_codec_av1::hw::HwBackendKind::IntelVaApi
                                | holochain_moq_codec_av1::hw::HwBackendKind::AmdVaApiAmf
                        )
                    })
                    .map(|b| {
                        format!(
                            "vaapi unavailable ({}): {}",
                            b.availability.status_str(),
                            b.availability.detail().unwrap_or("no AV1 VLD profile")
                        )
                    })
                    .unwrap_or_else(|| "vaapi unavailable".into());
                fallback_reason = Some(vaapi);
                false
            }
        }
        RequestedDecoder::Rav1d | RequestedDecoder::NativeDav1d => false,
    };

    // Build list of frames to replay (looping only on keyframe boundaries for paced duration runs).
    let replay_count = if paced && run_secs > 0 {
        (run_secs as usize).saturating_mul(target_fps as usize)
    } else {
        objs.len()
    };

    let want_pixels = compare_rav1d || dump.is_some();
    let effective_full_color = full_color && !(use_vaapi && no_readback);
    let color_scope = if use_vaapi && no_readback {
        "none_gpu_only"
    } else if effective_full_color {
        "full_i420_yuv"
    } else {
        "luma_only"
    };

    let mut captured_y: Vec<Vec<u8>> = Vec::new();
    let mut captured_u: Vec<Vec<u8>> = Vec::new();
    let mut captured_v: Vec<Vec<u8>> = Vec::new();
    let mut decode_latencies_ms: Vec<f64> = Vec::new();
    let dropped_frames: u64;
    let mut frames_decoded: u64 = 0;
    let active_backend: DecoderBackendKind;
    let cpu_steady: f64;
    let cpu_total: f64;
    let mut rss_max = 0u64;
    let mut gpu_video_pct: Option<f64> = None;
    let rapl_w: Option<f64>;
    let mut hw_accelerated = false;
    let wall: Duration;

    if use_vaapi {
        let output_mode = if no_readback {
            VaapiOutputMode::NoReadback
        } else if full_color {
            VaapiOutputMode::FullI420
        } else {
            VaapiOutputMode::LumaOnly
        };
        let readback = output_mode.has_readback();
        let mut vaapi = VaapiAv1Decoder::open_with_mode(width, height, target_fps, output_mode)?;
        let pid = vaapi.child_pid();
        let mut stdin = vaapi.take_stdin().context("missing VA-API stdin")?;
        let stdout = vaapi.take_stdout();
        let y_bytes = width * height;
        let uv_bytes = (width / 2) * (height / 2);
        let frame_bytes = match output_mode {
            VaapiOutputMode::FullI420 => y_bytes + uv_bytes * 2,
            VaapiOutputMode::LumaOnly => y_bytes,
            VaapiOutputMode::NoReadback => 0,
        };

        // True end-to-end VA-API decode + readback latency channel: sender records
        // `Instant::now()` right before writing each IVF frame; reader records elapsed
        // time right when that frame's decoded bytes finish arriving on stdout.
        let (ts_tx, ts_rx) = std::sync::mpsc::channel::<Instant>();

        let reader_handle = stdout.map(|mut out| {
            let keep = want_pixels && readback;
            let cap = if keep { objs.len() } else { 0 };
            let is_i420 = output_mode == VaapiOutputMode::FullI420;
            std::thread::spawn(
                move || -> Result<(u64, Vec<Vec<u8>>, Vec<Vec<u8>>, Vec<Vec<u8>>, Vec<f64>)> {
                    use std::io::Read;
                    let mut count = 0u64;
                    let mut kept_y = Vec::with_capacity(cap);
                    let mut kept_u = Vec::with_capacity(if is_i420 { cap } else { 0 });
                    let mut kept_v = Vec::with_capacity(if is_i420 { cap } else { 0 });
                    let mut lats = Vec::new();
                    let mut buf = vec![0u8; frame_bytes];
                    loop {
                        let mut filled = 0usize;
                        while filled < frame_bytes {
                            match out.read(&mut buf[filled..]) {
                                Ok(0) => {
                                    if filled == 0 {
                                        return Ok((count, kept_y, kept_u, kept_v, lats));
                                    }
                                    bail!("truncated VA-API frame ({filled}/{frame_bytes} bytes)");
                                }
                                Ok(n) => filled += n,
                                Err(e) => return Err(e.into()),
                            }
                        }
                        if let Ok(sent_at) = ts_rx.try_recv() {
                            lats.push(sent_at.elapsed().as_secs_f64() * 1000.0);
                        }
                        if keep && kept_y.len() < cap {
                            kept_y.push(buf[..y_bytes].to_vec());
                            if is_i420 {
                                kept_u.push(buf[y_bytes..y_bytes + uv_bytes].to_vec());
                                kept_v.push(buf[y_bytes + uv_bytes..frame_bytes].to_vec());
                            }
                        }
                        count += 1;
                    }
                },
            )
        });

        // 50 ms background sampler captures DRM fdinfo (`drm-engine-video`) and child CPU/RSS
        // while ffmpeg actually holds the DRM render node open (short runs and 30 s runs alike).
        let stop_sampler = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop_sampler.clone();
        let sampler_handle = std::thread::spawn(move || {
            let mut first_proc = None;
            let mut last_proc = None;
            let mut first_drm = None;
            let mut last_drm = None;
            let mut peak_rss = 0u64;
            let mut cpu_samples = Vec::new();
            let mut prev_sec_proc = None;
            let mut next_sec = Instant::now() + Duration::from_secs(1);

            while !stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                if let Some(p) = process_sample_pid(pid) {
                    if first_proc.is_none() {
                        first_proc = Some(p);
                        prev_sec_proc = Some(p);
                    }
                    peak_rss = peak_rss.max(p.rss_bytes);
                    last_proc = Some(p);
                    if Instant::now() >= next_sec {
                        next_sec += Duration::from_secs(1);
                        if let Some(prev) = prev_sec_proc {
                            cpu_samples.push(cpu_percent(&prev, &p));
                        }
                        prev_sec_proc = Some(p);
                    }
                }
                if let Some(d) = sample_drm_fdinfo(Some(pid)) {
                    if first_drm.is_none() {
                        first_drm = Some(d.clone());
                    }
                    last_drm = Some(d);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            if let Some(p) = process_sample_pid(pid) {
                peak_rss = peak_rss.max(p.rss_bytes);
                last_proc = Some(p);
            }
            if let Some(d) = sample_drm_fdinfo(Some(pid)) {
                if first_drm.is_none() {
                    first_drm = Some(d.clone());
                }
                last_drm = Some(d);
            }
            (
                first_proc,
                last_proc,
                first_drm,
                last_drm,
                peak_rss,
                cpu_samples,
            )
        });

        let started = Instant::now();
        let rapl0 = sample_rapl_package();
        let frame_interval = Duration::from_secs_f64(1.0 / target_fps as f64);
        let mut write_failed: Option<anyhow::Error> = None;

        for i in 0..replay_count {
            let (_, payload) = &objs[i % objs.len()];
            if readback {
                let _ = ts_tx.send(Instant::now());
            }
            if let Err(e) = if i == 0 {
                holochain_moq_codec_av1::hw::vaapi_decode::write_ivf_header(
                    &mut stdin,
                    width as u16,
                    height as u16,
                    target_fps,
                    if replay_count <= u32::MAX as usize {
                        replay_count as u32
                    } else {
                        0
                    },
                )
                .and_then(|()| {
                    holochain_moq_codec_av1::hw::vaapi_decode::write_ivf_frame(
                        &mut stdin, payload, i as u64,
                    )
                })
            } else {
                holochain_moq_codec_av1::hw::vaapi_decode::write_ivf_frame(
                    &mut stdin, payload, i as u64,
                )
            } {
                write_failed = Some(e);
                break;
            }
            if paced {
                let target_at = started + frame_interval.mul_f64((i + 1) as f64);
                let now = Instant::now();
                if target_at > now {
                    std::thread::sleep(target_at - now);
                }
            }
        }
        drop(ts_tx);
        drop(stdin);

        let read_res = reader_handle.map(|h| h.join().expect("reader thread panicked"));
        stop_sampler.store(true, std::sync::atomic::Ordering::Relaxed);
        let (proc0, proc1, drm0, drm1, peak_rss, cpu_samples) =
            sampler_handle.join().expect("sampler thread panicked");
        let rapl1 = sample_rapl_package();
        let finish_res = vaapi.finish();
        wall = started.elapsed();

        if let Some(e) = write_failed {
            if let Err(fe) = finish_res {
                bail!("VA-API write failed ({e}); worker error: {fe}");
            }
            return Err(e);
        }
        finish_res?;

        if let Some(r) = read_res {
            let (cnt, ky, ku, kv, lats) = r?;
            frames_decoded = cnt;
            captured_y = ky;
            captured_u = ku;
            captured_v = kv;
            decode_latencies_ms = lats;
        } else {
            frames_decoded = replay_count as u64;
        }
        dropped_frames = (replay_count as u64).saturating_sub(frames_decoded);

        cpu_total = match (proc0, proc1) {
            (Some(a), Some(b)) => cpu_percent(&a, &b),
            _ => 0.0,
        };
        rss_max = peak_rss;
        let steady: &[f64] = if cpu_samples.len() > 2 {
            &cpu_samples[1..]
        } else {
            &cpu_samples
        };
        cpu_steady = if steady.is_empty() {
            cpu_total
        } else {
            steady.iter().sum::<f64>() / steady.len() as f64
        };
        gpu_video_pct = match (drm0.as_ref(), drm1.as_ref()) {
            (Some(a), Some(b)) => drm_video_engine_percent(a, b),
            _ => None,
        };
        rapl_w = match (rapl0.as_ref(), rapl1.as_ref()) {
            (Some(a), Some(b)) => rapl_watts(a, b),
            _ => None,
        };
        active_backend = DecoderBackendKind::IntelVaApi;
        hw_accelerated = true;
    } else {
        enum SwDec {
            Rav1d(Decoder),
            Dav1d(NativeDav1dDecoder),
        }
        let mut sw = match requested {
            RequestedDecoder::Rav1d => {
                active_backend = DecoderBackendKind::Rav1d;
                SwDec::Rav1d(Decoder::new()?)
            }
            RequestedDecoder::NativeDav1d => {
                active_backend = DecoderBackendKind::NativeDav1d;
                SwDec::Dav1d(NativeDav1dDecoder::new(threads, 1)?)
            }
            RequestedDecoder::Auto => match NativeDav1dDecoder::new(threads, 1) {
                Ok(d) => {
                    active_backend = DecoderBackendKind::NativeDav1d;
                    SwDec::Dav1d(d)
                }
                Err(e) => {
                    active_backend = DecoderBackendKind::Rav1d;
                    let prev = fallback_reason.take().unwrap_or_default();
                    fallback_reason = Some(format!("{prev}; libdav1d unavailable: {e}"));
                    SwDec::Rav1d(Decoder::new()?)
                }
            },
            RequestedDecoder::IntelVaApi => unreachable!(),
        };

        let started = Instant::now();
        let proc0 = process_sample();
        let rapl0 = sample_rapl_package();
        let mut last_proc = proc0;
        let mut cpu_samples = Vec::new();
        let mut next_sample = started + Duration::from_secs(1);
        let frame_interval = Duration::from_secs_f64(1.0 / target_fps as f64);

        for i in 0..replay_count {
            let (is_key, payload) = &objs[i % objs.len()];
            if i > 0 && i % objs.len() == 0 && !is_key {
                match &mut sw {
                    SwDec::Rav1d(d) => d.flush(),
                    SwDec::Dav1d(d) => d.flush(),
                }
            }
            let t0 = Instant::now();
            if effective_full_color {
                let decoded: Vec<DecodedI420Frame> = match &mut sw {
                    SwDec::Rav1d(d) => d.decode_i420(payload)?,
                    SwDec::Dav1d(d) => d.decode_i420(payload)?,
                };
                decode_latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                for f in decoded {
                    if want_pixels && captured_y.len() < objs.len() {
                        captured_y.push(f.y);
                        captured_u.push(f.u);
                        captured_v.push(f.v);
                    }
                    frames_decoded += 1;
                }
            } else {
                let decoded: Vec<DecodedFrame> = match &mut sw {
                    SwDec::Rav1d(d) => d.decode(payload)?,
                    SwDec::Dav1d(d) => d.decode(payload)?,
                };
                decode_latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                for f in decoded {
                    if want_pixels && captured_y.len() < objs.len() {
                        captured_y.push(f.luma);
                    }
                    frames_decoded += 1;
                }
            }
            if Instant::now() >= next_sample {
                next_sample += Duration::from_secs(1);
                if let (Some(prev), Some(now)) = (last_proc, process_sample()) {
                    cpu_samples.push(cpu_percent(&prev, &now));
                    rss_max = rss_max.max(now.rss_bytes);
                    last_proc = Some(now);
                }
            }
            if paced {
                let target_at = started + frame_interval.mul_f64((i + 1) as f64);
                let now = Instant::now();
                if target_at > now {
                    std::thread::sleep(target_at - now);
                }
            }
        }
        if let SwDec::Dav1d(d) = &mut sw {
            if effective_full_color {
                for f in d.drain_pending_i420()? {
                    if want_pixels && captured_y.len() < objs.len() {
                        captured_y.push(f.y);
                        captured_u.push(f.u);
                        captured_v.push(f.v);
                    }
                    frames_decoded += 1;
                }
            } else {
                for f in d.drain_pending()? {
                    if want_pixels && captured_y.len() < objs.len() {
                        captured_y.push(f.luma);
                    }
                    frames_decoded += 1;
                }
            }
        }

        let proc1 = process_sample();
        let rapl1 = sample_rapl_package();
        wall = started.elapsed();

        dropped_frames = (replay_count as u64).saturating_sub(frames_decoded);
        cpu_total = match (proc0, proc1) {
            (Some(a), Some(b)) => cpu_percent(&a, &b),
            _ => 0.0,
        };
        if let Some(b) = proc1 {
            rss_max = rss_max.max(b.rss_bytes);
        }
        let steady: &[f64] = if cpu_samples.len() > 2 {
            &cpu_samples[1..]
        } else {
            &cpu_samples
        };
        cpu_steady = if steady.is_empty() {
            cpu_total
        } else {
            steady.iter().sum::<f64>() / steady.len() as f64
        };
        rapl_w = match (rapl0.as_ref(), rapl1.as_ref()) {
            (Some(a), Some(b)) => rapl_watts(a, b),
            _ => None,
        };
    }

    // Optional correctness check against rav1d reference decode (luma-only or full I420).
    let (
        max_abs_y_diff,
        max_abs_u_diff,
        max_abs_v_diff,
        psnr_y_rav1d,
        psnr_u_rav1d,
        psnr_v_rav1d,
        exact_match,
    ) = if compare_rav1d && !captured_y.is_empty() {
        let mut ref_dec = Decoder::new()?;
        if effective_full_color {
            let mut ry = Vec::with_capacity(captured_y.len());
            let mut ru = Vec::with_capacity(captured_y.len());
            let mut rv = Vec::with_capacity(captured_y.len());
            for (_, p) in &objs {
                for f in ref_dec.decode_i420(p)? {
                    ry.push(f.y);
                    ru.push(f.u);
                    rv.push(f.v);
                }
            }
            let n = captured_y.len().min(ry.len());
            let (mut wy, mut wu, mut wv) = (0u8, 0u8, 0u8);
            let (mut py, mut pu, mut pv) = (0.0f64, 0.0f64, 0.0f64);
            for i in 0..n {
                let (dy, p_y) = compare_luma(&captured_y[i], &ry[i]);
                let (du, p_u) = compare_luma(&captured_u[i], &ru[i]);
                let (dv, p_v) = compare_luma(&captured_v[i], &rv[i]);
                wy = wy.max(dy);
                wu = wu.max(du);
                wv = wv.max(dv);
                py += p_y;
                pu += p_u;
                pv += p_v;
            }
            let denom = n.max(1) as f64;
            (
                Some(wy),
                Some(wu),
                Some(wv),
                Some(if n == 0 { 0.0 } else { py / denom }),
                Some(if n == 0 { 0.0 } else { pu / denom }),
                Some(if n == 0 { 0.0 } else { pv / denom }),
                Some(wy == 0 && wu == 0 && wv == 0 && n == objs.len()),
            )
        } else {
            let mut ref_frames = Vec::with_capacity(captured_y.len());
            for (_, p) in &objs {
                for f in ref_dec.decode(p)? {
                    ref_frames.push(f.luma);
                }
            }
            let n = captured_y.len().min(ref_frames.len());
            let mut worst = 0u8;
            let mut psnr_sum = 0.0f64;
            for i in 0..n {
                let (d, p) = compare_luma(&captured_y[i], &ref_frames[i]);
                worst = worst.max(d);
                psnr_sum += p;
            }
            (
                Some(worst),
                None,
                None,
                Some(if n == 0 { 0.0 } else { psnr_sum / n as f64 }),
                None,
                None,
                Some(worst == 0 && n == objs.len()),
            )
        }
    } else {
        (None, None, None, None, None, None, None)
    };

    // Optional PSNR against raw source dump (luma-only or full I420).
    let (psnr_y_source, psnr_u_source, psnr_v_source) =
        if let (Some(d), false) = (dump.as_ref(), captured_y.is_empty()) {
            let ys = d.w * d.h;
            let uvs = (d.w / 2) * (d.h / 2);
            let n = captured_y.len().min(d.n as usize);
            let (mut py, mut pu, mut pv) = (0.0f64, 0.0f64, 0.0f64);
            for i in 0..n {
                let raw = d.frame(i as u64);
                py += compare_luma(&captured_y[i], &raw[..ys]).1;
                if effective_full_color && i < captured_u.len() && i < captured_v.len() {
                    pu += compare_luma(&captured_u[i], &raw[ys..ys + uvs]).1;
                    pv += compare_luma(&captured_v[i], &raw[ys + uvs..ys + uvs * 2]).1;
                }
            }
            let denom = n.max(1) as f64;
            (
                Some(if n == 0 { 0.0 } else { py / denom }),
                if effective_full_color {
                    Some(if n == 0 { 0.0 } else { pu / denom })
                } else {
                    None
                },
                if effective_full_color {
                    Some(if n == 0 { 0.0 } else { pv / denom })
                } else {
                    None
                },
            )
        } else {
            (None, None, None)
        };

    let sustained_fps = if wall.as_secs_f64() > 0.0 {
        frames_decoded as f64 / wall.as_secs_f64()
    } else {
        0.0
    };
    let (avg_ms, p50_opt, p95_opt, p99_opt, max_opt) = if !decode_latencies_ms.is_empty() {
        let avg = decode_latencies_ms.iter().sum::<f64>() / decode_latencies_ms.len() as f64;
        let mut lat_copy = decode_latencies_ms.clone();
        (
            avg,
            Some(percentile_ms(&mut lat_copy, 0.50)),
            Some(percentile_ms(&mut lat_copy, 0.95)),
            Some(percentile_ms(&mut lat_copy, 0.99)),
            lat_copy.last().copied(),
        )
    } else {
        let avg = if frames_decoded > 0 {
            wall.as_secs_f64() * 1000.0 / frames_decoded as f64
        } else {
            0.0
        };
        (avg, None, None, None, None)
    };
    let git_sha = git_sha_short();

    let fields: Vec<(&str, String)> = vec![
        ("benchmark_scope", json_quote("decoder_only")),
        ("color_verification_scope", json_quote(color_scope)),
        ("git_sha", json_quote(&git_sha)),
        ("stream", json_quote(&stream.display().to_string())),
        ("requested_decoder", json_quote(requested.as_str())),
        ("active_decoder", json_quote(active_backend.as_str())),
        ("hw_accelerated", hw_accelerated.to_string()),
        (
            "readback",
            if use_vaapi {
                (!no_readback).to_string()
            } else {
                "true".into()
            },
        ),
        (
            "fallback_reason",
            fallback_reason
                .as_deref()
                .map(json_quote)
                .unwrap_or_else(|| "null".into()),
        ),
        ("threads", threads.to_string()),
        ("width", width.to_string()),
        ("height", height.to_string()),
        ("target_fps", target_fps.to_string()),
        ("paced", paced.to_string()),
        ("frames_in_stream", objs.len().to_string()),
        ("frames_submitted", replay_count.to_string()),
        ("frames_decoded", frames_decoded.to_string()),
        ("dropped_frames", dropped_frames.to_string()),
        ("wall_seconds", format!("{:.3}", wall.as_secs_f64())),
        ("sustained_fps", format!("{sustained_fps:.2}")),
        ("decode_avg_ms", format!("{avg_ms:.3}")),
        (
            "decode_p50_ms",
            p50_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "decode_p95_ms",
            p95_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "decode_p99_ms",
            p99_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "decode_max_ms",
            max_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("cpu_percent_steady", format!("{cpu_steady:.1}")),
        ("cpu_percent_total", format!("{cpu_total:.1}")),
        ("cpu_cores", cpu_count().to_string()),
        (
            "gpu_video_engine_percent",
            gpu_video_pct
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("rss_mb", format!("{:.1}", rss_max as f64 / 1_048_576.0)),
        (
            "rapl_watts",
            rapl_w
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "max_abs_luma_diff_vs_rav1d",
            max_abs_y_diff
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "max_abs_u_diff_vs_rav1d",
            max_abs_u_diff
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "max_abs_v_diff_vs_rav1d",
            max_abs_v_diff
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_y_vs_rav1d",
            psnr_y_rav1d
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_u_vs_rav1d",
            psnr_u_rav1d
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_v_vs_rav1d",
            psnr_v_rav1d
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "exact_match_vs_rav1d",
            exact_match
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_y_vs_source",
            psnr_y_source
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_u_vs_source",
            psnr_u_source
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_v_vs_source",
            psnr_v_source
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
    ];

    if json {
        let body: Vec<String> = fields
            .iter()
            .map(|(k, v)| format!("\"{k}\": {v}"))
            .collect();
        println!("{{{}}}", body.join(", "));
    } else {
        println!(
            "decode-bench: {} ({}x{}, {}) hw_accelerated={}",
            active_backend,
            width,
            height,
            if paced {
                format!("{target_fps} fps paced")
            } else {
                "unpaced".into()
            },
            hw_accelerated
        );
        for (k, v) in &fields {
            println!("  {k} = {}", v.trim_matches('"'));
        }
    }
    Ok(())
}

/// Mean squared error between two equal-length byte slices.
fn plane_mse(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let sum: u64 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| {
            let d = x as i64 - y as i64;
            (d * d) as u64
        })
        .sum();
    sum as f64 / a.len() as f64
}

/// Sample child process CPU%, RSS, DRM video engine%, and DRM render engine% at 50 ms intervals.
struct ChildTelemetry {
    cpu_steady: f64,
    cpu_total: f64,
    rss_max: u64,
    gpu_video_pct: Option<f64>,
    gpu_render_pct: Option<f64>,
}

fn spawn_child_sampler(
    pid: u32,
) -> (
    Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<ChildTelemetry>,
) {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_flag = stop.clone();
    let handle = std::thread::spawn(move || {
        let mut first_proc = None;
        let mut last_proc = None;
        let mut first_drm = None;
        let mut last_drm = None;
        let mut peak_rss = 0u64;
        let mut cpu_samples = Vec::new();
        let mut prev_sec_proc = None;
        let mut next_sec = Instant::now() + Duration::from_secs(1);

        while !stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(p) = process_sample_pid(pid) {
                if first_proc.is_none() {
                    first_proc = Some(p);
                    prev_sec_proc = Some(p);
                }
                peak_rss = peak_rss.max(p.rss_bytes);
                last_proc = Some(p);
                if Instant::now() >= next_sec {
                    next_sec += Duration::from_secs(1);
                    if let Some(prev) = prev_sec_proc {
                        cpu_samples.push(cpu_percent(&prev, &p));
                    }
                    prev_sec_proc = Some(p);
                }
            }
            if let Some(d) = sample_drm_fdinfo(Some(pid)) {
                if first_drm.is_none() {
                    first_drm = Some(d.clone());
                }
                last_drm = Some(d);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(p) = process_sample_pid(pid) {
            peak_rss = peak_rss.max(p.rss_bytes);
            last_proc = Some(p);
        }
        if let Some(d) = sample_drm_fdinfo(Some(pid)) {
            if first_drm.is_none() {
                first_drm = Some(d.clone());
            }
            last_drm = Some(d);
        }
        let cpu_total = match (first_proc, last_proc) {
            (Some(a), Some(b)) => cpu_percent(&a, &b),
            _ => 0.0,
        };
        let steady: &[f64] = if cpu_samples.len() > 2 {
            &cpu_samples[1..]
        } else {
            &cpu_samples
        };
        let cpu_steady = if steady.is_empty() {
            cpu_total
        } else {
            steady.iter().sum::<f64>() / steady.len() as f64
        };
        let gpu_video_pct = match (first_drm.as_ref(), last_drm.as_ref()) {
            (Some(a), Some(b)) => drm_video_engine_percent(a, b),
            _ => None,
        };
        let gpu_render_pct = match (first_drm.as_ref(), last_drm.as_ref()) {
            (Some(a), Some(b)) => drm_render_engine_percent(a, b),
            _ => None,
        };
        ChildTelemetry {
            cpu_steady,
            cpu_total,
            rss_max: peak_rss,
            gpu_video_pct,
            gpu_render_pct,
        }
    });
    (stop, handle)
}

fn measure_h264_quality(
    h264_bytes: &[u8],
    dump: &Dump,
    expected_frames: usize,
) -> Result<(f64, f64, f64, f64)> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "h264",
            "-i",
            "pipe:0",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("spawning ffmpeg for H.264 offline quality decode")?;

    let mut stdin = child.stdin.take().context("ffmpeg decode stdin")?;
    let mut stdout = child.stdout.take().context("ffmpeg decode stdout")?;
    let input_buf = h264_bytes.to_vec();
    let writer = std::thread::spawn(move || -> Result<()> {
        let _ = stdin.write_all(&input_buf);
        drop(stdin);
        Ok(())
    });

    let (w, h) = (dump.w, dump.h);
    let ys = w * h;
    let cs = (w / 2) * (h / 2);
    let fl = ys + cs * 2;
    let mut buf = vec![0u8; fl];
    let (mut sy, mut su, mut sv, mut sssim, mut count) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0u64);
    while count < expected_frames as u64 {
        let mut filled = 0usize;
        while filled < fl {
            match stdout.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) => return Err(e.into()),
            }
        }
        if filled < fl {
            break;
        }
        let ref_f = dump.frame(count);
        sy += psnr_from_mse(plane_mse(&ref_f[..ys], &buf[..ys]));
        su += psnr_from_mse(plane_mse(&ref_f[ys..ys + cs], &buf[ys..ys + cs]));
        sv += psnr_from_mse(plane_mse(&ref_f[ys + cs..fl], &buf[ys + cs..fl]));
        sssim += ssim(&ref_f[..ys], &buf[..ys], w, h);
        count += 1;
    }
    let _ = writer.join();
    let status = child.wait()?;
    ensure!(status.success(), "ffmpeg H.264 decode failed: {status}");
    ensure!(
        count > 0,
        "ffmpeg decoded zero H.264 frames for quality check"
    );
    let n = count as f64;
    Ok((sy / n, su / n, sv / n, sssim / n))
}

#[allow(clippy::too_many_arguments)]
fn hw_encode_bench(
    input: PathBuf,
    bitrate_kbps: u32,
    fps: Option<u32>,
    seconds: Option<u64>,
    unpaced: bool,
    low_power: bool,
    profile: H264ProfileChoice,
    rc_mode: H264RcChoice,
    keyint: Option<u32>,
    pipeline_tier: HwEncodeTier,
    out: Option<PathBuf>,
    measure_quality: bool,
    json: bool,
) -> Result<()> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let dump = Arc::new(Dump::read(&input)?);
    let target_fps = fps.unwrap_or(dump.fps).max(1);
    let h264_profile: H264Profile = profile.into();
    let h264_rc: H264RateControl = rc_mode.into();
    let keyframe_interval = keyint.unwrap_or(target_fps);
    let paced = !unpaced && seconds.is_some();
    let run_secs = seconds.unwrap_or(0);
    let target_frames: u64 = if paced && run_secs > 0 {
        run_secs.saturating_mul(target_fps as u64)
    } else {
        dump.n
    };
    let mut cfg = VaapiH264Config::new(dump.w, dump.h, target_fps, bitrate_kbps);
    cfg.profile = h264_profile;
    cfg.low_power = low_power;
    cfg.rc_mode = h264_rc;
    cfg.keyframe_interval = keyframe_interval;
    cfg.validate()?;

    let rapl0 = sample_rapl_package();
    let keep_h264 = out.is_some() || (measure_quality && pipeline_tier == HwEncodeTier::CpuUpload);
    let started = Instant::now();
    let frames_submitted: u64;
    let frames_encoded: u64;
    let mut total_bytes: usize = 0;
    let mut keyframes: u64 = 0;
    let mut keyframes_with_sps_pps: u64 = 0;
    let mut key_bytes: Vec<usize> = Vec::new();
    let mut inter_bytes: Vec<usize> = Vec::new();
    let mut saved_h264: Vec<u8> = Vec::new();
    let mut lats_ms: Vec<f64> = Vec::new();
    let tel: ChildTelemetry;
    let wall: Duration;

    match pipeline_tier {
        HwEncodeTier::CpuUpload => {
            let mut enc = VaapiH264Encoder::open(cfg)?;
            let pid = enc.child_pid();
            let mut stdin = enc.take_stdin().context("missing h264_vaapi stdin")?;
            let mut stdout = enc.take_stdout().context("missing h264_vaapi stdout")?;
            let (ts_tx, ts_rx) = std::sync::mpsc::channel::<Instant>();
            let reader = std::thread::spawn(move || -> Result<(Vec<holochain_moq_codec_av1::hw::vaapi_h264_encode::EncodedH264Packet>, Vec<f64>)> {
                let mut splitter = AnnexBAuSplitter::new();
                let mut chunk = vec![0u8; 64 * 1024];
                let mut pkts = Vec::new();
                let mut lat_out = Vec::new();
                loop {
                    match stdout.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            for p in splitter.push(&chunk[..n]) {
                                if let Ok(sent_at) = ts_rx.try_recv() {
                                    lat_out.push(sent_at.elapsed().as_secs_f64() * 1000.0);
                                }
                                pkts.push(p);
                            }
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                for p in splitter.finish() {
                    if let Ok(sent_at) = ts_rx.try_recv() {
                        lat_out.push(sent_at.elapsed().as_secs_f64() * 1000.0);
                    }
                    pkts.push(p);
                }
                Ok((pkts, lat_out))
            });

            let (stop_sampler, sampler) = spawn_child_sampler(pid);
            let period = Duration::from_micros(1_000_000 / target_fps as u64);
            let mut submitted = 0u64;
            let write_res: Result<()> = (|| {
                for i in 0..target_frames {
                    if paced {
                        let due = started + period * i as u32;
                        if let Some(wait) = due.checked_duration_since(Instant::now()) {
                            std::thread::sleep(wait);
                        }
                    }
                    let _ = ts_tx.send(Instant::now());
                    stdin.write_all(dump.frame(i))?;
                    submitted += 1;
                }
                Ok(())
            })();
            drop(ts_tx);
            drop(stdin);
            let finish_res = enc.finish();
            stop_sampler.store(true, std::sync::atomic::Ordering::Relaxed);
            let pkts_res = reader.join().expect("h264 reader thread panicked");
            tel = sampler.join().expect("sampler thread panicked");
            wall = started.elapsed();
            write_res?;
            finish_res?;
            let (pkts, lat_out) = pkts_res?;
            frames_submitted = submitted;
            frames_encoded = pkts.len() as u64;
            lats_ms = lat_out;
            for p in pkts {
                total_bytes += p.data.len();
                if p.key {
                    keyframes += 1;
                    if p.has_sps && p.has_pps {
                        keyframes_with_sps_pps += 1;
                    }
                    key_bytes.push(p.data.len());
                } else {
                    inter_bytes.push(p.data.len());
                }
                if keep_h264 {
                    saved_h264.extend_from_slice(&p.data);
                }
            }
        }
        HwEncodeTier::GpuSynthetic => {
            let device_path = verify_h264_vaapi_device(cfg.profile)?;
            let src_spec = format!(
                "testsrc2=size={}x{}:rate={}",
                cfg.width, cfg.height, cfg.fps
            );
            let frames_str = target_frames.to_string();
            let bitrate_str = format!("{}k", cfg.bitrate_kbps);
            let bufsize_str = format!("{}k", cfg.vbv_bufsize_kbps());
            let keyint_str = cfg.keyframe_interval.to_string();
            let lp_str = if cfg.low_power { "1" } else { "0" };
            let mut cmd = Command::new("ffmpeg");
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-vaapi_device",
                &device_path,
                "-f",
                "lavfi",
                "-i",
                &src_spec,
                "-frames:v",
                &frames_str,
                "-vf",
                "format=nv12,hwupload",
                "-c:v",
                "h264_vaapi",
                "-profile:v",
                cfg.profile.as_str(),
                "-low_power",
                lp_str,
                "-rc_mode",
                cfg.rc_mode.as_str(),
                "-b:v",
                &bitrate_str,
                "-maxrate",
                &bitrate_str,
                "-bufsize",
                &bufsize_str,
                "-bf",
                "0",
                "-g",
                &keyint_str,
                "-idr_interval",
                "0",
                "-aud",
                "1",
                "-bsf:v",
                "dump_extra=freq=keyframe",
                "-f",
                "h264",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .context("spawning ffmpeg gpu-synthetic h264_vaapi benchmark")?;
            let pid = child.id();
            let mut stdout = child.stdout.take().context("missing stdout")?;
            let (stop_sampler, sampler) = spawn_child_sampler(pid);
            let mut splitter = AnnexBAuSplitter::new();
            let mut chunk = vec![0u8; 64 * 1024];
            let mut pkts = Vec::new();
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => pkts.extend(splitter.push(&chunk[..n])),
                    Err(e) => return Err(e.into()),
                }
            }
            pkts.extend(splitter.finish());
            let status = child.wait()?;
            stop_sampler.store(true, std::sync::atomic::Ordering::Relaxed);
            tel = sampler.join().expect("sampler thread panicked");
            wall = started.elapsed();
            if !status.success() {
                let mut err = String::new();
                if let Some(mut se) = child.stderr.take() {
                    let _ = se.read_to_string(&mut err);
                }
                bail!(
                    "ffmpeg gpu-synthetic h264_vaapi failed ({status}): {}",
                    err.trim()
                );
            }
            frames_submitted = target_frames;
            frames_encoded = pkts.len() as u64;
            for p in pkts {
                total_bytes += p.data.len();
                if p.key {
                    keyframes += 1;
                    if p.has_sps && p.has_pps {
                        keyframes_with_sps_pps += 1;
                    }
                    key_bytes.push(p.data.len());
                } else {
                    inter_bytes.push(p.data.len());
                }
                if out.is_some() {
                    saved_h264.extend_from_slice(&p.data);
                }
            }
        }
    }

    let rapl_w = match (rapl0, sample_rapl_package()) {
        (Some(a), Some(b)) => rapl_watts(&a, &b),
        _ => None,
    };

    if let Some(ref o) = out {
        std::fs::write(o, &saved_h264)?;
    }

    let quality_opt = if measure_quality && pipeline_tier == HwEncodeTier::CpuUpload {
        Some(measure_h264_quality(
            &saved_h264,
            &dump,
            frames_encoded as usize,
        )?)
    } else {
        None
    };

    let dropped_frames = frames_submitted.saturating_sub(frames_encoded);
    let wall_s = wall.as_secs_f64().max(1e-9);
    let sustained_fps = frames_encoded as f64 / wall_s;
    let media_s = (frames_encoded.max(1) as f64) / (target_fps as f64);
    let actual_bitrate_kbps = (total_bytes as f64 * 8.0) / media_s / 1000.0;

    let (avg_opt, p50_opt, p95_opt, p99_opt, max_opt) = if lats_ms.is_empty() {
        (None, None, None, None, None)
    } else {
        let mut s = lats_ms.clone();
        s.sort_by(|a, b| a.total_cmp(b));
        let avg = s.iter().sum::<f64>() / s.len() as f64;
        (
            Some(avg),
            Some(pct(&s, 0.50)),
            Some(pct(&s, 0.95)),
            Some(pct(&s, 0.99)),
            s.last().copied(),
        )
    };
    let avg_kf = if key_bytes.is_empty() {
        0.0
    } else {
        key_bytes.iter().sum::<usize>() as f64 / key_bytes.len() as f64
    };
    let max_kf = key_bytes.iter().copied().max().unwrap_or(0);
    let avg_inter = if inter_bytes.is_empty() {
        0.0
    } else {
        inter_bytes.iter().sum::<usize>() as f64 / inter_bytes.len() as f64
    };

    let tier_str = match pipeline_tier {
        HwEncodeTier::CpuUpload => "cpu_upload",
        HwEncodeTier::GpuSynthetic => "gpu_synthetic",
    };
    let fields: Vec<(&str, String)> = vec![
        ("benchmark_scope", "\"offline_hw_h264_encode\"".into()),
        ("encoder", "\"h264_vaapi\"".into()),
        ("pipeline_tier", format!("\"{tier_str}\"")),
        ("hw_accelerated", "true".into()),
        ("low_power", low_power.to_string()),
        ("profile", format!("\"{}\"", h264_profile.as_str())),
        ("rc_mode", format!("\"{}\"", h264_rc.as_str())),
        (
            "input",
            format!("\"{}\"", input.file_name().unwrap().to_string_lossy()),
        ),
        ("width", dump.w.to_string()),
        ("height", dump.h.to_string()),
        ("target_fps", target_fps.to_string()),
        ("paced", paced.to_string()),
        ("keyframe_interval", keyframe_interval.to_string()),
        ("target_bitrate_kbps", bitrate_kbps.to_string()),
        ("actual_bitrate_kbps", format!("{actual_bitrate_kbps:.1}")),
        ("frames_submitted", frames_submitted.to_string()),
        ("frames_encoded", frames_encoded.to_string()),
        ("dropped_frames", dropped_frames.to_string()),
        ("wall_seconds", format!("{wall_s:.3}")),
        ("sustained_fps", format!("{sustained_fps:.2}")),
        (
            "encode_avg_ms",
            avg_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_p50_ms",
            p50_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_p95_ms",
            p95_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_p99_ms",
            p99_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_max_ms",
            max_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("cpu_percent_steady", format!("{:.1}", tel.cpu_steady)),
        ("cpu_percent_total", format!("{:.1}", tel.cpu_total)),
        ("cpu_cores", cpu_count().to_string()),
        (
            "gpu_video_engine_percent",
            tel.gpu_video_pct
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "gpu_render_engine_percent",
            tel.gpu_render_pct
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("rss_mb", format!("{:.1}", tel.rss_max as f64 / 1_048_576.0)),
        (
            "rapl_watts",
            rapl_w
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("total_bytes", total_bytes.to_string()),
        ("keyframes", keyframes.to_string()),
        ("keyframes_with_sps_pps", keyframes_with_sps_pps.to_string()),
        ("avg_keyframe_bytes", format!("{avg_kf:.0}")),
        ("max_keyframe_bytes", max_kf.to_string()),
        ("avg_interframe_bytes", format!("{avg_inter:.0}")),
        (
            "psnr_y",
            quality_opt
                .map(|q| format!("{:.2}", q.0))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_u",
            quality_opt
                .map(|q| format!("{:.2}", q.1))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_v",
            quality_opt
                .map(|q| format!("{:.2}", q.2))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "ssim_y",
            quality_opt
                .map(|q| format!("{:.4}", q.3))
                .unwrap_or_else(|| "null".into()),
        ),
    ];

    if json {
        let body: Vec<String> = fields
            .iter()
            .map(|(k, v)| format!("\"{k}\": {v}"))
            .collect();
        println!("{{{}}}", body.join(", "));
    } else {
        println!(
            "hw-encode-bench: h264_vaapi ({}x{} @ {target_fps} fps, low_power={low_power}, tier={tier_str})",
            dump.w, dump.h
        );
        for (k, v) in &fields {
            println!("  {k} = {}", v.trim_matches('"'));
        }
    }
    Ok(())
}

/// Measure full-colour Y/U/V PSNR, Y SSIM, and contract validity for an AV1 `.frames` stream
/// via `rav1d` `decode_i420`.
fn measure_av1_frames_quality(
    objs: &[(bool, Vec<u8>)],
    dump: &Dump,
) -> Result<(f64, f64, f64, f64, usize, usize)> {
    let mut dec = Decoder::new()?;
    let ys = dump.w * dump.h;
    let cs = (dump.w / 2) * (dump.h / 2);
    let (mut sy, mut su, mut sv, mut sssim, mut count, mut valid_aus) =
        (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0usize, 0usize);
    for (_, payload) in objs {
        if validate_access_unit(payload).is_ok() {
            valid_aus += 1;
        }
        for frame in dec.decode_i420(payload)? {
            let ref_f = dump.frame(count as u64);
            sy += psnr_from_mse(plane_mse(&ref_f[..ys], &frame.y));
            su += psnr_from_mse(plane_mse(&ref_f[ys..ys + cs], &frame.u));
            sv += psnr_from_mse(plane_mse(&ref_f[ys + cs..ys + cs * 2], &frame.v));
            sssim += ssim(&ref_f[..ys], &frame.y, dump.w, dump.h);
            count += 1;
        }
    }
    ensure!(count > 0, "rav1d decoded zero frames from SVT-AV1 stream");
    let n = count as f64;
    Ok((sy / n, su / n, sv / n, sssim / n, valid_aus, count))
}

#[allow(clippy::too_many_arguments)]
fn svt4_bench(
    svt_app: PathBuf,
    input: PathBuf,
    preset: i8,
    bitrate_kbps: Option<u32>,
    crf: Option<u32>,
    rtc: bool,
    scm: Option<u8>,
    lp: u32,
    fps: Option<u32>,
    seconds: Option<u64>,
    unpaced: bool,
    keyint: Option<u32>,
    out: Option<PathBuf>,
    measure_quality: bool,
    json: bool,
) -> Result<()> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let dump = Arc::new(Dump::read(&input)?);
    let target_fps = fps.unwrap_or(dump.fps).max(1);
    let keyframe_interval = keyint.unwrap_or(target_fps);
    let paced = !unpaced && seconds.is_some();
    let run_secs = seconds.unwrap_or(0);
    let target_frames: u64 = if paced && run_secs > 0 {
        run_secs.saturating_mul(target_fps as u64)
    } else {
        dump.n
    };
    let lib_dir = svt_app
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let ld_path = match std::env::var("LD_LIBRARY_PATH") {
        Ok(existing) if !existing.is_empty() => format!("{}:{existing}", lib_dir.display()),
        _ => lib_dir.display().to_string(),
    };

    let mut cmd = Command::new("stdbuf");
    cmd.env("LD_LIBRARY_PATH", ld_path);
    cmd.arg("-o0").arg(&svt_app);
    cmd.args([
        "--progress",
        "0",
        "-i",
        "stdin",
        "-b",
        "stdout",
        "-w",
        &dump.w.to_string(),
        "-h",
        &dump.h.to_string(),
        "--fps-num",
        &target_fps.to_string(),
        "--fps-denom",
        "1",
        "--preset",
        &preset.to_string(),
        "--keyint",
        &keyframe_interval.to_string(),
        "--irefresh-type",
        "2",
        "--lookahead",
        "0",
        "--pred-struct",
        "1",
        "--lp",
        &lp.to_string(),
    ]);
    if rtc {
        cmd.args(["--rtc", "1"]);
    } else {
        cmd.args(["--rtc", "0"]);
    }
    if let Some(level) = scm {
        cmd.args(["--scm", &level.to_string()]);
    }
    if let Some(kbps) = bitrate_kbps {
        ensure!(kbps > 0, "bitrate_kbps must be > 0");
        cmd.args(["--rc", "2", "--tbr", &kbps.to_string()]);
    } else {
        let q = crf.unwrap_or(35);
        cmd.args(["--rc", "0", "--crf", &q.to_string()]);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let rapl0 = sample_rapl_package();
    let started = Instant::now();
    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawning stdbuf -o0 {}", svt_app.display()))?;
    let pid = child.id();
    let mut stdin = child.stdin.take().context("missing svt4 stdin")?;
    let mut stdout = child.stdout.take().context("missing svt4 stdout")?;
    let (ts_tx, ts_rx) = std::sync::mpsc::channel::<Instant>();

    let reader = std::thread::spawn(move || -> Result<(Vec<(bool, Vec<u8>)>, Vec<f64>)> {
        let mut hdr = [0u8; 32];
        stdout
            .read_exact(&mut hdr)
            .context("reading IVF stream header")?;
        ensure!(&hdr[0..4] == b"DKIF", "invalid IVF magic from SvtAv1EncApp");
        let mut out_objs = Vec::new();
        let mut lat_out = Vec::new();
        let mut fhdr = [0u8; 12];
        loop {
            match stdout.read(&mut fhdr[..1]) {
                Ok(0) => break,
                Ok(1) => {}
                Ok(_) => unreachable!(),
                Err(e) => return Err(e.into()),
            }
            stdout.read_exact(&mut fhdr[1..])?;
            let sz = u32::from_le_bytes(fhdr[0..4].try_into().unwrap()) as usize;
            let mut payload = vec![0u8; sz];
            stdout.read_exact(&mut payload)?;
            if let Ok(sent_at) = ts_rx.try_recv() {
                lat_out.push(sent_at.elapsed().as_secs_f64() * 1000.0);
            }
            let key = header_is_key(&payload);
            out_objs.push((key, payload));
        }
        Ok((out_objs, lat_out))
    });

    let (stop_sampler, sampler) = spawn_child_sampler(pid);
    let period = Duration::from_micros(1_000_000 / target_fps as u64);
    let mut frames_submitted = 0u64;
    let write_res: Result<()> = (|| {
        for i in 0..target_frames {
            if paced {
                let due = started + period * i as u32;
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
            let _ = ts_tx.send(Instant::now());
            stdin.write_all(dump.frame(i))?;
            frames_submitted += 1;
        }
        Ok(())
    })();
    drop(ts_tx);
    drop(stdin);
    let status = child.wait()?;
    stop_sampler.store(true, std::sync::atomic::Ordering::Relaxed);
    let read_res = reader.join().expect("svt4 reader thread panicked");
    let tel = sampler.join().expect("sampler thread panicked");
    let wall = started.elapsed();
    write_res?;
    if !status.success() {
        let mut err = String::new();
        if let Some(mut se) = child.stderr.take() {
            let _ = se.read_to_string(&mut err);
        }
        bail!("SvtAv1EncApp exited with {status}: {}", err.trim());
    }
    let (objs, lats_ms) = read_res?;
    let rapl_w = match (rapl0, sample_rapl_package()) {
        (Some(a), Some(b)) => rapl_watts(&a, &b),
        _ => None,
    };

    if let Some(ref o) = out {
        write_stream(o, &objs)?;
    }
    let quality_opt = if measure_quality {
        Some(measure_av1_frames_quality(&objs, &dump)?)
    } else {
        None
    };

    let frames_encoded = objs.len() as u64;
    let dropped_frames = frames_submitted.saturating_sub(frames_encoded);
    let total_bytes: usize = objs.iter().map(|(_, p)| p.len()).sum();
    let key_bytes: Vec<usize> = objs
        .iter()
        .filter(|(k, _)| *k)
        .map(|(_, p)| p.len())
        .collect();
    let inter_bytes: Vec<usize> = objs
        .iter()
        .filter(|(k, _)| !*k)
        .map(|(_, p)| p.len())
        .collect();
    let wall_s = wall.as_secs_f64().max(1e-9);
    let sustained_fps = frames_encoded as f64 / wall_s;
    let media_s = (frames_encoded.max(1) as f64) / (target_fps as f64);
    let actual_bitrate_kbps = (total_bytes as f64 * 8.0) / media_s / 1000.0;

    let (avg_opt, p50_opt, p95_opt, p99_opt, max_opt) = if lats_ms.is_empty() {
        (None, None, None, None, None)
    } else {
        let mut s = lats_ms.clone();
        s.sort_by(|a, b| a.total_cmp(b));
        let avg = s.iter().sum::<f64>() / s.len() as f64;
        (
            Some(avg),
            Some(pct(&s, 0.50)),
            Some(pct(&s, 0.95)),
            Some(pct(&s, 0.99)),
            s.last().copied(),
        )
    };
    let avg_kf = if key_bytes.is_empty() {
        0.0
    } else {
        key_bytes.iter().sum::<usize>() as f64 / key_bytes.len() as f64
    };
    let max_kf = key_bytes.iter().copied().max().unwrap_or(0);
    let avg_inter = if inter_bytes.is_empty() {
        0.0
    } else {
        inter_bytes.iter().sum::<usize>() as f64 / inter_bytes.len() as f64
    };

    let fields: Vec<(&str, String)> = vec![
        ("benchmark_scope", "\"offline_svt4_encode\"".into()),
        ("encoder", "\"svt-av1-4.3.0\"".into()),
        ("hw_accelerated", "false".into()),
        ("preset", preset.to_string()),
        ("rtc", rtc.to_string()),
        (
            "scm",
            scm.map(|v| v.to_string()).unwrap_or_else(|| "null".into()),
        ),
        ("level_of_parallelism", lp.to_string()),
        (
            "input",
            format!("\"{}\"", input.file_name().unwrap().to_string_lossy()),
        ),
        ("width", dump.w.to_string()),
        ("height", dump.h.to_string()),
        ("target_fps", target_fps.to_string()),
        ("paced", paced.to_string()),
        ("keyframe_interval", keyframe_interval.to_string()),
        (
            "target_bitrate_kbps",
            bitrate_kbps
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "crf",
            if bitrate_kbps.is_some() {
                "null".into()
            } else {
                crf.unwrap_or(35).to_string()
            },
        ),
        ("actual_bitrate_kbps", format!("{actual_bitrate_kbps:.1}")),
        ("frames_submitted", frames_submitted.to_string()),
        ("frames_encoded", frames_encoded.to_string()),
        ("dropped_frames", dropped_frames.to_string()),
        ("wall_seconds", format!("{wall_s:.3}")),
        ("sustained_fps", format!("{sustained_fps:.2}")),
        (
            "encode_avg_ms",
            avg_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_p50_ms",
            p50_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_p95_ms",
            p95_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_p99_ms",
            p99_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "encode_max_ms",
            max_opt
                .map(|v| format!("{v:.3}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("cpu_percent_steady", format!("{:.1}", tel.cpu_steady)),
        ("cpu_percent_total", format!("{:.1}", tel.cpu_total)),
        ("cpu_cores", cpu_count().to_string()),
        ("rss_mb", format!("{:.1}", tel.rss_max as f64 / 1_048_576.0)),
        (
            "rapl_watts",
            rapl_w
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "null".into()),
        ),
        ("total_bytes", total_bytes.to_string()),
        ("keyframes", key_bytes.len().to_string()),
        ("avg_keyframe_bytes", format!("{avg_kf:.0}")),
        ("max_keyframe_bytes", max_kf.to_string()),
        ("avg_interframe_bytes", format!("{avg_inter:.0}")),
        (
            "valid_access_units",
            quality_opt
                .map(|q| q.4.to_string())
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_y",
            quality_opt
                .map(|q| format!("{:.2}", q.0))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_u",
            quality_opt
                .map(|q| format!("{:.2}", q.1))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "psnr_v",
            quality_opt
                .map(|q| format!("{:.2}", q.2))
                .unwrap_or_else(|| "null".into()),
        ),
        (
            "ssim_y",
            quality_opt
                .map(|q| format!("{:.4}", q.3))
                .unwrap_or_else(|| "null".into()),
        ),
    ];

    if json {
        let body: Vec<String> = fields
            .iter()
            .map(|(k, v)| format!("\"{k}\": {v}"))
            .collect();
        println!("{{{}}}", body.join(", "));
    } else {
        println!(
            "svt4-bench: SVT-AV1 v4.3.0 ({}x{} @ {target_fps} fps, preset={preset}, rtc={rtc})",
            dump.w, dump.h
        );
        for (k, v) in &fields {
            println!("  {k} = {}", v.trim_matches('"'));
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    // Release builds refuse to run with SSLKEYLOGFILE set (TLS secrets would reach disk).
    holochain_moq_realtime::quic_transport::refuse_if_sslkeylogfile_set()?;
    match Cli::parse().cmd {
        Cmd::HwProbe { json } => hw_probe_cmd(json),
        Cmd::DecodeBench {
            stream,
            reference,
            decoder,
            threads,
            fps,
            seconds,
            unpaced,
            no_readback,
            full_color,
            compare_rav1d,
            json,
        } => decode_bench(
            stream,
            reference,
            decoder,
            threads,
            fps,
            seconds,
            unpaced,
            no_readback,
            full_color,
            compare_rav1d,
            json,
        ),
        Cmd::Dump {
            source,
            file,
            width,
            height,
            fps,
            frames,
            out,
        } => dump(source, file, width, height, fps, frames, out).await,
        Cmd::Rav1e {
            input,
            fps,
            unpaced,
            seconds,
            quantizer,
            bitrate_kbps,
            threads,
            tiles,
            encoder,
            in_flight,
            lp,
            keyint,
            request_keys_every,
            out,
            json,
        } => {
            let pipe = Pipe {
                encoder,
                in_flight,
                lp,
                keyint,
                request_keys_every,
            };
            rav1e(
                input,
                fps,
                unpaced,
                seconds,
                quantizer,
                bitrate_kbps,
                threads,
                tiles,
                pipe,
                out,
                json,
            )
            .await
        }
        Cmd::Svt {
            input,
            fps,
            paced,
            seconds,
            preset,
            crf,
            bitrate_kbps,
            lp,
            keyint,
            intra_period,
            force_at,
            frames,
            out,
            json,
        } => svt_probe(
            input,
            fps,
            paced,
            seconds,
            preset,
            crf,
            bitrate_kbps,
            lp,
            keyint,
            intra_period,
            force_at,
            frames,
            out,
            json,
        ),
        Cmd::Quality {
            input,
            stream,
            dump_frame,
            dump_dir,
        } => quality(input, stream, dump_frame, dump_dir),
        Cmd::HwEncodeBench {
            input,
            bitrate_kbps,
            fps,
            seconds,
            unpaced,
            low_power,
            profile,
            rc_mode,
            keyint,
            pipeline_tier,
            out,
            measure_quality,
            json,
        } => hw_encode_bench(
            input,
            bitrate_kbps,
            fps,
            seconds,
            unpaced,
            low_power,
            profile,
            rc_mode,
            keyint,
            pipeline_tier,
            out,
            measure_quality,
            json,
        ),
        Cmd::Svt4Bench {
            svt_app,
            input,
            preset,
            bitrate_kbps,
            crf,
            rtc,
            scm,
            lp,
            fps,
            seconds,
            unpaced,
            keyint,
            out,
            measure_quality,
            json,
        } => svt4_bench(
            svt_app,
            input,
            preset,
            bitrate_kbps,
            crf,
            rtc,
            scm,
            lp,
            fps,
            seconds,
            unpaced,
            keyint,
            out,
            measure_quality,
            json,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dump_of(w: usize, h: usize, n: u64) -> Dump {
        let fl = w * h * 3 / 2;
        let mut frames = vec![];
        for i in 0..n {
            frames.extend(std::iter::repeat(i as u8).take(fl));
        }
        Dump {
            w,
            h,
            fps: 15,
            frames,
            n,
        }
    }

    #[test]
    fn psnr_of_identical_frames_is_capped_and_known_mse_matches_the_formula() {
        assert_eq!(psnr_from_mse(0.0), 100.0);
        // mse 1.0 -> 10*log10(255^2) = 48.13 dB
        assert!((psnr_from_mse(1.0) - 48.1308).abs() < 1e-3);
    }

    #[test]
    fn ssim_is_one_for_identical_and_lower_for_different_frames() {
        let (w, h) = (32, 32);
        let a: Vec<u8> = (0..w * h).map(|i| (i * 7 % 251) as u8).collect();
        assert!((ssim(&a, &a, w, h) - 1.0).abs() < 1e-12);
        let b: Vec<u8> = a.iter().map(|v| 255 - v).collect();
        assert!(ssim(&a, &b, w, h) < 0.5);
    }

    #[test]
    fn stream_files_round_trip() {
        let dir = std::env::temp_dir().join(format!("av1cpubench-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("s.frames");
        let frames = vec![
            (true, vec![1u8, 2, 3]),
            (false, vec![]),
            (false, vec![9u8; 300]),
        ];
        write_stream(&p, &frames).unwrap();
        assert_eq!(read_stream(&p).unwrap(), frames);
        std::fs::write(&p, [1u8, 200, 0, 0, 0, 1]).unwrap(); // claims 200 bytes, has 1
        assert!(
            read_stream(&p).is_err(),
            "a truncated stream must be an error"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dump_frames_loop_and_keep_order() {
        let d = dump_of(4, 4, 3);
        assert_eq!(d.frame(0)[0], 0);
        assert_eq!(d.frame(2)[0], 2);
        assert_eq!(
            d.frame(3)[0],
            0,
            "frame 3 of a 3-frame dump is frame 0 again"
        );
    }

    #[tokio::test]
    async fn replay_source_yields_each_frame_once_in_order_with_media_timestamps() {
        let mut r = Replay {
            dump: Arc::new(dump_of(4, 4, 3)),
            idx: 0,
            limit: None,
            pace: None,
            next: None,
            fps: 15,
        };
        for i in 0..3u64 {
            let f = r.next_frame().await.unwrap().unwrap();
            assert_eq!((f.sequence, f.y[0]), (i, i as u8));
            assert_eq!(f.capture_timestamp_ms, i * 1000 / 15);
            f.validate().unwrap();
        }
        assert!(r.next_frame().await.unwrap().is_none());
    }

    #[test]
    fn obu_types_reads_low_overhead_units() {
        // temporal delimiter (type 2, has_size, size 0), then a sequence header (type 1, size 1)
        let tu = [0x12u8, 0x00, 0x0A, 0x01, 0xFF];
        assert_eq!(
            obu_types(&tu),
            vec![OBU_TEMPORAL_DELIMITER, OBU_SEQUENCE_HEADER]
        );
    }
}
