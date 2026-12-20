//! Hardware video capability discovery and optional acceleration backends.
//!
//! Designed to accommodate multiple vendor backends while keeping the workspace
//! completely free of compile-time GPU library dependencies:
//!
//! - Intel VA-API (`IntelVaApi`) — initial backend implemented in this round
//! - Intel Quick Sync / oneVPL (`IntelQsv`) — discovery only
//! - NVIDIA NVENC/NVDEC (`NvidiaNvencNvdec`) — discovery only
//! - AMD VA-API / AMF (`AmdVaApiAmf`) — discovery only (or classified via Linux VA-API)
//! - Apple VideoToolbox (`AppleVideoToolbox`) — discovery only
//!
//! Software fallbacks (`rav1e`, `rav1d`, optional `libSvtAv1Enc.so.2`, optional
//! `libdav1d.so.7`) are always reported separately and truthfully — software
//! execution is never disguised as hardware acceleration.

pub mod vaapi;
pub mod vaapi_decode;
pub mod vaapi_h264_encode;

use crate::dav1d_dl::{NativeDav1dDecoder, NativeDav1dLibrary};
use crate::decoder::{DecodedFrame, Decoder};
use crate::svt::SvtLibrary;
use anyhow::{bail, Result};
use std::fmt;

/// Hardware acceleration backend families accommodated by the discovery interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HwBackendKind {
    IntelVaApi,
    IntelQsv,
    NvidiaNvencNvdec,
    AmdVaApiAmf,
    AppleVideoToolbox,
}

impl HwBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IntelVaApi => "intel_vaapi",
            Self::IntelQsv => "intel_qsv",
            Self::NvidiaNvencNvdec => "nvidia_nvenc_nvdec",
            Self::AmdVaApiAmf => "amd_vaapi_amf",
            Self::AppleVideoToolbox => "apple_videotoolbox",
        }
    }
}

impl fmt::Display for HwBackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Video codecs tracked by the capability discovery layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    Av1,
    H264,
    Hevc,
    Vp9,
}

impl VideoCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Av1 => "av1",
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Vp9 => "vp9",
        }
    }
}

impl fmt::Display for VideoCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Concrete AV1 decoder backends known to this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecoderBackendKind {
    Rav1d,
    NativeDav1d,
    IntelVaApi,
}

impl DecoderBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rav1d => "rav1d",
            Self::NativeDav1d => "dav1d",
            Self::IntelVaApi => "vaapi",
        }
    }

    pub fn is_hardware_accelerated(self) -> bool {
        matches!(self, Self::IntelVaApi)
    }
}

impl fmt::Display for DecoderBackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Explicit decoder selection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestedDecoder {
    Auto,
    Rav1d,
    NativeDav1d,
    IntelVaApi,
}

impl RequestedDecoder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Rav1d => "rav1d",
            Self::NativeDav1d => "dav1d",
            Self::IntelVaApi => "vaapi",
        }
    }
}

/// Runtime availability status for a hardware backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendAvailability {
    Available,
    LibraryMissing { detail: String },
    DeviceMissing { detail: String },
    DriverInitFailed { detail: String },
    NotImplemented { detail: String },
    UnsupportedPlatform { detail: String },
}

impl BackendAvailability {
    pub fn status_str(&self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::LibraryMissing { .. } => "library_missing",
            Self::DeviceMissing { .. } => "device_missing",
            Self::DriverInitFailed { .. } => "driver_init_failed",
            Self::NotImplemented { .. } => "not_implemented",
            Self::UnsupportedPlatform { .. } => "unsupported_platform",
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Available => None,
            Self::LibraryMissing { detail }
            | Self::DeviceMissing { detail }
            | Self::DriverInitFailed { detail }
            | Self::NotImplemented { detail }
            | Self::UnsupportedPlatform { detail } => Some(detail.as_str()),
        }
    }

    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }
}

/// Per-codec, per-profile hardware capability entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecProfileCapability {
    pub codec: VideoCodec,
    pub profile: String,
    pub hw_encode: bool,
    pub hw_decode: bool,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
}

/// Runtime discovery report for a single hardware backend family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwBackendReport {
    pub backend: HwBackendKind,
    pub device_path: Option<String>,
    pub driver_vendor: Option<String>,
    pub api_version: Option<String>,
    pub availability: BackendAvailability,
    pub codecs: Vec<CodecProfileCapability>,
}

