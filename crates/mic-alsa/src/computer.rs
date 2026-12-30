//! What this computer plays: every app and every notification, but no microphone.
//!
//! ```text
//! parec (child process, records the "monitor" of the default output)
//!     -> the same capture thread, frames and queue as the microphone
//! ```
//!
//! Requirements: a PulseAudio server, or PipeWire with `pipewire-pulse`, and the `parec` tool
//! (package `pulseaudio-utils`). While nothing plays, silence is delivered. Depending on the
//! output, its volume setting also changes what is recorded.
//!
//! # Never a microphone
//!
//! When an output disappears, e.g. an unplugged headset, the sound server moves its recordings to
//! another device. PulseAudio takes the default *input*, which would put the microphone on air
//! without anyone choosing it. So `parec` is asked to report the device it records, and the capture
//! ends with an error unless that is the monitor of an output. `parec` reports a move before it
//! writes samples from the new device, and the report is read before those samples are used.

use crate::{MicrophoneConfig, MicrophoneSource};
use async_trait::async_trait;
use holochain_moq_audio::{AudioFrame, AudioFrameSource, AudioSourceError};

/// Requested format. Honored exactly: the sound server converts.
#[derive(Debug, Clone)]
pub struct ComputerSoundConfig {
    /// 8_000..=192_000 Hz.
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: u16,
    /// Samples per channel in each `AudioFrame`: 1..=`sample_rate`.
    pub frame_samples: usize,
    /// Frames buffered for the consumer, 1..=1024; the oldest is dropped when full.
    pub queue_frames: usize,
}

/// The sound this computer plays, as an [`AudioFrameSource`]. See the module docs.
pub struct ComputerSoundSource(MicrophoneSource);

impl ComputerSoundSource {
    /// Validate the configuration and start recording the default output.
    pub fn open(cfg: ComputerSoundConfig) -> Result<Self, AudioSourceError> {
        let cfg = MicrophoneConfig {
            device: None,
            sample_rate: cfg.sample_rate,
            channels: cfg.channels,
            frame_samples: cfg.frame_samples,
            queue_frames: cfg.queue_frames,
        };
        cfg.validate()?;
        platform::open(cfg).map(Self)
    }

    /// Frames dropped because the consumer fell behind.
    pub fn dropped_frames(&self) -> u64 {
        self.0.dropped_frames()
    }
}

#[async_trait]
impl AudioFrameSource for ComputerSoundSource {
    /// Never `Ok(None)`: the sound of a computer has no natural end.
    async fn next_frame(&mut self) -> Result<Option<AudioFrame>, AudioSourceError> {
        self.0.next_frame().await
    }
}

#[cfg(not(unix))]
mod platform {
    use super::*;

