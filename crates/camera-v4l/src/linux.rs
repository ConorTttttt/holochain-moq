use super::{yuyv_to_i420, CameraConfig, CameraInfo};
use async_trait::async_trait;
use holochain_moq_video::{FrameQueue, RawVideoFrame, VideoFrameSource, VideoSourceError};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use v4l::{
    buffer::Type, capability::Flags, io::mmap::Stream as MmapStream, io::traits::CaptureStream,
    video::Capture, Device, Format, FourCC,
};

/// Frames buffered between the capture thread and the async consumer. Small on
/// purpose: when the consumer lags, the oldest frame is dropped.
const CAPTURE_QUEUE: usize = 2;
const V4L_BUFFERS: u32 = 4;
/// A camera that sends nothing for this long has failed. Without a limit, a stalled one would block
/// the capture thread, and with it whoever drops the source, for ever.
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const EBUSY: i32 = 16;

fn map_io(context: &str, e: io::Error) -> VideoSourceError {
    if e.raw_os_error() == Some(EBUSY) {
        return VideoSourceError::DeviceUnavailable(format!(
            "{context}: another program is using the camera"
        ));
    }
    match e.kind() {
        io::ErrorKind::PermissionDenied => {
            VideoSourceError::PermissionDenied(format!("{context}: {e}"))
        }
        io::ErrorKind::NotFound => VideoSourceError::DeviceUnavailable(format!("{context}: {e}")),
        _ => VideoSourceError::DeviceDisconnected(format!("{context}: {e}")),
    }
}

/// Enumerate V4L2 nodes by number (empty when there is no camera). One camera can have several,
/// not all of which capture video.
pub fn list_devices() -> Vec<CameraInfo> {
    let mut devices: Vec<_> = v4l::context::enum_devices()
        .into_iter()
        .map(|n| CameraInfo {
            index: n.index(),
            name: n.name().unwrap_or_default(),
            path: n.path().display().to_string(),
        })
        .collect();
    devices.sort_by_key(|d| d.index);
    devices
}

/// Whether a node with these capabilities delivers pictures: many webcams also have one that
/// carries only metadata.
fn captures_video(caps: Flags) -> bool {
    caps.contains(Flags::VIDEO_CAPTURE | Flags::STREAMING)
}

fn open_device(index: usize) -> Result<Device, VideoSourceError> {
    Device::new(index).map_err(|e| map_io(&format!("opening /dev/video{index}"), e))
}

/// The lowest-numbered node that captures video, else why the first refused one could not be used.
fn open_first() -> Result<(usize, Device), VideoSourceError> {
    let mut refused = None;
    for CameraInfo { index, .. } in list_devices() {
        let found = open_device(index).and_then(|dev| {
            let caps = dev
                .query_caps()
                .map_err(|e| map_io(&format!("querying /dev/video{index}"), e))?;
            Ok((dev, caps.capabilities))
        });
        match found {
            Ok((dev, caps)) if captures_video(caps) => return Ok((index, dev)),
            Ok(_) => {}
            Err(e) => {
                refused.get_or_insert(e);
            }
        }
    }
    Err(refused.unwrap_or_else(|| {
        VideoSourceError::DeviceUnavailable("no /dev/video* capture device found".into())
    }))
}

pub struct V4lCameraSource {
    queue: Arc<FrameQueue>,
    error: Arc<Mutex<Option<VideoSourceError>>>,
    stop: Arc<AtomicBool>,
    captured: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
    width: usize,
    height: usize,
    first_frame: Option<RawVideoFrame>,
}

impl V4lCameraSource {
    /// [`Self::open`] without blocking the caller's thread, then wait for the first frame: a
    /// camera that opens but does not deliver (such as one in use) fails here.
    pub async fn start(cfg: CameraConfig) -> Result<Self, VideoSourceError> {
        let mut source = tokio::task::spawn_blocking(move || Self::open(cfg))
            .await
            .map_err(|e| VideoSourceError::DeviceUnavailable(format!("opening it: {e}")))??;
        source.first_frame = source.next_frame().await?;
        Ok(source)
    }

