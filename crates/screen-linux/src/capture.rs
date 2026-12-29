#[cfg(target_os = "linux")]
use crate::portal::Portal;
use async_trait::async_trait;
use holochain_moq_video::{FrameQueue, RawVideoFrame, VideoFrameSource, VideoSourceError};
use std::{
    io::{self, Read},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Instant,
};

/// Frames buffered between the capture thread and the async consumer. Small on
/// purpose: when the consumer lags, the oldest frame is dropped.
const CAPTURE_QUEUE: usize = 2;
/// How much of the tool's stderr is kept for an error message.
const STDERR_KEPT: u64 = 2048;

/// Requested screen capture scaled to `width` x `height` at `fps`.
#[derive(Debug, Clone)]
pub struct ScreenConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// X display (`:0`) in an X11 session. Wayland uses the system picker.
    pub display: Option<String>,
}

impl Default for ScreenConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 15,
            display: None,
        }
    }
}

impl ScreenConfig {
    /// `width` must be a non-zero multiple of 8 and `height` non-zero and even,
    /// so that GStreamer's I420 rows carry no padding and one frame is exactly
    /// `width * height * 3 / 2` bytes.
    pub fn validate(&self) -> Result<(), VideoSourceError> {
        if self.width == 0 || self.width % 8 != 0 || self.height == 0 || self.height % 2 != 0 {
            return Err(VideoSourceError::UnsupportedFormat(format!(
                "screen size {}x{}: width must be a non-zero multiple of 8 and height non-zero and even",
                self.width, self.height
            )));
        }
        if self.fps == 0 {
            return Err(VideoSourceError::UnsupportedFormat(
                "fps must be > 0".into(),
            ));
        }
        Ok(())
    }

    /// The `gst-launch-1.0` arguments: X screen -> scaled, rate-limited I420 on stdout.
    pub fn gst_args(&self) -> Vec<String> {
        let mut src = vec!["ximagesrc".to_string(), "use-damage=false".to_string()];
        if let Some(d) = &self.display {
            src.push(format!("display-name={d}"));
        }
        let mut args = vec!["-q".to_string()];
        args.extend(src);
        self.convert_args(&mut args, false);
        args
    }

    fn convert_args(&self, args: &mut Vec<String>, wayland: bool) {
        args.extend(["!", "videoconvert", "!", "videoscale", "!", "videorate"].map(String::from));
        let mut caps = format!(
            "video/x-raw,format=I420,width={},height={},framerate={}/1",
            self.width, self.height, self.fps
        );
        if wayland {
            // GNOME can advertise 0/1 (variable rate). Fix the output rate so
            // videorate cannot guess it from the first two frames and cause
            // pipewiresrc to disconnect while renegotiating the live stream.
            // Drop early frames without filling gaps in compositor updates.
            args.push("drop-only=true".into());
            args.push(format!("max-rate={}", self.fps));
            caps.push_str(",pixel-aspect-ratio=1/1");
        }
        args.extend(["!".into(), caps]);
        args.extend(["!", "fdsink", "fd=1"].map(String::from));
    }

