//! Optional offline Intel/AMD Linux VA-API H.264 hardware encoder prototype.
//!
//! Strictly verifies hardware H.264 encode (`VAProfileH264*` + `EncSlice`/`EncSliceLP`)
//! through [`super::vaapi::probe_vaapi`] and `ffmpeg -encoders` before spawning an
//! isolated `ffmpeg` worker locked to `-vaapi_device <render_node>` and `-c:v h264_vaapi`.
//!
//! Completely offline and independent of `holochain-moq-realtime::MediaObject` wire
//! formats. Never silently falls back to software H.264 encoding.

use anyhow::{bail, Result};
#[cfg(target_os = "linux")]
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// H.264 profile for the experimental VA-API hardware encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H264Profile {
    ConstrainedBaseline,
    Main,
    High,
}

impl H264Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConstrainedBaseline => "constrained_baseline",
            Self::Main => "main",
            Self::High => "high",
        }
    }

    pub fn vaapi_profile_name(self) -> &'static str {
        match self {
            Self::ConstrainedBaseline => "H264ConstrainedBaseline",
            Self::Main => "H264Main",
            Self::High => "H264High",
        }
    }
}

/// Rate control mode for the VA-API H.264 encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H264RateControl {
    Cbr,
    Vbr,
}

impl H264RateControl {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cbr => "CBR",
            Self::Vbr => "VBR",
        }
    }
}

/// Configuration for [`VaapiH264Encoder`].
#[derive(Debug, Clone)]
pub struct VaapiH264Config {
    pub width: usize,
    pub height: usize,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub keyframe_interval: u32,
    pub profile: H264Profile,
    /// Use Intel low-power fixed-function `VAEntrypointEncSliceLP` when true.
    pub low_power: bool,
    pub rc_mode: H264RateControl,
}

impl VaapiH264Config {
    pub fn new(width: usize, height: usize, fps: u32, bitrate_kbps: u32) -> Self {
        Self {
            width,
            height,
            fps,
            bitrate_kbps,
            keyframe_interval: fps.max(1),
            profile: H264Profile::Main,
            low_power: true,
            rc_mode: H264RateControl::Cbr,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.width < 16 || self.height < 16 || self.width % 2 != 0 || self.height % 2 != 0 {
            bail!(
                "VA-API H.264 dimensions {}x{} must be even and at least 16x16",
                self.width,
                self.height
            );
        }
        if self.fps == 0 {
            bail!("VA-API H.264 fps must be > 0");
        }
        if self.bitrate_kbps == 0 {
            bail!("VA-API H.264 bitrate_kbps must be > 0");
        }
        if self.keyframe_interval == 0 {
            bail!("VA-API H.264 keyframe_interval must be > 0");
        }
        Ok(())
    }

    /// Low-delay VBV buffer size in kbits (`max(bitrate/4, 2 * bitrate / fps)`).
    pub fn vbv_bufsize_kbps(&self) -> u32 {
        let two_frames = (self.bitrate_kbps as u64 * 2 / self.fps.max(1) as u64) as u32;
        (self.bitrate_kbps / 4).max(two_frames).max(16)
    }
}

/// One encoded H.264 Annex-B access unit emitted by [`AnnexBAuSplitter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedH264Packet {
    pub data: Vec<u8>,
    pub key: bool,
    pub has_sps: bool,
    pub has_pps: bool,
    pub pts: u64,
}

/// Streaming H.264 Annex-B access-unit splitter keyed on AUD NAL units (`type == 9`).
///
/// Tracks IDR (`5`), SPS (`7`), and PPS (`8`) presence per access unit so callers can
/// verify that every keyframe carries inline parameter sets.
#[derive(Debug, Default)]
pub struct AnnexBAuSplitter {
    buf: Vec<u8>,
    next_pts: u64,
}

