//! Validated streaming quality configuration, capability probing, and effective
//! settings reporting for `holochain-moq-app-web`.
//!
//! All validation runs BEFORE acquiring the `App` lock or calling `App::choose_share()`,
//! so invalid settings return HTTP 400 cleanly without reserving the publisher or launching
//! the system screen picker.

use crate::config::SyntheticProfile;
use holochain_moq_codec_av1::{
    svt::{SvtLibrary, MAX_IN_FLIGHT},
    Av1Config, EncoderKind, DEFAULT_MAX_THREADS, DEFAULT_RAV1E_SPEED_PRESET, DEFAULT_TILES,
    MAX_RAV1E_SPEED_PRESET,
};
use serde::{Deserialize, Serialize};

pub const MIN_WIDTH: u32 = 64;
pub const MAX_WIDTH: u32 = 3840;
pub const MIN_HEIGHT: u32 = 64;
pub const MAX_HEIGHT: u32 = 2160;
pub const MIN_FPS: u32 = 1;
pub const MAX_CORE_FPS: u32 = 30;
pub const MAX_EXPLORATORY_FPS: u32 = 60;
pub const MIN_KEYFRAME_MS: u64 = 100;
pub const MAX_KEYFRAME_MS: u64 = 10_000;
pub const MIN_KEYFRAME_FRAMES: u64 = 1;
pub const MAX_KEYFRAME_FRAMES: u64 = 600;
pub const MAX_TILES: usize = 16;
pub const MAX_RAW_QUEUE_CAPACITY: usize = 16;

pub const DEFAULT_WIDTH: u32 = 1280;
pub const DEFAULT_HEIGHT: u32 = 720;
pub const DEFAULT_FPS: u32 = 15;
pub const DEFAULT_KEYFRAME_INTERVAL_FRAMES: u64 = 5;
pub const DEFAULT_RAV1E_QUANTIZER: usize = 60;
pub const DEFAULT_SVT_PRESET: i8 = 10;
pub const DEFAULT_SVT_CRF: u32 = 35;
pub const DEFAULT_RAW_QUEUE_CAPACITY: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamProfileId {
    LowBandwidth,
    Standard,
    Smooth,
    HighQuality,
    HighPerformance,
}

impl StreamProfileId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LowBandwidth => "low_bandwidth",
            Self::Standard => "standard",
            Self::Smooth => "smooth",
            Self::HighQuality => "high_quality",
            Self::HighPerformance => "high_performance",
        }
    }

    pub fn spec(self) -> StreamProfileView {
        match self {
            Self::LowBandwidth => StreamProfileView {
                id: "low_bandwidth",
                label: "Low bandwidth (360p15)",
                width: 640,
                height: 360,
                fps: 15,
                exploratory: false,
            },
            Self::Standard => StreamProfileView {
                id: "standard",
                label: "Standard (720p15)",
                width: 1280,
                height: 720,
                fps: 15,
                exploratory: false,
            },
            Self::Smooth => StreamProfileView {
                id: "smooth",
                label: "Smooth (720p30)",
                width: 1280,
                height: 720,
                fps: 30,
                exploratory: false,
            },
            Self::HighQuality => StreamProfileView {
                id: "high_quality",
                label: "High quality (1080p30)",
                width: 1920,
                height: 1080,
                fps: 30,
                exploratory: false,
            },
            Self::HighPerformance => StreamProfileView {
                id: "high_performance",
                label: "High performance (1080p60 — exploratory)",
                width: 1920,
                height: 1080,
                fps: 60,
                exploratory: true,
            },
        }
    }

    pub fn all() -> [Self; 5] {
        [
            Self::LowBandwidth,
            Self::Standard,
            Self::Smooth,
            Self::HighQuality,
            Self::HighPerformance,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderBackend {
    Rav1e,
    SvtAv1,
}

impl EncoderBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rav1e => "rav1e",
            Self::SvtAv1 => "svt_av1",
        }
    }
}