    #[cfg(target_os = "linux")]
    fn pipewire_args(&self, node: u32) -> Vec<String> {
        let mut args = vec![
            "-q".into(),
            "pipewiresrc".into(),
            "fd=0".into(),
            // The portal returns a node ID. target-object takes a name or object serial.
            format!("path={node}"),
            "on-disconnect=eos".into(),
            "!".into(),
            // GNOME's screen streams offer RGB. Require system memory and
            // conversion to I420 so fdsink gets packed planes at the output size.
            "video/x-raw,format=(string){BGRx,BGRA,RGBx,RGBA,xBGR,ABGR,xRGB,ARGB,BGR,RGB,NV12}"
                .into(),
        ];
        self.convert_args(&mut args, true);
        args
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Backend {
    X11,
    #[cfg(target_os = "linux")]
    Wayland,
}

fn backend(
    session_type: Option<&str>,
    wayland_display: bool,
    x_display: bool,
) -> Result<Backend, VideoSourceError> {
    #[cfg(target_os = "linux")]
    if session_type == Some("wayland") || wayland_display {
        return Ok(Backend::Wayland);
    }
    if !wayland_display && session_type != Some("wayland") && x_display {
        return Ok(Backend::X11);
    }
    Err(VideoSourceError::DeviceUnavailable(
        "screen capture needs a local Wayland or X11 desktop session".into(),
    ))
}

/// A [`VideoFrameSource`] of the screen (Wayland via the portal, or X11).
///
/// Frames arrive as I420 at the requested size. A dedicated thread reads the
/// tool's output; when the consumer falls behind the **oldest** frame is dropped,
/// so latency stays bounded. If the tool exits, the next `next_frame` reports it
/// as `DeviceDisconnected` (never a clean end). Dropping the source kills and
/// reaps the tool and joins the thread.
pub struct ScreenSource {
    queue: Arc<FrameQueue>,
    error: Arc<Mutex<Option<VideoSourceError>>>,
    child: Child,
    thread: Option<JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    portal: Option<Portal>,
    #[cfg(target_os = "linux")]
    first_frame: Option<RawVideoFrame>,
}

impl ScreenSource {
    /// Start screen capture. On Wayland, wait for permission and the first frame.
    pub async fn open(cfg: ScreenConfig) -> Result<Self, VideoSourceError> {
        cfg.validate()?;
        let session = std::env::var("XDG_SESSION_TYPE").ok();
        let has_env = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        match backend(
            session.as_deref(),
            has_env("WAYLAND_DISPLAY") || has_env("WAYLAND_SOCKET"),
            cfg.display.as_ref().is_some_and(|value| !value.is_empty()) || has_env("DISPLAY"),
        )? {
            Backend::X11 => {
                let mut cmd = Command::new("gst-launch-1.0");
                cmd.args(cfg.gst_args());
                Self::from_command(cmd, cfg.width as usize, cfg.height as usize)
            }
            #[cfg(target_os = "linux")]
            Backend::Wayland => Self::open_wayland(cfg).await,
        }
    }

    #[cfg(target_os = "linux")]
    async fn open_wayland(cfg: ScreenConfig) -> Result<Self, VideoSourceError> {
        use std::os::unix::process::CommandExt;
        if cfg.display.is_some() {
            return Err(VideoSourceError::UnsupportedFormat(
                "an X11 display cannot be selected in a Wayland session; use the system picker"
                    .into(),
            ));
        }
        let mut portal = Portal::start();
        let remote = portal.remote().await?;
        let mut cmd = Command::new("gst-launch-1.0");
        cmd.args(cfg.pipewire_args(remote.node))
            .stdin(Stdio::from(remote.fd))
            .stderr(Stdio::inherit());
        // Keep the scoped PipeWire socket in the child only. If the app exits before
        // Rust can run Drop, terminate GStreamer too. The parent check covers fork/exec.
        let parent = std::process::id();
        // SAFETY: the hook uses async-signal-safe syscalls and returns before exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() as u32 != parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        let mut source = Self::spawn(cmd, cfg.width as usize, cfg.height as usize)?;
        source.portal = Some(portal);
        let first_frame =
            tokio::time::timeout(std::time::Duration::from_secs(10), source.next_frame())
                .await
                .map_err(|_| {
                    VideoSourceError::DeviceUnavailable(
                        "the authorised Wayland stream produced no frame within 10 seconds".into(),
                    )
                })??;
        source.first_frame = first_frame;
        Ok(source)
    }

    /// Run `cmd` and read raw I420 frames of `width` x `height` from its stdout.
    pub fn from_command(
        mut cmd: Command,
        width: usize,
        height: usize,
    ) -> Result<Self, VideoSourceError> {
        cmd.stdin(Stdio::null()).stderr(Stdio::piped());
        Self::spawn(cmd, width, height)
    }

    fn spawn(mut cmd: Command, width: usize, height: usize) -> Result<Self, VideoSourceError> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(VideoSourceError::UnsupportedFormat(format!(
                "screen size {width}x{height} must be non-zero and even"
            )));
        }
        let mut child = cmd
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| match e.kind() {
                io::ErrorKind::NotFound => VideoSourceError::DeviceUnavailable(format!(
                    "`{}` not found on PATH",
                    cmd.get_program().to_string_lossy()
                )),
                io::ErrorKind::PermissionDenied => {
                    VideoSourceError::PermissionDenied(e.to_string())
                }
                _ => VideoSourceError::DeviceUnavailable(e.to_string()),
            })?;
        let mut stdout = child.stdout.take().expect("piped");
        // The Wayland tool logs diagnostics to the app's stderr so it cannot block
        // on a private stderr pipe.
        let stderr = child.stderr.take();