impl AnnexBAuSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append bytes read from the encoder stdout pipe and return all completed access units.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<EncodedH264Packet> {
        self.buf.extend_from_slice(chunk);
        self.drain_ready(false)
    }

    /// Flush the trailing access unit at end-of-stream.
    pub fn finish(&mut self) -> Vec<EncodedH264Packet> {
        self.drain_ready(true)
    }

    fn drain_ready(&mut self, eof: bool) -> Vec<EncodedH264Packet> {
        let nals = find_start_codes(&self.buf);
        if nals.is_empty() {
            return vec![];
        }
        // Find AUD (type 9) boundaries.
        let mut aud_positions = Vec::new();
        for &(sc_pos, sc_len) in &nals {
            let hdr_pos = sc_pos + sc_len;
            if let Some(&hdr) = self.buf.get(hdr_pos) {
                if (hdr & 0x1F) == 9 {
                    aud_positions.push(sc_pos);
                }
            }
        }

        let mut out = Vec::new();
        if aud_positions.len() >= 2 {
            // Emit every complete AU between consecutive AUDs.
            let mut consume_to = 0usize;
            for w in aud_positions.windows(2) {
                let (start, end) = (w[0], w[1]);
                let slice = &self.buf[start..end];
                out.push(classify_au(slice, self.next_pts));
                self.next_pts += 1;
                consume_to = end;
            }
            self.buf.drain(..consume_to);
        } else if eof && !self.buf.is_empty() {
            let start = aud_positions.first().copied().unwrap_or(nals[0].0);
            let slice = self.buf[start..].to_vec();
            self.buf.clear();
            if !slice.is_empty() {
                out.push(classify_au(&slice, self.next_pts));
                self.next_pts += 1;
            }
        }
        out
    }
}

/// Find `(offset, start_code_len)` for all 3-byte (`00 00 01`) and 4-byte (`00 00 00 01`)
/// Annex-B start codes inside `data`.
fn find_start_codes(data: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                out.push((i, 3));
                i += 3;
                continue;
            }
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                out.push((i, 4));
                i += 4;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn classify_au(data: &[u8], pts: u64) -> EncodedH264Packet {
    let mut key = false;
    let mut has_sps = false;
    let mut has_pps = false;
    for (sc_pos, sc_len) in find_start_codes(data) {
        if let Some(&hdr) = data.get(sc_pos + sc_len) {
            match hdr & 0x1F {
                5 => key = true,
                7 => has_sps = true,
                8 => has_pps = true,
                _ => {}
            }
        }
    }
    EncodedH264Packet {
        data: data.to_vec(),
        key,
        has_sps,
        has_pps,
        pts,
    }
}

/// Offline streaming Intel/AMD VA-API H.264 encoder backed by an isolated `ffmpeg` worker.
pub struct VaapiH264Encoder {
    #[cfg(target_os = "linux")]
    child: Child,
    #[cfg(target_os = "linux")]
    stdin: Option<ChildStdin>,
    #[cfg(target_os = "linux")]
    stdout: Option<ChildStdout>,
    config: VaapiH264Config,
    device_path: String,
}