/// Software codec fallback availability on this host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoftwareFallbackReport {
    pub rav1e_available: bool,
    pub rav1d_available: bool,
    pub svt_av1_available: bool,
    pub svt_av1_version: Option<String>,
    pub native_dav1d_available: bool,
    pub native_dav1d_version: Option<String>,
}

/// Complete platform hardware & software media capability report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareCapabilities {
    pub platform: String,
    pub backends: Vec<HwBackendReport>,
    pub software: SoftwareFallbackReport,
}

impl HardwareCapabilities {
    pub fn has_hw_decode(&self, codec: VideoCodec) -> bool {
        self.backends.iter().any(|b| {
            b.availability.is_available()
                && b.codecs.iter().any(|c| c.codec == codec && c.hw_decode)
        })
    }

    pub fn has_hw_encode(&self, codec: VideoCodec) -> bool {
        self.backends.iter().any(|b| {
            b.availability.is_available()
                && b.codecs.iter().any(|c| c.codec == codec && c.hw_encode)
        })
    }

    /// Returns the DRM render node path if a VA-API backend reports AV1 hardware decode.
    pub fn vaapi_av1_decode_device(&self) -> Option<&str> {
        self.backends.iter().find_map(|b| {
            if matches!(
                b.backend,
                HwBackendKind::IntelVaApi | HwBackendKind::AmdVaApiAmf
            ) && b.availability.is_available()
                && b.codecs
                    .iter()
                    .any(|c| c.codec == VideoCodec::Av1 && c.hw_decode)
            {
                b.device_path.as_deref()
            } else {
                None
            }
        })
    }

    pub fn recommended_av1_decoder(&self) -> DecoderBackendKind {
        if self.vaapi_av1_decode_device().is_some() {
            DecoderBackendKind::IntelVaApi
        } else if self.software.native_dav1d_available {
            DecoderBackendKind::NativeDav1d
        } else {
            DecoderBackendKind::Rav1d
        }
    }

    /// Deterministic JSON representation (avoids adding `serde_json` to `codec-av1`).
    pub fn to_json_string(&self) -> String {
        let mut out = String::from("{");
        out.push_str(&format!("\"platform\":{}", json_str(&self.platform)));
        out.push_str(&format!(
            ",\"hw_av1_decode\":{}",
            self.has_hw_decode(VideoCodec::Av1)
        ));
        out.push_str(&format!(
            ",\"hw_av1_encode\":{}",
            self.has_hw_encode(VideoCodec::Av1)
        ));
        out.push_str(&format!(
            ",\"recommended_av1_decoder\":{}",
            json_str(self.recommended_av1_decoder().as_str())
        ));
        out.push_str(",\"backends\":[");
        for (i, b) in self.backends.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push('{');
            out.push_str(&format!("\"backend\":{}", json_str(b.backend.as_str())));
            out.push_str(&format!(
                ",\"availability\":{}",
                json_str(b.availability.status_str())
            ));
            out.push_str(&format!(
                ",\"detail\":{}",
                json_opt_str(b.availability.detail())
            ));
            out.push_str(&format!(
                ",\"device_path\":{}",
                json_opt_str(b.device_path.as_deref())
            ));
            out.push_str(&format!(
                ",\"driver_vendor\":{}",
                json_opt_str(b.driver_vendor.as_deref())
            ));
            out.push_str(&format!(
                ",\"api_version\":{}",
                json_opt_str(b.api_version.as_deref())
            ));
            out.push_str(",\"codecs\":[");
            for (j, c) in b.codecs.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push('{');
                out.push_str(&format!("\"codec\":{}", json_str(c.codec.as_str())));
                out.push_str(&format!(",\"profile\":{}", json_str(&c.profile)));
                out.push_str(&format!(",\"hw_encode\":{}", c.hw_encode));
                out.push_str(&format!(",\"hw_decode\":{}", c.hw_decode));
                out.push_str(&format!(
                    ",\"max_width\":{}",
                    c.max_width
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "null".into())
                ));
                out.push_str(&format!(
                    ",\"max_height\":{}",
                    c.max_height
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "null".into())
                ));
                out.push('}');
            }
            out.push_str("]}");
        }
        out.push(']');
        out.push_str(",\"software\":{");
        out.push_str(&format!(
            "\"rav1e_available\":{}",
            self.software.rav1e_available
        ));
        out.push_str(&format!(
            ",\"rav1d_available\":{}",
            self.software.rav1d_available
        ));
        out.push_str(&format!(
            ",\"svt_av1_available\":{}",
            self.software.svt_av1_available
        ));
        out.push_str(&format!(
            ",\"svt_av1_version\":{}",
            json_opt_str(self.software.svt_av1_version.as_deref())
        ));
        out.push_str(&format!(
            ",\"native_dav1d_available\":{}",
            self.software.native_dav1d_available
        ));
        out.push_str(&format!(
            ",\"native_dav1d_version\":{}",
            json_opt_str(self.software.native_dav1d_version.as_deref())
        ));
        out.push_str("}}");
        out
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_opt_str(s: Option<&str>) -> String {
    match s {
        Some(v) => json_str(v),
        None => "null".into(),
    }
}