        let queue = Arc::new(FrameQueue::new(CAPTURE_QUEUE));
        let error = Arc::new(Mutex::new(None));
        let (q, err) = (queue.clone(), error.clone());
        let thread = std::thread::Builder::new()
            .name("screen-capture".into())
            .spawn(move || {
                let (luma, chroma) = (width * height, (width / 2) * (height / 2));
                let mut buf = vec![0u8; luma + 2 * chroma];
                let started = Instant::now();
                let mut sequence = 0u64;
                loop {
                    if let Err(e) = stdout.read_exact(&mut buf) {
                        let mut tail = String::new();
                        if let Some(mut stderr) = stderr {
                            let _ = (&mut stderr).take(STDERR_KEPT).read_to_string(&mut tail);
                        }
                        *err.lock().unwrap() = Some(VideoSourceError::DeviceDisconnected(format!(
                            "the capture process ended ({e}) {}",
                            tail.trim()
                        )));
                        break;
                    }
                    q.push_drop_oldest(RawVideoFrame {
                        width,
                        height,
                        sequence,
                        capture_timestamp_ms: started.elapsed().as_millis() as u64,
                        y: buf[..luma].to_vec(),
                        u: buf[luma..luma + chroma].to_vec(),
                        v: buf[luma + chroma..].to_vec(),
                    });
                    sequence += 1;
                }
                q.close();
            });
        let thread = thread.map_err(|e| {
            let _ = child.kill();
            let _ = child.wait();
            VideoSourceError::DeviceUnavailable(format!("capture thread: {e}"))
        })?;

        Ok(Self {
            queue,
            error,
            child,
            thread: Some(thread),
            #[cfg(target_os = "linux")]
            portal: None,
            #[cfg(target_os = "linux")]
            first_frame: None,
        })
    }

    fn stop(&mut self) {
        self.queue.close();
        if let Some(thread) = self.thread.take() {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = thread.join();
        }
        #[cfg(target_os = "linux")]
        {
            self.portal.take();
            self.first_frame.take();
        }
    }

    /// Frames dropped because the consumer fell behind the capture.
    pub fn dropped_frames(&self) -> u64 {
        self.queue.dropped()
    }
}

#[async_trait]
impl VideoFrameSource for ScreenSource {
    async fn next_frame(&mut self) -> Result<Option<RawVideoFrame>, VideoSourceError> {
        if self.thread.is_none() {
            return Err(VideoSourceError::Stopped);
        }
        #[cfg(target_os = "linux")]
        let next = if let Some(portal) = &mut self.portal {
            let next = async {
                match self.first_frame.take() {
                    Some(frame) => Some(frame),
                    None => self.queue.pop().await,
                }
            };
            tokio::select! {
                biased;
                error = portal.ended() => {
                    self.stop();
                    return Err(error);
                }
                next = next => next,
            }
        } else {
            self.queue.pop().await
        };
        #[cfg(not(target_os = "linux"))]
        let next = self.queue.pop().await;
        match next {
            Some(frame) => Ok(Some(frame)),
            None => {
                let error = self
                    .error
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap_or(VideoSourceError::Stopped);
                self.stop();
                Err(error)
            }
        }
    }