impl VaapiH264Encoder {
    /// Open a hardware-locked `h264_vaapi` encoder reading packed raw I420 frames from stdin
    /// and emitting Annex-B H.264 with AUDs and inline SPS/PPS on keyframes to stdout.
    ///
    /// Fails explicitly if VA-API H.264 hardware encode is unavailable; never falls back to
    /// software encoding.
    pub fn open(config: VaapiH264Config) -> Result<Self> {
        config.validate()?;
        #[cfg(not(target_os = "linux"))]
        {
            bail!("VA-API hardware H.264 encode is only supported on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            let device_path = verify_h264_vaapi_device(config.profile)?;
            ensure_ffmpeg_has_h264_vaapi()?;

            let size = format!("{}x{}", config.width, config.height);
            let fps = config.fps.to_string();
            let bitrate = format!("{}k", config.bitrate_kbps);
            let bufsize = format!("{}k", config.vbv_bufsize_kbps());
            let keyint = config.keyframe_interval.to_string();
            let lp = if config.low_power { "1" } else { "0" };

            let mut cmd = Command::new("ffmpeg");
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-vaapi_device",
                &device_path,
                "-f",
                "rawvideo",
                "-pix_fmt",
                "yuv420p",
                "-s",
                &size,
                "-r",
                &fps,
                "-i",
                "pipe:0",
                "-vf",
                "format=nv12,hwupload",
                "-c:v",
                "h264_vaapi",
                "-profile:v",
                config.profile.as_str(),
                "-low_power",
                lp,
                "-rc_mode",
                config.rc_mode.as_str(),
                "-b:v",
                &bitrate,
                "-maxrate",
                &bitrate,
                "-bufsize",
                &bufsize,
                "-bf",
                "0",
                "-g",
                &keyint,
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
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

            let mut child = cmd
                .spawn()
                .map_err(|e| anyhow::anyhow!("spawning ffmpeg h264_vaapi encoder: {e}"))?;
            let stdin = child.stdin.take();
            let stdout = child.stdout.take();
            Ok(Self {
                child,
                stdin,
                stdout,
                config,
                device_path,
            })
        }
    }

    pub fn config(&self) -> &VaapiH264Config {
        &self.config
    }

    pub fn device_path(&self) -> &str {
        &self.device_path
    }

    #[cfg(target_os = "linux")]
    pub fn child_pid(&self) -> u32 {
        self.child.id()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn child_pid(&self) -> u32 {
        0
    }

    #[cfg(target_os = "linux")]
    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.stdin.take()
    }

    #[cfg(target_os = "linux")]
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.stdout.take()
    }

    /// Write one tightly packed 8-bit I420 frame (`width * height * 3 / 2` bytes) to stdin.
    pub fn write_i420_frame(&mut self, i420: &[u8]) -> Result<()> {
        let expected = self.config.width * self.config.height * 3 / 2;
        if i420.len() != expected {
            bail!(
                "expected {expected} bytes for {}x{} I420 frame, got {}",
                self.config.width,
                self.config.height,
                i420.len()
            );
        }
        #[cfg(not(target_os = "linux"))]
        {
            bail!("VA-API hardware H.264 encode is only supported on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            let stdin = self
                .stdin
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("h264_vaapi stdin already closed or taken"))?;
            stdin.write_all(i420)?;
            Ok(())
        }
    }