/// Probe runtime library availability via `libloading` without linking against it.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn probe_lib_exists(names: &[&str]) -> Option<String> {
    for name in names {
        // SAFETY: only checking whether the dynamic library can be opened; dropped immediately.
        if unsafe { libloading::Library::new(name) }.is_ok() {
            return Some((*name).to_string());
        }
    }
    None
}

fn probe_intel_qsv() -> HwBackendReport {
    #[cfg(target_os = "linux")]
    let availability = match probe_lib_exists(&["libvpl.so.2", "libvpl.so"]) {
        Some(lib) => BackendAvailability::NotImplemented {
            detail: format!("{lib} present; Intel oneVPL/QSV backend deferred to Phase 4"),
        },
        None => BackendAvailability::LibraryMissing {
            detail: "libvpl.so.2 not found".into(),
        },
    };
    #[cfg(target_os = "windows")]
    let availability = match probe_lib_exists(&["libvpl.dll", "libvpl-2.dll"]) {
        Some(lib) => BackendAvailability::NotImplemented {
            detail: format!("{lib} present; Intel oneVPL/QSV backend deferred to Phase 4"),
        },
        None => BackendAvailability::LibraryMissing {
            detail: "libvpl.dll not found".into(),
        },
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let availability = BackendAvailability::UnsupportedPlatform {
        detail: "Intel oneVPL/QSV is only supported on Linux and Windows".into(),
    };

    HwBackendReport {
        backend: HwBackendKind::IntelQsv,
        device_path: None,
        driver_vendor: None,
        api_version: None,
        availability,
        codecs: vec![],
    }
}

fn probe_nvidia() -> HwBackendReport {
    #[cfg(target_os = "linux")]
    let availability = match (
        probe_lib_exists(&["libnvidia-encode.so.1"]),
        probe_lib_exists(&["libnvcuvid.so.1"]),
    ) {
        (Some(enc), Some(dec)) => BackendAvailability::NotImplemented {
            detail: format!("{enc} and {dec} present; NVENC/NVDEC backend deferred to Phase 6"),
        },
        (Some(enc), None) => BackendAvailability::NotImplemented {
            detail: format!(
                "{enc} present (libnvcuvid.so.1 missing); NVENC/NVDEC deferred to Phase 6"
            ),
        },
        (None, Some(dec)) => BackendAvailability::NotImplemented {
            detail: format!(
                "{dec} present (libnvidia-encode.so.1 missing); NVENC/NVDEC deferred to Phase 6"
            ),
        },
        (None, None) => BackendAvailability::LibraryMissing {
            detail: "libnvidia-encode.so.1 and libnvcuvid.so.1 not found".into(),
        },
    };
    #[cfg(target_os = "windows")]
    let availability = match (
        probe_lib_exists(&["nvEncodeAPI64.dll"]),
        probe_lib_exists(&["nvcuvid.dll"]),
    ) {
        (Some(enc), _) => BackendAvailability::NotImplemented {
            detail: format!("{enc} present; NVENC/NVDEC backend deferred to Phase 6"),
        },
        (None, Some(dec)) => BackendAvailability::NotImplemented {
            detail: format!("{dec} present; NVENC/NVDEC backend deferred to Phase 6"),
        },
        (None, None) => BackendAvailability::LibraryMissing {
            detail: "nvEncodeAPI64.dll and nvcuvid.dll not found".into(),
        },
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let availability = BackendAvailability::UnsupportedPlatform {
        detail: "NVIDIA NVENC/NVDEC is only supported on Linux and Windows".into(),
    };

    HwBackendReport {
        backend: HwBackendKind::NvidiaNvencNvdec,
        device_path: None,
        driver_vendor: None,
        api_version: None,
        availability,
        codecs: vec![],
    }
}

fn probe_amd_fallback() -> HwBackendReport {
    #[cfg(target_os = "windows")]
    let availability = match probe_lib_exists(&["amfrt64.dll"]) {
        Some(lib) => BackendAvailability::NotImplemented {
            detail: format!("{lib} present; AMD AMF backend deferred to Phase 6"),
        },
        None => BackendAvailability::LibraryMissing {
            detail: "amfrt64.dll not found".into(),
        },
    };
    #[cfg(target_os = "linux")]
    let availability = BackendAvailability::DeviceMissing {
        detail: "no active AMD VA-API render device detected".into(),
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let availability = BackendAvailability::UnsupportedPlatform {
        detail: "AMD VA-API/AMF is only supported on Linux and Windows".into(),
    };

    HwBackendReport {
        backend: HwBackendKind::AmdVaApiAmf,
        device_path: None,
        driver_vendor: None,
        api_version: None,
        availability,
        codecs: vec![],
    }
}

fn probe_apple_videotoolbox() -> HwBackendReport {
    #[cfg(target_os = "macos")]
    let availability = BackendAvailability::NotImplemented {
        detail: "Apple VideoToolbox backend deferred to Phase 6".into(),
    };
    #[cfg(not(target_os = "macos"))]
    let availability = BackendAvailability::UnsupportedPlatform {
        detail: "Apple VideoToolbox is only available on macOS".into(),
    };

    HwBackendReport {
        backend: HwBackendKind::AppleVideoToolbox,
        device_path: None,
        driver_vendor: None,
        api_version: None,
        availability,
        codecs: vec![],
    }
}

/// Probe hardware video backends and software fallbacks on the current host.
///
/// Never links against vendor GPU libraries at compile time and never reports
/// software codecs as hardware acceleration.
pub fn probe_hardware_capabilities() -> HardwareCapabilities {
    let vaapi_report = vaapi::probe_vaapi();
    let vaapi_is_amd = vaapi_report.backend == HwBackendKind::AmdVaApiAmf;

    let mut backends = Vec::with_capacity(5);
    if vaapi_is_amd {
        backends.push(HwBackendReport {
            backend: HwBackendKind::IntelVaApi,
            device_path: None,
            driver_vendor: None,
            api_version: None,
            availability: BackendAvailability::DeviceMissing {
                detail: "VA-API resolved to an AMD driver rather than Intel iHD".into(),
            },
            codecs: vec![],
        });
        backends.push(vaapi_report);
    } else {
        backends.push(vaapi_report);
        backends.push(probe_amd_fallback());
    }
    backends.push(probe_intel_qsv());
    backends.push(probe_nvidia());
    backends.push(probe_apple_videotoolbox());

    let (svt_av1_available, svt_av1_version) = match SvtLibrary::load() {
        Ok(lib) => (true, Some(lib.version().to_string())),
        Err(_) => (false, None),
    };
    let (native_dav1d_available, native_dav1d_version) = match NativeDav1dLibrary::probe() {
        Ok(ver) => (true, Some(ver)),
        Err(_) => (false, None),
    };

    HardwareCapabilities {
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        backends,
        software: SoftwareFallbackReport {
            rav1e_available: true,
            rav1d_available: true,
            svt_av1_available,
            svt_av1_version,
            native_dav1d_available,
            native_dav1d_version,
        },
    }
}

/// Decoder wrapper that tracks the active backend and truthful acceleration state.
///
/// For streaming hardware decode (sub-process VA-API), use [`vaapi_decode::VaapiAv1Decoder`]
/// directly so the benchmark can measure GPU engine utilisation on the child PID.
pub enum AdaptiveAv1Decoder {
    Rav1d(Decoder),
    NativeDav1d(NativeDav1dDecoder),
}

/// Selection outcome produced when opening an AV1 decoder with fallback tracking.
pub struct DecoderSelection {
    pub decoder: AdaptiveAv1Decoder,
    pub active_backend: DecoderBackendKind,
    pub hw_accelerated: bool,
    pub fallback_reason: Option<String>,
}

impl DecoderSelection {
    pub fn open_software(requested: RequestedDecoder, n_threads: i32) -> Result<Self> {
        match requested {
            RequestedDecoder::Rav1d => Ok(Self {
                decoder: AdaptiveAv1Decoder::Rav1d(Decoder::new()?),
                active_backend: DecoderBackendKind::Rav1d,
                hw_accelerated: false,
                fallback_reason: None,
            }),
            RequestedDecoder::NativeDav1d => Ok(Self {
                decoder: AdaptiveAv1Decoder::NativeDav1d(NativeDav1dDecoder::new(n_threads, 1)?),
                active_backend: DecoderBackendKind::NativeDav1d,
                hw_accelerated: false,
                fallback_reason: None,
            }),
            RequestedDecoder::IntelVaApi => {
                bail!("Intel VA-API decoder requires streaming mode (VaapiAv1Decoder); refusing silent software fallback");
            }
            RequestedDecoder::Auto => {
                let vaapi = vaapi::probe_vaapi();
                let vaapi_reason = if vaapi.availability.is_available() {
                    "VA-API available; call open_for_stream to use hardware decode".to_string()
                } else {
                    format!(
                        "vaapi unavailable ({}): {}",
                        vaapi.availability.status_str(),
                        vaapi.availability.detail().unwrap_or("unknown")
                    )
                };
                match NativeDav1dDecoder::new(n_threads, 1) {
                    Ok(d) => Ok(Self {
                        decoder: AdaptiveAv1Decoder::NativeDav1d(d),
                        active_backend: DecoderBackendKind::NativeDav1d,
                        hw_accelerated: false,
                        fallback_reason: Some(vaapi_reason),
                    }),
                    Err(e) => Ok(Self {
                        decoder: AdaptiveAv1Decoder::Rav1d(Decoder::new()?),
                        active_backend: DecoderBackendKind::Rav1d,
                        hw_accelerated: false,
                        fallback_reason: Some(format!("{vaapi_reason}; libdav1d unavailable: {e}")),
                    }),
                }
            }
        }
    }

    pub fn decode(&mut self, access_unit: &[u8]) -> Result<Vec<DecodedFrame>> {
        match &mut self.decoder {
            AdaptiveAv1Decoder::Rav1d(d) => d.decode(access_unit),
            AdaptiveAv1Decoder::NativeDav1d(d) => d.decode(access_unit),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_reports_all_five_backend_families_and_software_fallbacks() {
        let caps = probe_hardware_capabilities();
        assert_eq!(caps.backends.len(), 5);
        for kind in [
            HwBackendKind::IntelVaApi,
            HwBackendKind::IntelQsv,
            HwBackendKind::NvidiaNvencNvdec,
            HwBackendKind::AmdVaApiAmf,
            HwBackendKind::AppleVideoToolbox,
        ] {
            assert!(
                caps.backends.iter().any(|b| b.backend == kind),
                "missing backend {kind}"
            );
        }
        assert!(caps.software.rav1e_available);
        assert!(caps.software.rav1d_available);
        let json = caps.to_json_string();
        assert!(json.contains("\"platform\""));
        assert!(json.contains("\"intel_vaapi\""));
        assert!(json.contains("\"apple_videotoolbox\""));
        assert!(json.contains("\"rav1e_available\":true"));
        assert!(json.contains("\"rav1d_available\":true"));
    }

    #[test]
    fn explicit_vaapi_refuses_silent_software_fallback() {
        let err = DecoderSelection::open_software(RequestedDecoder::IntelVaApi, 1)
            .err()
            .expect("explicit vaapi must not silently fall back to software");
        assert!(err
            .to_string()
            .contains("refusing silent software fallback"));
    }

    #[test]
    fn auto_software_never_claims_hw_acceleration() {
        let sel = DecoderSelection::open_software(RequestedDecoder::Auto, 1).unwrap();
        assert!(!sel.hw_accelerated);
        assert!(!sel.active_backend.is_hardware_accelerated());
        assert!(sel.fallback_reason.is_some());
    }

    #[test]
    fn software_caps_do_not_report_hw_decode() {
        let caps = HardwareCapabilities {
            platform: "linux-x86_64".into(),
            backends: vec![HwBackendReport {
                backend: HwBackendKind::IntelVaApi,
                device_path: Some("/dev/dri/renderD128".into()),
                driver_vendor: None,
                api_version: None,
                availability: BackendAvailability::DriverInitFailed {
                    detail: "missing driver".into(),
                },
                codecs: vec![],
            }],
            software: SoftwareFallbackReport {
                rav1e_available: true,
                rav1d_available: true,
                svt_av1_available: true,
                svt_av1_version: Some("2.3.0".into()),
                native_dav1d_available: true,
                native_dav1d_version: Some("1.5.3".into()),
            },
        };
        assert!(!caps.has_hw_decode(VideoCodec::Av1));
        assert!(!caps.has_hw_encode(VideoCodec::Av1));
        assert_eq!(caps.vaapi_av1_decode_device(), None);
        assert_eq!(
            caps.recommended_av1_decoder(),
            DecoderBackendKind::NativeDav1d
        );
    }
}