    fn dropped_frames(&self) -> u64 {
        self.queue.dropped()
    }

    fn subprocess_pid(&self) -> Option<u32> {
        self.thread.as_ref().map(|_| self.child.id())
    }
}

impl Drop for ScreenSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn config_validation_and_pipeline() {
        assert!(ScreenConfig::default().validate().is_ok());
        for (w, h, f) in [(0, 8, 15), (12, 8, 15), (16, 7, 15), (16, 8, 0)] {
            let cfg = ScreenConfig {
                width: w,
                height: h,
                fps: f,
                display: None,
            };
            assert!(
                matches!(cfg.validate(), Err(VideoSourceError::UnsupportedFormat(_))),
                "{w}x{h}@{f}"
            );
        }
        let args = ScreenConfig {
            width: 640,
            height: 360,
            fps: 10,
            display: Some(":1".into()),
        }
        .gst_args()
        .join(" ");
        assert!(
            args.contains("ximagesrc use-damage=false display-name=:1"),
            "{args}"
        );
        assert!(
            args.contains("video/x-raw,format=I420,width=640,height=360,framerate=10/1"),
            "{args}"
        );
        assert!(args.ends_with("fdsink fd=1"), "{args}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wayland_takes_precedence_over_xwayland_and_uses_the_authorised_node() {
        assert_eq!(
            backend(Some("wayland"), false, true).unwrap(),
            Backend::Wayland
        );
        assert_eq!(backend(None, true, true).unwrap(), Backend::Wayland);
        assert_eq!(backend(Some("x11"), false, true).unwrap(), Backend::X11);
        assert_eq!(backend(None, false, true).unwrap(), Backend::X11);
        assert!(backend(None, false, false).is_err());

        let args = ScreenConfig::default().pipewire_args(42).join(" ");
        assert!(args.starts_with("-q pipewiresrc fd=0 path=42 on-disconnect=eos"));
        assert!(args.contains("videorate drop-only=true max-rate=15"));
        assert!(args.contains("video/x-raw,format=I420,width=1280,height=720,framerate=15/1"));
        assert!(args.ends_with("fdsink fd=1"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wayland_variable_rate_input_is_limited_without_repeating_frames() {
        for element in [
            "videotestsrc",
            "capssetter",
            "videoconvert",
            "videoscale",
            "videorate",
            "fdsink",
        ] {
            if !Command::new("gst-inspect-1.0")
                .arg(element)
                .output()
                .is_ok_and(|output| output.status.success())
            {
                eprintln!("skipping variable-rate GStreamer test: {element} unavailable");
                return;
            }
        }
        let config = ScreenConfig {
            width: 320,
            height: 240,
            ..ScreenConfig::default()
        };
        let frame_len = 320 * 240 * 3 / 2;

        // Present compositor-style variable-rate caps with either continuous
        // motion or sparse updates. The original pipeline guessed a new rate
        // from the first two buffers, then exceeded the limit at 30 FPS.
        for (input_fps, expected_frames) in [(30, 45), (5, 90)] {
            let mut args = ["-q", "videotestsrc", "num-buffers=90", "pattern=ball", "!"]
                .map(String::from)
                .to_vec();
            args.push(format!(
                "video/x-raw,format=BGRA,width=640,height=480,framerate={input_fps}/1"
            ));
            args.extend(
                [
                    "!",
                    "capssetter",
                    "caps=video/x-raw,framerate=0/1,max-framerate=30/1",
                ]
                .map(String::from),
            );
            config.convert_args(&mut args, true);

            let output = Command::new("gst-launch-1.0").args(args).output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout.len(), expected_frames * frame_len);
            assert!(
                output
                    .stdout
                    .chunks_exact(frame_len)
                    .any(|frame| frame != &output.stdout[..frame_len])
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wayland_variable_rate_input_is_capped_across_profiles() {
        for element in [
            "videotestsrc",
            "capssetter",
            "videoconvert",
            "videoscale",
            "videorate",
            "fdsink",
        ] {
            if !Command::new("gst-inspect-1.0")
                .arg(element)
                .output()
                .is_ok_and(|output| output.status.success())
            {
                eprintln!("skipping multi-rate GStreamer test: {element} unavailable");
                return;
            }
        }
        // Verify 60 FPS variable-rate compositor input is capped to 15 FPS (1/4) and 30 FPS (1/2)
        // without repeating frames or renegotiating above the configured target.
        for (target_fps, input_fps, num_buffers, expected_frames) in [
            (15u32, 60u32, 120u32, 30usize),
            (30u32, 60u32, 120u32, 60usize),
        ] {
            let config = ScreenConfig {
                width: 320,
                height: 240,
                fps: target_fps,
                display: None,
            };
            let frame_len = 320 * 240 * 3 / 2;
            let mut args = [
                "-q",
                "videotestsrc",
                &format!("num-buffers={num_buffers}"),
                "pattern=ball",
                "!",
            ]
            .map(String::from)
            .to_vec();
            args.push(format!(
                "video/x-raw,format=BGRA,width=640,height=480,framerate={input_fps}/1"
            ));
            args.extend(
                [
                    "!",
                    "capssetter",
                    "caps=video/x-raw,framerate=0/1,max-framerate=60/1",
                ]
                .map(String::from),
            );
            config.convert_args(&mut args, true);

            let output = Command::new("gst-launch-1.0").args(args).output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                output.stdout.len(),
                expected_frames * frame_len,
                "target={target_fps}fps input={input_fps}fps"
            );
        }
    }

    #[tokio::test]
    async fn frames_are_read_as_i420_in_order_then_the_end_is_an_error() {
        // 16x8 I420 = 192 bytes per frame; the child writes exactly 3 frames, faster
        // than this test consumes them, so the bounded queue may drop the oldest.
        let mut src = ScreenSource::from_command(sh("yes | head -c 576"), 16, 8).unwrap();
        let mut frames = vec![];
        let end = loop {
            match src.next_frame().await {
                Ok(Some(f)) => frames.push(f),
                Ok(None) => panic!("a live source never ends cleanly"),
                Err(e) => break e,
            }
        };
        assert!(
            matches!(end, VideoSourceError::DeviceDisconnected(_)),
            "{end:?}"
        );
        assert!(!frames.is_empty() && frames.len() <= 3);
        for f in &frames {
            f.validate().unwrap();
            assert_eq!((f.width, f.height), (16, 8));
            assert!(f.sequence < 3);
            // `yes` writes "y\n" repeatedly: each plane starts on a 'y'.
            assert_eq!((f.y[0], f.y[1], f.u[0], f.v[0]), (b'y', b'\n', b'y', b'y'));
        }
        assert!(frames.windows(2).all(|w| w[0].sequence < w[1].sequence
            && w[0].capture_timestamp_ms <= w[1].capture_timestamp_ms));
        // Every frame is accounted for: delivered, or dropped and counted.
        assert_eq!(frames.len() as u64 + src.dropped_frames(), 3);
    }

    #[tokio::test]
    async fn a_missing_tool_is_a_typed_error() {
        let r = ScreenSource::from_command(Command::new("definitely-not-a-real-tool"), 16, 8);
        assert!(matches!(r, Err(VideoSourceError::DeviceUnavailable(_))));
    }

    #[tokio::test]
    async fn dropping_the_source_stops_the_capture_process() {
        // Would run forever if drop did not kill the child and join the thread.
        // Spawn the producer directly so killing the child also closes the pipe.
        let src = ScreenSource::from_command(Command::new("yes"), 16, 8).unwrap();
        drop(src);
    }
}