    /// Close stdin and wait for `ffmpeg` to exit cleanly, surfacing stderr on failure.
    pub fn finish(&mut self) -> Result<()> {
        #[cfg(not(target_os = "linux"))]
        {
            bail!("VA-API hardware H.264 encode is only supported on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            drop(self.stdin.take());
            let status = self
                .child
                .wait()
                .map_err(|e| anyhow::anyhow!("waiting for ffmpeg h264_vaapi worker: {e}"))?;
            if !status.success() {
                let mut err = String::new();
                if let Some(mut se) = self.child.stderr.take() {
                    let _ = se.read_to_string(&mut err);
                }
                bail!(
                    "ffmpeg h264_vaapi encoder exited with {status}: {}",
                    err.trim()
                );
            }
            Ok(())
        }
    }
}

impl Drop for VaapiH264Encoder {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            drop(self.stdin.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Pre-flight check confirming VA-API H.264 hardware encode is genuinely advertised.
#[cfg(target_os = "linux")]
pub fn verify_h264_vaapi_device(profile: H264Profile) -> Result<String> {
    use super::VideoCodec;
    let report = super::vaapi::probe_vaapi();
    if !report.availability.is_available() {
        bail!(
            "VA-API unavailable ({}): {}; refusing silent software H.264 fallback",
            report.availability.status_str(),
            report.availability.detail().unwrap_or("unknown")
        );
    }
    let want = profile.vaapi_profile_name();
    let has_profile = report
        .codecs
        .iter()
        .any(|c| c.codec == VideoCodec::H264 && c.hw_encode && c.profile == want);
    if !has_profile {
        let has_any_h264 = report
            .codecs
            .iter()
            .any(|c| c.codec == VideoCodec::H264 && c.hw_encode);
        if !has_any_h264 {
            bail!(
                "VA-API driver ({}) on {} does not advertise H.264 hardware encode; refusing silent software fallback",
                report.driver_vendor.as_deref().unwrap_or("unknown"),
                report.device_path.as_deref().unwrap_or("unknown")
            );
        }
        bail!(
            "VA-API driver ({}) on {} does not advertise H.264 profile {} encode",
            report.driver_vendor.as_deref().unwrap_or("unknown"),
            report.device_path.as_deref().unwrap_or("unknown"),
            want
        );
    }
    report
        .device_path
        .ok_or_else(|| anyhow::anyhow!("VA-API report missing device_path"))
}

#[cfg(target_os = "linux")]
fn ensure_ffmpeg_has_h264_vaapi() -> Result<()> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .map_err(|e| anyhow::anyhow!("ffmpeg not available for h264_vaapi encode: {e}"))?;
    if !out.status.success() {
        bail!("ffmpeg -encoders exited with {}", out.status);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if !text.lines().any(|l| l.contains(" h264_vaapi ")) {
        bail!("ffmpeg build does not advertise h264_vaapi encoder");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_validation_rejects_invalid_values() {
        let mut c = VaapiH264Config::new(1920, 1080, 60, 4000);
        c.validate().unwrap();
        assert!(c.vbv_bufsize_kbps() >= 1000);

        c.width = 1921;
        assert!(c.validate().is_err());
        c.width = 1920;
        c.height = 8;
        assert!(c.validate().is_err());
        c.height = 1080;
        c.fps = 0;
        assert!(c.validate().is_err());
        c.fps = 60;
        c.bitrate_kbps = 0;
        assert!(c.validate().is_err());
        c.bitrate_kbps = 4000;
        c.keyframe_interval = 0;
        assert!(c.validate().is_err());
    }

    #[test]
    fn annexb_splitter_handles_chunked_aud_sps_pps_idr_and_delta() {
        // AUD + SPS + PPS + IDR (mix of 4-byte and 3-byte start codes)
        let au0 = [
            0, 0, 0, 1, 0x09, 0xF0, // AUD
            0, 0, 0, 1, 0x67, 0x42, // SPS (type 7)
            0, 0, 1, 0x68, 0xCE, // PPS (type 8)
            0, 0, 0, 1, 0x65, 0x88, // IDR (type 5)
        ];
        // AUD + non-IDR slice (type 1)
        let au1 = [
            0, 0, 0, 1, 0x09, 0xF0, // AUD
            0, 0, 1, 0x41, 0x9A, // slice (type 1)
        ];
        let mut stream = Vec::new();
        stream.extend_from_slice(&au0);
        stream.extend_from_slice(&au1);

        let mut sp = AnnexBAuSplitter::new();
        let mut out = Vec::new();
        for chunk in stream.chunks(5) {
            out.extend(sp.push(chunk));
        }
        out.extend(sp.finish());

        assert_eq!(out.len(), 2);
        assert!(out[0].key && out[0].has_sps && out[0].has_pps);
        assert_eq!(out[0].pts, 0);
        assert_eq!(out[0].data, au0);

        assert!(!out[1].key && !out[1].has_sps && !out[1].has_pps);
        assert_eq!(out[1].pts, 1);
        assert_eq!(out[1].data, au1);
    }

    #[test]
    fn open_without_h264_vaapi_fails_explicitly() {
        #[cfg(target_os = "linux")]
        {
            if verify_h264_vaapi_device(H264Profile::Main).is_err() {
                let err = VaapiH264Encoder::open(VaapiH264Config::new(64, 64, 30, 500))
                    .err()
                    .expect("must refuse to open when VA-API H.264 encode is unavailable");
                assert!(err.to_string().contains("VA-API"), "unexpected err: {err}");
            }
        }
    }
}