    pub(super) fn open(_: MicrophoneConfig) -> Result<MicrophoneSource, AudioSourceError> {
        Err(AudioSourceError::DeviceUnavailable(
            "recording this computer's sound needs PulseAudio or PipeWire".into(),
        ))
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use crate::capture_loop;
    use std::{
        io::{self, Read},
        os::{fd::OwnedFd, unix::net::UnixStream},
        process::Command,
    };

    pub(super) fn open(cfg: MicrophoneConfig) -> Result<MicrophoneSource, AudioSourceError> {
        let mut cmd = Command::new("parec");
        cmd.args(parec_args(&cfg));
        tracing::info!(rate = cfg.sample_rate, "recording this computer's sound");
        spawn(cmd, cfg)
    }

    fn parec_args(cfg: &MicrophoneConfig) -> Vec<String> {
        [
            // Reports the device, see `Reports`.
            "--verbose".to_string(),
            "--device=@DEFAULT_MONITOR@".to_string(),
            "--client-name=holochain-moq".to_string(),
            "--raw".to_string(),
            "--format=s16le".to_string(),
            format!("--rate={}", cfg.sample_rate),
            format!("--channels={}", cfg.channels),
            "--latency-msec=20".to_string(),
        ]
        .into()
    }

    /// Run `cmd`, which must behave like `parec --verbose`.
    pub(super) fn spawn(
        mut cmd: Command,
        cfg: MicrophoneConfig,
    ) -> Result<MicrophoneSource, AudioSourceError> {
        // A socket and not a pipe: the standard library can read it without waiting.
        let failed = |e: io::Error| AudioSourceError::DeviceUnavailable(format!("reports: {e}"));
        let (reports, theirs) = UnixStream::pair().map_err(failed)?;
        reports.set_nonblocking(true).map_err(failed)?;
        cmd.env("LC_ALL", "C").stderr(OwnedFd::from(theirs));
        let mut reports = Reports::new(reports);
        MicrophoneSource::run(cmd, cfg, "pulseaudio-utils", move |pipes, cfg, queue, stop| {
            let stdout = pipes.stdout.expect("piped stdout");
            capture_loop(stdout, cfg, queue, stop, || reports.check())
                .map_err(|e| reports.explain(e))
        })
    }

    /// What `parec --verbose` says on its standard error.
    pub(super) struct Reports<R> {
        from: R,
        line: Vec<u8>,
        /// Whether the output's monitor is being recorded.
        on_monitor: bool,
        failure: Option<String>,
    }

    /// Longer lines are cut: every one that matters is much shorter.
    const MAX_LINE: usize = 1024;

    impl<R: Read> Reports<R> {
        pub(super) fn new(from: R) -> Self {
            Self {
                from,
                line: Vec::new(),
                on_monitor: false,
                failure: None,
            }
        }

        /// Read what was reported so far. An error unless the monitor of an output is recorded.
        pub(super) fn check(&mut self) -> Result<(), AudioSourceError> {
            let mut buf = [0u8; 1024];
            loop {
                match self.from.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        for &byte in &buf[..n] {
                            self.push(byte)?;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => {
                        return Err(AudioSourceError::DeviceDisconnected(format!(
                            "reading the reports of the recorder: {e}"
                        )))
                    }
                }
            }
            if self.on_monitor {
                Ok(())
            } else {
                Err(AudioSourceError::DeviceUnavailable(
                    "the recorder did not say which device it records".into(),
                ))
            }
        }

        /// The error of the recorder itself, if it reported one, instead of what followed from it.
        pub(super) fn explain(&mut self, error: AudioSourceError) -> AudioSourceError {
            match self.failure.take() {
                Some(why) => AudioSourceError::DeviceUnavailable(why),
                None => error,
            }
        }

        fn push(&mut self, byte: u8) -> Result<(), AudioSourceError> {
            // The running time is rewritten in place, with a carriage return.
            if byte != b'\n' && byte != b'\r' {
                if self.line.len() < MAX_LINE {
                    self.line.push(byte);
                }
                return Ok(());
            }
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
            let device = ["Connected to device ", "Stream moved to device "]
                .iter()
                .find_map(|start| line.strip_prefix(start))
                .and_then(|rest| rest.split(' ').next());
            if let Some(device) = device {
                self.on_monitor = device.ends_with(".monitor");
                if !self.on_monitor {
                    return Err(AudioSourceError::DeviceDisconnected(format!(
                        "the sound output is gone, and {device} is not one"
                    )));
                }
            } else if ["Stream error: ", "Connection failure: "]
                .iter()
                .any(|start| line.starts_with(start))
            {
                self.failure = Some(line);
            }
            Ok(())
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{platform::*, *};
    use std::process::Command;

    const CONNECTED: &str = "Connected to device out.monitor (index: 0, suspended: no).\n";

    fn check(text: &str) -> Result<(), AudioSourceError> {
        Reports::new(text.as_bytes()).check()
    }

    #[test]
    fn only_the_monitor_of_an_output_is_accepted() {
        let start = "Opening a recording stream.\nConnection established.\x1b[K \n";
        let time = "Time: 0.02 sec; Latency: 10 usec.        \r";
        check(&format!("{start}{CONNECTED}{time}{time}")).unwrap();
        // Headphones were plugged in: another output.
        let moved = "Stream moved to device usb.monitor (2, not suspended).\x1b[K \n";
        check(&format!("{CONNECTED}{time}{moved}")).unwrap();
        // The output was unplugged, and the server chose the microphone.
        let microphone = "Stream moved to device alsa_input.usb (2, not suspended).\x1b[K \n";
        let error = check(&format!("{CONNECTED}{time}{microphone}")).unwrap_err();
        assert!(matches!(error, AudioSourceError::DeviceDisconnected(_)));
        assert!(error.to_string().contains("alsa_input.usb"), "{error}");
        assert!(check("Connected to device alsa_input.usb (index: 1, suspended: no).\n").is_err());
        assert!(check(start).is_err(), "no device was reported");
    }

    fn config() -> MicrophoneConfig {
        MicrophoneConfig {
            device: None,
            sample_rate: 48_000,
            channels: 2,
            frame_samples: 480,
            queue_frames: 64,
        }
    }

    /// A recorder that runs this script instead of `parec`.
    fn recorder(script: &str) -> ComputerSoundSource {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        ComputerSoundSource(spawn(cmd, config()).unwrap())
    }

    #[tokio::test]
    async fn nothing_recorded_after_a_move_to_the_microphone_is_delivered() {
        // 1920 bytes are one frame: zeros from the output, then other bytes from the microphone.
        let mut source = recorder(
            "echo 'Connected to device out.monitor (index: 0, suspended: no).' >&2
             head -c 1920 /dev/zero; sleep 0.5
             echo 'Stream moved to device mic (2, not suspended).' >&2
             head -c 19200 /dev/zero | tr '\\0' 'x'; exec sleep 5",
        );
        let first = source.next_frame().await.unwrap().unwrap();
        first.validate().unwrap();
        assert!(first.samples.iter().all(|s| *s == 0));
        let error = source.next_frame().await.unwrap_err();
        assert!(error.to_string().contains("mic is not one"), "{error}");
    }

    #[tokio::test]
    async fn the_recorders_own_error_is_reported() {
        let mut source = recorder("echo 'Stream error: No such entity' >&2; exit 1");
        let error = source.next_frame().await.unwrap_err();
        assert!(error.to_string().contains("No such entity"), "{error}");
    }

    #[test]
    fn a_missing_recorder_names_its_package() {
        let error = spawn(Command::new("/nonexistent/parec-for-test"), config())
            .err()
            .unwrap();
        assert!(error.to_string().contains("pulseaudio-utils"), "{error}");
    }
}
