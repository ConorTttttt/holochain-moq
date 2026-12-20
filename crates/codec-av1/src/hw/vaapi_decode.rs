//! Optional Intel/AMD Linux VA-API AV1 hardware decode experiment.
//!
//! Strictly verifies hardware AV1 decode (`VAProfileAV1Profile0` + `VAEntrypointVLD`)
//! through [`super::vaapi::probe_vaapi`] before launching `ffmpeg` locked to
//! `-hwaccel vaapi -hwaccel_output_format vaapi`. Never silently falls back to
//! software decoding.

use anyhow::{bail, Result};
#[cfg(target_os = "linux")]
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Output mode for [`VaapiAv1Decoder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaapiOutputMode {
    /// Download NV12 from VA-API and emit packed 8-bit luma (`width * height` bytes/frame).
    LumaOnly,
    /// Download NV12 from VA-API and emit packed 8-bit planar I420 (`width * height * 3 / 2` bytes/frame).
    FullI420,
    /// Keep decoded frames GPU-resident (`-f null -`), zero CPU pixel readback.
    NoReadback,
}

impl VaapiOutputMode {
    pub fn has_readback(self) -> bool {
        !matches!(self, Self::NoReadback)
    }
}

/// Streaming VA-API hardware AV1 decoder backed by an isolated `ffmpeg` worker.
pub struct VaapiAv1Decoder {
    #[cfg(target_os = "linux")]
    child: Child,
    #[cfg(target_os = "linux")]
    stdin: Option<ChildStdin>,
    #[cfg(target_os = "linux")]
    stdout: Option<ChildStdout>,
    width: usize,
    height: usize,
    fps: u32,
    output_mode: VaapiOutputMode,
    device_path: String,
    header_written: bool,
}

impl VaapiAv1Decoder {
    /// Open a hardware-locked VA-API AV1 decoder for `width x height @ fps`.
    ///
    /// Kept for backward compatibility: `readback = true` selects [`VaapiOutputMode::LumaOnly`].
    pub fn open(width: usize, height: usize, fps: u32, readback: bool) -> Result<Self> {
        let mode = if readback {
            VaapiOutputMode::LumaOnly
        } else {
            VaapiOutputMode::NoReadback
        };
        Self::open_with_mode(width, height, fps, mode)
    }

    /// Open a hardware-locked VA-API AV1 decoder with an explicit [`VaapiOutputMode`].
    ///
    /// Fails with an explicit error if VA-API AV1 hardware decode is not genuinely
    /// available on this host or if `ffmpeg` lacks VA-API support.
    pub fn open_with_mode(
        width: usize,
        height: usize,
        fps: u32,
        output_mode: VaapiOutputMode,
    ) -> Result<Self> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (width, height, fps, output_mode);
            bail!("VA-API hardware AV1 decode is only supported on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            use super::VideoCodec;
            if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
                bail!("VA-API decode dimensions {width}x{height} must be non-zero and even");
            }
            let report = super::vaapi::probe_vaapi();
            if !report.availability.is_available() {
                bail!(
                    "VA-API unavailable ({}): {}",
                    report.availability.status_str(),
                    report.availability.detail().unwrap_or("unknown")
                );
            }
            let has_av1_vld = report
                .codecs
                .iter()
                .any(|c| c.codec == VideoCodec::Av1 && c.hw_decode);
            if !has_av1_vld {
                bail!(
                    "VA-API driver ({}) initialized on {} but does not advertise AV1 hardware decode (VAProfileAV1Profile0 + VAEntrypointVLD)",
                    report.driver_vendor.as_deref().unwrap_or("unknown"),
                    report.device_path.as_deref().unwrap_or("unknown"),
                );
            }
            let device_path = report
                .device_path
                .ok_or_else(|| anyhow::anyhow!("VA-API report missing device_path"))?;

            ensure_ffmpeg_supports_vaapi()?;

            let mut cmd = Command::new("ffmpeg");
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-hwaccel",
                "vaapi",
                "-hwaccel_device",
                &device_path,
                "-hwaccel_output_format",
                "vaapi",
                "-flags",
                "low_delay",
                "-c:v",
                "av1",
                "-f",
                "ivf",
                "-i",
                "pipe:0",
                "-an",
            ]);
            match output_mode {
                VaapiOutputMode::LumaOnly => {
                    // Use extractplanes=y instead of `-pix_fmt gray` so ffmpeg
                    // preserves limited-range Y bytes bit-for-bit instead of
                    // running swscale limited->full range expansion.
                    cmd.args([
                        "-vf",
                        "hwdownload,format=nv12,extractplanes=y",
                        "-f",
                        "rawvideo",
                        "pipe:1",
                    ]);
                }
                VaapiOutputMode::FullI420 => {
                    cmd.args([
                        "-vf",
                        "hwdownload,format=nv12",
                        "-pix_fmt",
                        "yuv420p",
                        "-f",
                        "rawvideo",
                        "pipe:1",
                    ]);
                }
                VaapiOutputMode::NoReadback => {
                    cmd.args(["-f", "null", "-"]);
                }
            }
            cmd.stdin(Stdio::piped())
                .stdout(if output_mode.has_readback() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .stderr(Stdio::piped());

            let mut child = cmd
                .spawn()
                .map_err(|e| anyhow::anyhow!("spawning ffmpeg VA-API decoder: {e}"))?;
            let stdin = child.stdin.take();
            let stdout = child.stdout.take();

            Ok(Self {
                child,
                stdin,
                stdout,
                width,
                height,
                fps: fps.max(1),
                output_mode,
                device_path,
                header_written: false,
            })
        }
    }

    pub fn device_path(&self) -> &str {
        &self.device_path
    }

    pub fn readback(&self) -> bool {
        self.output_mode.has_readback()
    }

    pub fn output_mode(&self) -> VaapiOutputMode {
        self.output_mode
    }

    #[cfg(target_os = "linux")]
    pub fn child_pid(&self) -> u32 {
        self.child.id()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn child_pid(&self) -> u32 {
        0
    }

    /// Take the stdout pipe (when `readback == true`) so a reader thread can drain
    /// decoded luma frames concurrently with feeding IVF packets, preventing pipe deadlock.
    #[cfg(target_os = "linux")]
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.stdout.take()
    }

    /// Take the stdin pipe for feeding from a writer thread.
    #[cfg(target_os = "linux")]
    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.stdin.take()
    }

    /// Write the 32-byte IVF header followed by one AV1 access unit wrapped in a
    /// 12-byte IVF frame header.
    pub fn write_access_unit(&mut self, access_unit: &[u8], pts: u64) -> Result<()> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (access_unit, pts);
            bail!("VA-API hardware AV1 decode is only supported on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            let stdin = self
                .stdin
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("VA-API stdin already closed or taken"))?;
            if !self.header_written {
                write_ivf_header(stdin, self.width as u16, self.height as u16, self.fps, 0)?;
                self.header_written = true;
            }
            write_ivf_frame(stdin, access_unit, pts)?;
            Ok(())
        }
    }

    /// Close stdin and wait for the `ffmpeg` worker to exit, surfacing stderr on failure.
    pub fn finish(&mut self) -> Result<()> {
        #[cfg(not(target_os = "linux"))]
        {
            bail!("VA-API hardware AV1 decode is only supported on Linux");
        }
        #[cfg(target_os = "linux")]
        {
            drop(self.stdin.take());
            let status = self
                .child
                .wait()
                .map_err(|e| anyhow::anyhow!("waiting for ffmpeg VA-API worker: {e}"))?;
            if !status.success() {
                let mut err = String::new();
                if let Some(mut se) = self.child.stderr.take() {
                    let _ = se.read_to_string(&mut err);
                }
                bail!("ffmpeg VA-API decoder exited with {status}: {}", err.trim());
            }
            Ok(())
        }
    }
}

impl Drop for VaapiAv1Decoder {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            drop(self.stdin.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Write a standard 32-byte IVF container header (`AV01`).
pub fn write_ivf_header<W: Write>(
    out: &mut W,
    width: u16,
    height: u16,
    fps_num: u32,
    num_frames: u32,
) -> Result<()> {
    let mut hdr = [0u8; 32];
    hdr[0..4].copy_from_slice(b"DKIF");
    hdr[4..6].copy_from_slice(&0u16.to_le_bytes()); // version
    hdr[6..8].copy_from_slice(&32u16.to_le_bytes()); // header size
    hdr[8..12].copy_from_slice(b"AV01");
    hdr[12..14].copy_from_slice(&width.to_le_bytes());
    hdr[14..16].copy_from_slice(&height.to_le_bytes());
    hdr[16..20].copy_from_slice(&fps_num.max(1).to_le_bytes()); // rate (numerator)
    hdr[20..24].copy_from_slice(&1u32.to_le_bytes()); // scale (denominator)
    hdr[24..28].copy_from_slice(&num_frames.to_le_bytes());
    out.write_all(&hdr)?;
    Ok(())
}

/// Write one IVF frame header (`[len u32 LE][pts u64 LE]`) followed by the AV1 OBU payload.
pub fn write_ivf_frame<W: Write>(out: &mut W, payload: &[u8], pts: u64) -> Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| anyhow::anyhow!("AV1 access unit too large for IVF frame"))?;
    let mut hdr = [0u8; 12];
    hdr[0..4].copy_from_slice(&len.to_le_bytes());
    hdr[4..12].copy_from_slice(&pts.to_le_bytes());
    out.write_all(&hdr)?;
    out.write_all(payload)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn ensure_ffmpeg_supports_vaapi() -> Result<()> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-hwaccels"])
        .output()
        .map_err(|e| anyhow::anyhow!("ffmpeg not available for VA-API decode: {e}"))?;
    if !out.status.success() {
        bail!("ffmpeg -hwaccels exited with {}", out.status);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if !text.lines().any(|l| l.trim() == "vaapi") {
        bail!("ffmpeg build does not advertise vaapi hwaccel");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ivf_header_and_frame_layout_are_valid() {
        let mut buf = Vec::new();
        write_ivf_header(&mut buf, 1280, 720, 30, 150).unwrap();
        assert_eq!(buf.len(), 32);
        assert_eq!(&buf[0..4], b"DKIF");
        assert_eq!(&buf[8..12], b"AV01");
        assert_eq!(u16::from_le_bytes(buf[12..14].try_into().unwrap()), 1280);
        assert_eq!(u16::from_le_bytes(buf[14..16].try_into().unwrap()), 720);
        assert_eq!(u32::from_le_bytes(buf[16..20].try_into().unwrap()), 30);
        assert_eq!(u32::from_le_bytes(buf[24..28].try_into().unwrap()), 150);

        write_ivf_frame(&mut buf, &[0x12, 0x34, 0x56], 7).unwrap();
        assert_eq!(buf.len(), 32 + 12 + 3);
        assert_eq!(u32::from_le_bytes(buf[32..36].try_into().unwrap()), 3);
        assert_eq!(u64::from_le_bytes(buf[36..44].try_into().unwrap()), 7);
        assert_eq!(&buf[44..47], &[0x12, 0x34, 0x56]);
    }

    #[test]
    fn open_without_av1_vaapi_fails_explicitly() {
        let probe = super::super::vaapi::probe_vaapi();
        let has_av1_decode = probe.availability.is_available()
            && probe
                .codecs
                .iter()
                .any(|c| c.codec == super::super::VideoCodec::Av1 && c.hw_decode);
        if !has_av1_decode {
            let err = VaapiAv1Decoder::open(64, 64, 15, true)
                .err()
                .expect("must refuse to open when VA-API AV1 decode is unavailable");
            assert!(
                err.to_string().contains("VA-API"),
                "unexpected error: {err}"
            );
        }
    }
}