    /// Open the device and start capturing on a dedicated thread. Frames are
    /// delivered as I420; the size is whatever the driver settled on.
    pub fn open(cfg: CameraConfig) -> Result<Self, VideoSourceError> {
        let (index, dev) = match cfg.device_index {
            Some(index) => (index, open_device(index)?),
            None => open_first()?,
        };

        let requested = Format::new(cfg.width, cfg.height, FourCC::new(b"YUYV"));
        let fmt = dev
            .set_format(&requested)
            .map_err(|e| map_io("setting the capture format", e))?;
        if fmt.fourcc != FourCC::new(b"YUYV") {
            return Err(VideoSourceError::UnsupportedFormat(format!(
                "the device delivers {} instead of YUYV",
                fmt.fourcc
            )));
        }
        if let Ok(mut params) = dev.params() {
            params.interval = v4l::Fraction::new(1, cfg.fps.max(1));
            let _ = dev.set_params(&params); // best effort: the driver keeps its nearest rate
        }
        let (width, height, stride) =
            (fmt.width as usize, fmt.height as usize, fmt.stride as usize);
        if width % 2 != 0 || height % 2 != 0 {
            return Err(VideoSourceError::UnsupportedFormat(format!(
                "the device chose an odd frame size {width}x{height}"
            )));
        }

        let queue = Arc::new(FrameQueue::new(CAPTURE_QUEUE));
        let error = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let captured = Arc::new(AtomicU64::new(0));
        let (q, err, stp, cap) = (queue.clone(), error.clone(), stop.clone(), captured.clone());

        let thread = std::thread::Builder::new()
            .name("v4l-capture".into())
            .spawn(move || {
                let mut stream =
                    match MmapStream::with_buffers(&dev, Type::VideoCapture, V4L_BUFFERS) {
                        Ok(s) => s,
                        Err(e) => {
                            *err.lock().unwrap() = Some(map_io("starting the capture stream", e));
                            q.close();
                            return;
                        }
                    };
                stream.set_timeout(FRAME_TIMEOUT);
                let started = Instant::now();
                let mut sequence = 0u64;
                while !stp.load(Ordering::SeqCst) {
                    match stream.next() {
                        Ok((buf, _meta)) => {
                            let ts = started.elapsed().as_millis() as u64;
                            match yuyv_to_i420(buf, width, height, stride) {
                                Ok((y, u, v)) => {
                                    q.push_drop_oldest(RawVideoFrame {
                                        width,
                                        height,
                                        sequence,
                                        capture_timestamp_ms: ts,
                                        y,
                                        u,
                                        v,
                                    });
                                    sequence += 1;
                                    cap.fetch_add(1, Ordering::SeqCst);
                                }
                                Err(e) => {
                                    *err.lock().unwrap() = Some(e);
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            *err.lock().unwrap() = Some(map_io("reading a frame", e));
                            break;
                        }
                    }
                }
                q.close();
            })
            .map_err(|e| VideoSourceError::DeviceUnavailable(format!("capture thread: {e}")))?;

        tracing::info!(index, width, height, "v4l camera opened");
        Ok(Self {
            queue,
            error,
            stop,
            captured,
            thread: Some(thread),
            width,
            height,
            first_frame: None,
        })
    }

    /// The frame size the driver actually delivers.
    pub fn frame_size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Frames read from the device so far.
    pub fn captured_frames(&self) -> u64 {
        self.captured.load(Ordering::SeqCst)
    }

    /// Frames dropped because the consumer fell behind the device.
    pub fn dropped_frames(&self) -> u64 {
        self.queue.dropped()
    }
}

#[async_trait]
impl VideoFrameSource for V4lCameraSource {
    async fn next_frame(&mut self) -> Result<Option<RawVideoFrame>, VideoSourceError> {
        if let Some(frame) = self.first_frame.take() {
            return Ok(Some(frame));
        }
        match self.queue.pop().await {
            Some(frame) => Ok(Some(frame)),
            None => match self.error.lock().unwrap().take() {
                Some(e) => Err(e),
                None => Err(VideoSourceError::Stopped),
            },
        }
    }

    fn dropped_frames(&self) -> u64 {
        self.queue.dropped()
    }

    fn delivered_size(&self) -> Option<(usize, usize)> {
        Some((self.width, self.height))
    }
}

impl Drop for V4lCameraSource {
    /// Stop capturing and release the device: the capture thread exits after
    /// its current frame read (normally one frame period, at most
    /// `FRAME_TIMEOUT`) and is joined here, so no thread or device handle outlives the source.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.queue.close();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_node_that_streams_pictures_counts_as_a_camera() {
        assert!(captures_video(
            Flags::VIDEO_CAPTURE | Flags::STREAMING | Flags::EXT_PIX_FORMAT
        ));
        assert!(!captures_video(Flags::META_CAPTURE | Flags::STREAMING));
        assert!(!captures_video(Flags::VIDEO_OUTPUT | Flags::STREAMING));
    }

    #[test]
    fn a_camera_in_use_says_so() {
        let error = map_io("starting", io::Error::from_raw_os_error(EBUSY));
        assert!(
            matches!(&error, VideoSourceError::DeviceUnavailable(why) if why.contains("another program")),
            "{error:?}"
        );
    }
}