/// Optional streaming quality parameters on `POST /api/share`.
/// Unknown fields are rejected so typos never silently degrade to defaults.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamConfigRequest {
    pub profile: Option<StreamProfileId>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub encoder: Option<EncoderBackend>,
    pub preset: Option<i8>,
    pub quality: Option<u32>,
    pub keyframe_interval_ms: Option<u64>,
    pub keyframe_interval_frames: Option<u64>,
    pub threads: Option<usize>,
    pub tiles: Option<usize>,
    pub in_flight: Option<usize>,
    pub raw_queue_capacity: Option<usize>,
    #[serde(default)]
    pub allow_exploratory: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StreamProfileView {
    pub id: &'static str,
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub exploratory: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EncoderCapabilityView {
    pub id: &'static str,
    pub label: &'static str,
    pub available: bool,
    pub version: Option<String>,
    pub reason: Option<String>,
    pub preset_min: i8,
    pub preset_max: i8,
    pub default_preset: i8,
    pub quality_mode: &'static str,
    pub quality_min: u32,
    pub quality_max: u32,
    pub default_quality: u32,
    pub supports_tiles: bool,
    pub supports_in_flight: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StreamLimitsView {
    pub min_width: u32,
    pub max_width: u32,
    pub width_step: u32,
    pub min_height: u32,
    pub max_height: u32,
    pub height_step: u32,
    pub min_fps: u32,
    pub max_core_fps: u32,
    pub max_exploratory_fps: u32,
    pub min_keyframe_ms: u64,
    pub max_keyframe_ms: u64,
    pub min_keyframe_frames: u64,
    pub max_keyframe_frames: u64,
    pub default_keyframe_frames: u64,
    pub max_threads: usize,
    pub default_threads: usize,
    pub max_tiles: usize,
    pub default_tiles: usize,
    pub max_in_flight: usize,
    pub max_raw_queue_capacity: usize,
    pub default_raw_queue_capacity: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StreamCapabilitiesView {
    pub default_profile: &'static str,
    pub default_encoder: &'static str,
    pub profiles: Vec<StreamProfileView>,
    pub encoders: Vec<EncoderCapabilityView>,
    /// The values `POST /api/share` takes as `source` on this host.
    pub video_sources: Vec<&'static str>,
    /// The values `POST /api/share` takes as `sound` on this host.
    pub sound_sources: Vec<&'static str>,
    pub limits: StreamLimitsView,
}

/// Non-sensitive effective streaming configuration reported in `GET /api/state`
/// (`share.effective_config`) and `GET /api/diagnostics` (`effective_config`).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EffectiveStreamConfigView {
    pub profile: String,
    pub source: &'static str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub encoder: &'static str,
    pub encoder_version: Option<String>,
    pub preset: i8,
    pub quality_mode: &'static str,
    pub quality_value: u32,
    pub keyframe_interval_frames: u64,
    pub keyframe_interval_ms: u64,
    pub threads: usize,
    pub tiles: Option<usize>,
    pub in_flight: usize,
    pub raw_queue_capacity: usize,
    pub exploratory: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedStreamConfig {
    pub source: &'static str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub av1: Av1Config,
    pub effective: EffectiveStreamConfigView,
}

/// Runtime probe of available encoders and host CPU limits.
#[derive(Debug, Clone)]
pub struct HostCapabilities {
    pub cpu_cores: usize,
    pub svt_version: Option<String>,
    pub svt_error: Option<String>,
}

impl HostCapabilities {
    pub fn probe() -> Self {
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);
        match SvtLibrary::load() {
            Ok(lib) => Self {
                cpu_cores,
                svt_version: Some(lib.version().to_string()),
                svt_error: None,
            },
            Err(e) => Self {
                cpu_cores,
                svt_version: None,
                svt_error: Some(format!("{e:#}")),
            },
        }
    }

    pub fn view(&self) -> StreamCapabilitiesView {
        let default_threads = self.cpu_cores.clamp(1, DEFAULT_MAX_THREADS);
        StreamCapabilitiesView {
            default_profile: StreamProfileId::Standard.as_str(),
            default_encoder: EncoderBackend::Rav1e.as_str(),
            profiles: StreamProfileId::all()
                .into_iter()
                .map(StreamProfileId::spec)
                .collect(),
            encoders: vec![
                EncoderCapabilityView {
                    id: EncoderBackend::Rav1e.as_str(),
                    label: "rav1e (pure Rust AV1 — default)",
                    available: true,
                    version: Some("0.8.1".into()),
                    reason: None,
                    preset_min: 0,
                    preset_max: MAX_RAV1E_SPEED_PRESET as i8,
                    default_preset: DEFAULT_RAV1E_SPEED_PRESET as i8,
                    quality_mode: "quantizer",
                    quality_min: 0,
                    quality_max: 255,
                    default_quality: DEFAULT_RAV1E_QUANTIZER as u32,
                    supports_tiles: true,
                    supports_in_flight: false,
                },
                EncoderCapabilityView {
                    id: EncoderBackend::SvtAv1.as_str(),
                    label: "SVT-AV1 (native C runtime)",
                    available: self.svt_version.is_some(),
                    version: self.svt_version.clone(),
                    reason: self.svt_error.clone(),
                    preset_min: 0,
                    preset_max: 13,
                    default_preset: DEFAULT_SVT_PRESET,
                    quality_mode: "crf",
                    quality_min: 1,
                    quality_max: 63,
                    default_quality: DEFAULT_SVT_CRF,
                    supports_tiles: false,
                    supports_in_flight: true,
                },
            ],
            // The camera backend uses V4L2.
            video_sources: if cfg!(target_os = "linux") {
                vec!["screen", "camera", "synthetic"]
            } else {
                vec!["screen", "synthetic"]
            },
            // The microphone backend uses ALSA.
            sound_sources: if cfg!(target_os = "linux") {
                vec!["none", "microphone"]
            } else {
                vec!["none"]
            },
            limits: StreamLimitsView {
                min_width: MIN_WIDTH,
                max_width: MAX_WIDTH,
                width_step: 8,
                min_height: MIN_HEIGHT,
                max_height: MAX_HEIGHT,
                height_step: 2,
                min_fps: MIN_FPS,
                max_core_fps: MAX_CORE_FPS,
                max_exploratory_fps: MAX_EXPLORATORY_FPS,
                min_keyframe_ms: MIN_KEYFRAME_MS,
                max_keyframe_ms: MAX_KEYFRAME_MS,
                min_keyframe_frames: MIN_KEYFRAME_FRAMES,
                max_keyframe_frames: MAX_KEYFRAME_FRAMES,
                default_keyframe_frames: DEFAULT_KEYFRAME_INTERVAL_FRAMES,
                max_threads: self.cpu_cores,
                default_threads,
                max_tiles: MAX_TILES,
                default_tiles: DEFAULT_TILES,
                max_in_flight: MAX_IN_FLIGHT,
                max_raw_queue_capacity: MAX_RAW_QUEUE_CAPACITY,
                default_raw_queue_capacity: DEFAULT_RAW_QUEUE_CAPACITY,
            },
        }
    }
}

pub fn validate_source_name(source: &str) -> Result<&'static str, String> {
    match source {
        "screen" => Ok("screen"),
        "camera" => Ok("camera"),
        "synthetic" => Ok("synthetic"),
        other => Err(format!(
            "unrecognized source {other:?} (expected \"screen\", \"camera\" or \"synthetic\")"
        )),
    }
}

/// Resolve and validate a `POST /api/share` streaming configuration against host capabilities.
///
/// When `req` is `None`, preserves exact baseline defaults (`1280x720@15`, or `320x180@15`
/// when `synthetic_profile == Compact` and `source == "synthetic"`), `rav1e` (or `EncoderKind::from_env()`),
/// `keyframe_interval = 5` (333 ms).
pub fn resolve_stream_config(
    source_raw: &str,
    req: Option<&StreamConfigRequest>,
    synthetic_profile: SyntheticProfile,
    caps: &HostCapabilities,
) -> Result<ResolvedStreamConfig, String> {
    let source = validate_source_name(source_raw)?;
    let req = req.cloned().unwrap_or_default();

    // Determine base resolution & FPS from profile or defaults.
    let (base_width, base_height, base_fps, base_profile_name, base_exploratory) =
        if let Some(profile) = req.profile {
            let spec = profile.spec();
            (
                spec.width,
                spec.height,
                spec.fps,
                spec.id.to_string(),
                spec.exploratory,
            )
        } else if source == "synthetic"
            && matches!(synthetic_profile, SyntheticProfile::Compact)
            && req.width.is_none()
            && req.height.is_none()
            && req.fps.is_none()
        {
            (320, 180, DEFAULT_FPS, "compact".to_string(), false)
        } else {
            (
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                DEFAULT_FPS,
                StreamProfileId::Standard.as_str().to_string(),
                false,
            )
        };

    let width = req.width.unwrap_or(base_width);
    let height = req.height.unwrap_or(base_height);
    let fps = req.fps.unwrap_or(base_fps);

    // Validate dimensions (must satisfy both GStreamer I420 alignment and SVT-AV1 >= 64x64).
    if width < MIN_WIDTH || width > MAX_WIDTH || width % 8 != 0 {
        return Err(format!(
            "invalid width {width}: must be between {MIN_WIDTH} and {MAX_WIDTH} and a multiple of 8"
        ));
    }
    if height < MIN_HEIGHT || height > MAX_HEIGHT || height % 2 != 0 {
        return Err(format!(
            "invalid height {height}: must be between {MIN_HEIGHT} and {MAX_HEIGHT} and even"
        ));
    }
    if fps < MIN_FPS || fps > MAX_EXPLORATORY_FPS {
        return Err(format!(
            "invalid fps {fps}: must be between {MIN_FPS} and {MAX_EXPLORATORY_FPS}"
        ));
    }

    let exploratory = base_exploratory || fps > MAX_CORE_FPS;
    if exploratory && !req.allow_exploratory {
        return Err(format!(
            "configuration {width}x{height}@{fps} is exploratory (> {MAX_CORE_FPS} FPS); set allow_exploratory: true to opt in"
        ));
    }

    let profile_label = if req.width.is_some() || req.height.is_some() || req.fps.is_some() {
        "custom".to_string()
    } else {
        base_profile_name
    };

    // Resolve encoder backend.
    let env_encoder = EncoderKind::from_env();
    let backend = match req.encoder {
        Some(b) => b,
        None => match env_encoder {
            EncoderKind::Rav1e => EncoderBackend::Rav1e,
            EncoderKind::SvtAv1 { .. } => EncoderBackend::SvtAv1,
        },
    };

    if backend == EncoderBackend::SvtAv1 && caps.svt_version.is_none() {
        let detail = caps
            .svt_error
            .as_deref()
            .unwrap_or("libSvtAv1Enc.so.2 not found");
        return Err(format!(
            "encoder \"svt_av1\" is not available on this host: {detail}"
        ));
    }

    // Validate keyframe interval (mutually exclusive ms vs frames).
    if req.keyframe_interval_ms.is_some() && req.keyframe_interval_frames.is_some() {
        return Err(
            "specify either keyframe_interval_ms or keyframe_interval_frames, not both".into(),
        );
    }
    let keyframe_interval_frames = if let Some(frames) = req.keyframe_interval_frames {
        if !(MIN_KEYFRAME_FRAMES..=MAX_KEYFRAME_FRAMES).contains(&frames) {
            return Err(format!(
                "invalid keyframe_interval_frames {frames}: must be between {MIN_KEYFRAME_FRAMES} and {MAX_KEYFRAME_FRAMES}"
            ));
        }
        frames
    } else if let Some(ms) = req.keyframe_interval_ms {
        if !(MIN_KEYFRAME_MS..=MAX_KEYFRAME_MS).contains(&ms) {
            return Err(format!(
                "invalid keyframe_interval_ms {ms}: must be between {MIN_KEYFRAME_MS} and {MAX_KEYFRAME_MS}"
            ));
        }
        let computed = ((ms as f64 * fps as f64) / 1000.0).round() as u64;
        computed.clamp(MIN_KEYFRAME_FRAMES, MAX_KEYFRAME_FRAMES)
    } else if fps == DEFAULT_FPS {
        DEFAULT_KEYFRAME_INTERVAL_FRAMES
    } else {
        // Keep the same ~333 ms default cadence scaled to fps unless overridden.
        ((333.333 * fps as f64) / 1000.0)
            .round()
            .clamp(MIN_KEYFRAME_FRAMES as f64, MAX_KEYFRAME_FRAMES as f64) as u64
    };
    let keyframe_interval_ms = (keyframe_interval_frames * 1000) / fps as u64;

    let raw_queue_capacity = req.raw_queue_capacity.unwrap_or(DEFAULT_RAW_QUEUE_CAPACITY);
    if !(1..=MAX_RAW_QUEUE_CAPACITY).contains(&raw_queue_capacity) {
        return Err(format!(
            "invalid raw_queue_capacity {raw_queue_capacity}: must be between 1 and {MAX_RAW_QUEUE_CAPACITY}"
        ));
    }

    let default_threads = caps.cpu_cores.clamp(1, DEFAULT_MAX_THREADS);
    let (av1, effective) = match backend {
        EncoderBackend::Rav1e => {
            if req.in_flight.is_some() {
                return Err("in_flight is only supported by the \"svt_av1\" encoder".into());
            }
            let preset = req.preset.unwrap_or(DEFAULT_RAV1E_SPEED_PRESET as i8);
            if !(0..=MAX_RAV1E_SPEED_PRESET as i8).contains(&preset) {
                return Err(format!(
                    "invalid rav1e preset {preset}: must be between 0 and {MAX_RAV1E_SPEED_PRESET}"
                ));
            }
            let quantizer = req.quality.unwrap_or(DEFAULT_RAV1E_QUANTIZER as u32);
            if quantizer > 255 {
                return Err(format!(
                    "invalid rav1e quality (quantizer) {quantizer}: must be between 0 and 255"
                ));
            }
            let threads = req.threads.unwrap_or(default_threads);
            if !(1..=caps.cpu_cores).contains(&threads) {
                return Err(format!(
                    "invalid threads {threads}: must be between 1 and {}",
                    caps.cpu_cores
                ));
            }
            let tiles = req.tiles.unwrap_or(DEFAULT_TILES);
            if !(1..=MAX_TILES).contains(&tiles) {
                return Err(format!(
                    "invalid tiles {tiles}: must be between 1 and {MAX_TILES}"
                ));
            }
            let av1 = Av1Config {
                width: width as usize,
                height: height as usize,
                fps,
                keyframe_interval: keyframe_interval_frames,
                speed_preset: preset as u8,
                quantizer: quantizer as usize,
                raw_queue_capacity,
                threads,
                tiles,
                encoder: EncoderKind::Rav1e,
                ..Default::default()
            };
            av1.validate().map_err(|e| format!("{e:#}"))?;
            let effective = EffectiveStreamConfigView {
                profile: profile_label,
                source,
                width,
                height,
                fps,
                encoder: EncoderBackend::Rav1e.as_str(),
                encoder_version: Some("0.8.1".into()),
                preset,
                quality_mode: "quantizer",
                quality_value: quantizer,
                keyframe_interval_frames,
                keyframe_interval_ms,
                threads,
                tiles: Some(tiles),
                in_flight: 1,
                raw_queue_capacity,
                exploratory,
            };
            (av1, effective)
        }
        EncoderBackend::SvtAv1 => {
            if req.tiles.is_some() {
                return Err("tiles is only supported by the \"rav1e\" encoder".into());
            }
            let (env_preset, env_crf, env_lp, env_in_flight) = match env_encoder {
                EncoderKind::SvtAv1 {
                    preset,
                    crf,
                    level_of_parallelism,
                    in_flight,
                } => (preset, crf, level_of_parallelism, in_flight),
                EncoderKind::Rav1e => (DEFAULT_SVT_PRESET, DEFAULT_SVT_CRF, 0, 1),
            };
            let preset = req.preset.unwrap_or(env_preset);
            if !(0..=13).contains(&preset) {
                return Err(format!(
                    "invalid SVT-AV1 preset {preset}: must be between 0 and 13"
                ));
            }
            let crf = req.quality.unwrap_or(env_crf);
            if !(1..=63).contains(&crf) {
                return Err(format!(
                    "invalid SVT-AV1 quality (CRF) {crf}: must be between 1 and 63"
                ));
            }
            let threads = req.threads.unwrap_or(env_lp as usize);
            if threads > caps.cpu_cores {
                return Err(format!(
                    "invalid SVT-AV1 threads (level_of_parallelism) {threads}: must be between 0 and {}",
                    caps.cpu_cores
                ));
            }
            let in_flight = req.in_flight.unwrap_or(env_in_flight);
            if !(1..=MAX_IN_FLIGHT).contains(&in_flight) {
                return Err(format!(
                    "invalid SVT-AV1 in_flight {in_flight}: must be between 1 and {MAX_IN_FLIGHT}"
                ));
            }
            let av1 = Av1Config {
                width: width as usize,
                height: height as usize,
                fps,
                keyframe_interval: keyframe_interval_frames,
                raw_queue_capacity,
                encoder: EncoderKind::SvtAv1 {
                    preset,
                    crf,
                    level_of_parallelism: threads as u32,
                    in_flight,
                },
                ..Default::default()
            };
            av1.validate().map_err(|e| format!("{e:#}"))?;
            let effective = EffectiveStreamConfigView {
                profile: profile_label,
                source,
                width,
                height,
                fps,
                encoder: EncoderBackend::SvtAv1.as_str(),
                encoder_version: caps.svt_version.clone(),
                preset,
                quality_mode: "crf",
                quality_value: crf,
                keyframe_interval_frames,
                keyframe_interval_ms,
                threads,
                tiles: None,
                in_flight,
                raw_queue_capacity,
                exploratory,
            };
            (av1, effective)
        }
    };

    Ok(ResolvedStreamConfig {
        source,
        width,
        height,
        fps,
        av1,
        effective,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps_rav1e_only() -> HostCapabilities {
        HostCapabilities {
            cpu_cores: 8,
            svt_version: None,
            svt_error: Some("libSvtAv1Enc.so.2 not found".into()),
        }
    }

    fn caps_with_svt() -> HostCapabilities {
        HostCapabilities {
            cpu_cores: 12,
            svt_version: Some("v2.3.0".into()),
            svt_error: None,
        }
    }

    #[test]
    fn default_config_preserves_720p15_333ms_baseline() {
        let resolved =
            resolve_stream_config("synthetic", None, SyntheticProfile::Standard, &caps_rav1e_only())
                .unwrap();
        assert_eq!((resolved.width, resolved.height, resolved.fps), (1280, 720, 15));
        assert_eq!(resolved.effective.profile, "standard");
        assert_eq!(resolved.effective.encoder, "rav1e");
        assert_eq!(resolved.effective.keyframe_interval_frames, 5);
        assert_eq!(resolved.effective.keyframe_interval_ms, 333);
        assert_eq!(resolved.effective.preset, 10);
        assert_eq!(resolved.effective.quality_value, 60);
        assert!(!resolved.effective.exploratory);
    }

    #[test]
    fn compact_synthetic_profile_preserved_when_no_stream_config() {
        let resolved =
            resolve_stream_config("synthetic", None, SyntheticProfile::Compact, &caps_rav1e_only())
                .unwrap();
        assert_eq!((resolved.width, resolved.height, resolved.fps), (320, 180, 15));
        assert_eq!(resolved.effective.profile, "compact");
    }

    #[test]
    fn a_camera_takes_the_same_quality_settings_and_unknown_sources_are_refused() {
        let caps = caps_rav1e_only();
        let camera =
            resolve_stream_config("camera", None, SyntheticProfile::Compact, &caps).unwrap();
        assert_eq!((camera.source, camera.effective.source), ("camera", "camera"));
        assert_eq!((camera.width, camera.height, camera.fps), (1280, 720, 15));
        let error =
            resolve_stream_config("webcam", None, SyntheticProfile::Standard, &caps).unwrap_err();
        assert!(error.contains("camera"), "{error}");
    }

    #[test]
    fn exploratory_1080p60_rejected_without_opt_in() {
        let req = StreamConfigRequest {
            profile: Some(StreamProfileId::HighPerformance),
            ..Default::default()
        };
        let err = resolve_stream_config(
            "synthetic",
            Some(&req),
            SyntheticProfile::Standard,
            &caps_with_svt(),
        )
        .unwrap_err();
        assert!(err.contains("exploratory"), "{err}");

        let opted_in = StreamConfigRequest {
            allow_exploratory: true,
            ..req
        };
        let ok = resolve_stream_config(
            "synthetic",
            Some(&opted_in),
            SyntheticProfile::Standard,
            &caps_with_svt(),
        )
        .unwrap();
        assert_eq!((ok.width, ok.height, ok.fps), (1920, 1080, 60));
        assert!(ok.effective.exploratory);
    }

    #[test]
    fn unavailable_svt_and_invalid_bounds_are_rejected_cleanly() {
        let svt_req = StreamConfigRequest {
            encoder: Some(EncoderBackend::SvtAv1),
            ..Default::default()
        };
        assert!(resolve_stream_config(
            "synthetic",
            Some(&svt_req),
            SyntheticProfile::Standard,
            &caps_rav1e_only()
        )
        .is_err());

        // Bad alignment
        let bad_w = StreamConfigRequest {
            width: Some(1282),
            ..Default::default()
        };
        assert!(resolve_stream_config(
            "synthetic",
            Some(&bad_w),
            SyntheticProfile::Standard,
            &caps_with_svt()
        )
        .is_err());

        // Conflicting keyframe interval fields
        let both_kf = StreamConfigRequest {
            keyframe_interval_ms: Some(1000),
            keyframe_interval_frames: Some(15),
            ..Default::default()
        };
        assert!(resolve_stream_config(
            "synthetic",
            Some(&both_kf),
            SyntheticProfile::Standard,
            &caps_with_svt()
        )
        .is_err());

        // rav1e rejects in_flight
        let rav1e_if = StreamConfigRequest {
            encoder: Some(EncoderBackend::Rav1e),
            in_flight: Some(2),
            ..Default::default()
        };
        assert!(resolve_stream_config(
            "synthetic",
            Some(&rav1e_if),
            SyntheticProfile::Standard,
            &caps_with_svt()
        )
        .is_err());

        // svt_av1 rejects tiles
        let svt_tiles = StreamConfigRequest {
            encoder: Some(EncoderBackend::SvtAv1),
            tiles: Some(4),
            ..Default::default()
        };
        assert!(resolve_stream_config(
            "synthetic",
            Some(&svt_tiles),
            SyntheticProfile::Standard,
            &caps_with_svt()
        )
        .is_err());
    }

    #[test]
    fn keyframe_interval_ms_converts_accurately_for_profiles() {
        for (fps, ms, expected_frames) in [(15, 333, 5), (15, 500, 8), (15, 1000, 15), (15, 2000, 30), (30, 1000, 30)] {
            let req = StreamConfigRequest {
                fps: Some(fps),
                keyframe_interval_ms: Some(ms),
                ..Default::default()
            };
            let resolved = resolve_stream_config(
                "synthetic",
                Some(&req),
                SyntheticProfile::Standard,
                &caps_with_svt(),
            )
            .unwrap();
            assert_eq!(resolved.effective.keyframe_interval_frames, expected_frames);
        }
    }
}
