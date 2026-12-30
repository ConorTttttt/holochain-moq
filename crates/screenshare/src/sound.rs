//! The optional sound of a share: opened before the share is announced, sent beside the video on
//! the same connections, and never able to stop the video.
//!
//! ```text
//! AudioFrameSource -> (silence while muted) -> Opus -> track `screen.audio`
//! AudioInfo (format, later the sync point)          -> track `screen.audio-info`
//! ```

use anyhow::Context;
use async_trait::async_trait;
use holochain_moq_audio::{AudioFrameSource, AudioSourceError};
use holochain_moq_audio_transport::{
    audio_info_track, audio_track, to_media_object, AudioInfo, AudioTransportError, SyncPoint,
};
use holochain_moq_codec_opus::AudioEncoder;
use holochain_moq_mic_alsa::{MicrophoneConfig, MicrophoneSource};
use holochain_moq_realtime::{MediaPublication, Publication, TrackHandle, TrackSpec};
use holochain_moq_video::{RawVideoFrame, VideoFrameSource, VideoSourceError};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const SAMPLE_RATE: u32 = 48_000;
/// 20 ms, the usual Opus packet.
const PACKET_SAMPLES: u32 = 960;
/// How much a microphone may buffer while the encoder is busy: 320 ms.
const MICROPHONE_QUEUE: usize = 16;
/// How long a microphone may take to deliver its first samples.
const MICROPHONE_START: Duration = Duration::from_secs(5);
/// Audio frames to watch both clocks for before relating them: one second of 20 ms frames.
const SYNC_AFTER: u32 = 50;

/// The sound for one share: an open source and its format.
pub struct ShareSound {
    source: Box<dyn AudioFrameSource>,
    format: AudioInfo,
    handle: SoundHandle,
}

impl ShareSound {
    /// `source` must deliver frames of exactly this format, which must be one Opus has.
    pub fn new(
        source: Box<dyn AudioFrameSource>,
        sample_rate: u32,
        channels: u16,
        samples_per_channel: u32,
    ) -> Result<Self, AudioTransportError> {
        let format = AudioInfo {
            sample_rate,
            channels,
            samples_per_channel,
            sync: None,
        };
        format.encode()?; // checks the format
        Ok(Self {
            source,
            format,
            handle: SoundHandle::default(),
        })
    }

    /// Open the microphone (`None`: the first one found) in mono at 48 kHz. Returns once it really
    /// delivers samples, so a missing, busy or forbidden device is an error here and not a silent
    /// share. Needs `arecord`; see `holochain_moq_mic_alsa`.
    pub async fn microphone(device: Option<String>) -> anyhow::Result<Self> {
        let mut source = MicrophoneSource::open(MicrophoneConfig {
            device,
            sample_rate: SAMPLE_RATE,
            channels: 1,
            frame_samples: PACKET_SAMPLES as usize,
            queue_frames: MICROPHONE_QUEUE,
        })
        .context("opening the microphone")?;
        wait_for_sound(&mut source, MICROPHONE_START)
            .await
            .context("opening the microphone")?;
        Ok(Self::new(
            Box::new(source),
            SAMPLE_RATE,
            1,
            PACKET_SAMPLES,
        )?)
    }

    /// Controls and observes the sound while it is shared.
    pub fn handle(&self) -> SoundHandle {
        self.handle.clone()
    }
}

/// Take the first frame of a source, to prove that it works.
async fn wait_for_sound(
    source: &mut dyn AudioFrameSource,
    limit: Duration,
) -> Result<(), AudioSourceError> {
    match tokio::time::timeout(limit, source.next_frame()).await {
        Ok(Ok(Some(_))) => Ok(()),
        Ok(Ok(None)) => Err(AudioSourceError::Stopped),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(AudioSourceError::DeviceUnavailable(format!(
            "no sound arrived within {limit:?}"
        ))),
    }
}

/// What the sound of a share is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoundState {
    /// Nothing has been sent yet.
    Starting,
    /// Packets are being sent (silent ones while muted).
    Live,
    /// No more sound in this share. `error` says why, unless the source or the share just ended.
    Ended { error: Option<String> },
}

/// A cheap, cloneable handle on the sound of a share.
#[derive(Clone)]
pub struct SoundHandle {
    muted: Arc<AtomicBool>,
    state: Arc<Mutex<SoundState>>,
}

impl Default for SoundHandle {
    fn default() -> Self {
        Self {
            muted: Arc::default(),
            state: Arc::new(Mutex::new(SoundState::Starting)),
        }
    }
}

impl SoundHandle {
    /// While muted, silence is sent instead of the source's samples. The source stays open and the
    /// audio positions go on, so viewers stay in sync. Takes effect with the next frame.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> SoundState {
        self.state.lock().unwrap().clone()
    }

    fn live(&self) {
        *self.state.lock().unwrap() = SoundState::Live;
    }

    /// The first ending is kept.
    fn ended(&self, error: Option<String>) {
        let mut state = self.state.lock().unwrap();
        if !matches!(*state, SoundState::Ended { .. }) {
            *state = SoundState::Ended { error };
        }
    }
}

/// The tracks of the sound beside `video_track`, in the order [`SoundPublisher::new`] takes them.
/// Both go before the video: they are small, and late sound is worse than a late picture.
pub(crate) fn tracks(video_track: &str) -> Vec<TrackSpec> {
    [audio_track(video_track), audio_info_track(video_track)]
        .map(|name| TrackSpec { name, priority: 1 })
        .into()
}

/// A [`ShareSound`] with its tracks. Dropping it ends both tracks and releases the source.
pub(crate) struct SoundPublisher {
    sound: ShareSound,
    packets: TrackHandle,
    info: TrackHandle,
}

impl Drop for SoundPublisher {
    fn drop(&mut self) {
        self.sound.handle.ended(None);
    }
}

impl SoundPublisher {
    /// `handles`: those of [`tracks`].
    pub(crate) fn new(sound: ShareSound, handles: Vec<TrackHandle>) -> Self {
        let mut handles = handles.into_iter();
        let mut next = || handles.next().expect("one handle for each track");
        Self {
            sound,
            packets: next(),
            info: next(),
        }
    }

    /// Send the sound until its source ends or fails. Never fails itself: the caller goes on with
    /// the video, and the reason is in [`SoundHandle::state`].
    pub(crate) async fn publish(mut self, video: VideoClock) {
        let result = send(&mut self.sound, &mut self.packets, &mut self.info, &video).await;
        if let Err(error) = &result {
            tracing::warn!(%error, "the sound of the share failed; the video continues");
        }
        self.sound.handle.ended(result.err().map(|e| e.to_string()));
    }
}

async fn send(
    sound: &mut ShareSound,
    packets: &mut impl MediaPublication,
    info: &mut impl Publication,
    video: &VideoClock,
) -> Result<(), AudioTransportError> {
    let mut format = sound.format;
    let mut encoder = AudioEncoder::new(format.opus_config())?;
    info.send(format.encode()?)
        .await
        .map_err(AudioTransportError::Publish)?;
    // The transport keeps only the newest packet, so packets of a late, bunched delivery need some
    // time between them. This still catches up four times faster than real time.
    let spacing = duration_of(format.samples_per_channel.into(), format.sample_rate) / 4;
    let mut audio_start = Start::default();
    let mut observed = 0;
    while let Some(mut frame) = sound.source.next_frame().await? {
        let now = Instant::now();
        if frame.samples_per_channel() != format.samples_per_channel as usize {
            return Err(AudioSourceError::UnsupportedFormat(format!(
                "a frame of {} samples instead of {}",
                frame.samples_per_channel(),
                format.samples_per_channel
            ))
            .into());
        }
        audio_start.observe(
            now,
            duration_of(frame.next_start_sample(), format.sample_rate),
        );
        if format.sync.is_none() {
            if let Some(video_start) = video.start() {
                observed += 1;
                if observed >= SYNC_AFTER {
                    format.sync = audio_start
                        .0
                        .map(|audio| sync_point(audio, video_start, now, format.sample_rate));
                    info.send(format.encode()?)
                        .await
                        .map_err(AudioTransportError::Publish)?;
                }
            }
        }
        if sound.handle.is_muted() {
            frame.samples.fill(0);
        }
        let packet = to_media_object(&encoder.encode(&frame)?);
        packets
            .send_object(&packet)
            .await
            .map_err(AudioTransportError::Publish)?;
        sound.handle.live();
        tokio::time::sleep(spacing).await;
    }
    Ok(())
}

fn duration_of(samples: u64, sample_rate: u32) -> Duration {
    Duration::from_micros(holochain_moq_audio::timestamp_us_for(samples, sample_rate))
}

/// When position 0 of a media clock was, on this process's monotonic clock.
///
/// Used once, to tell viewers how the two media clocks relate; the positions themselves always
/// come from the sources. Media can be seen late (queues, a busy machine) but never early, so the
/// earliest observation is the best one.
#[derive(Debug, Clone, Copy, Default)]
struct Start(Option<Instant>);

impl Start {
    /// Media up to `position` is there `now`.
    fn observe(&mut self, now: Instant, position: Duration) {
        if let Some(start) = now.checked_sub(position) {
            self.0 = Some(self.0.map_or(start, |known| known.min(start)));
        }
    }
}

/// The two positions that are `now`.
fn sync_point(audio: Instant, video: Instant, now: Instant, sample_rate: u32) -> SyncPoint {
    let audio = now.saturating_duration_since(audio).as_micros();
    let video = now.saturating_duration_since(video).as_millis();
    SyncPoint {
        audio_start_sample: (audio * u128::from(sample_rate) / 1_000_000) as u64,
        video_timestamp_ms: video as u64,
    }
}

/// The start of the video clock, shared between [`TimedVideo`] and the sound.
#[derive(Clone, Default)]
pub(crate) struct VideoClock(Arc<Mutex<Start>>);

impl VideoClock {
    fn start(&self) -> Option<Instant> {
        self.0.lock().unwrap().0
    }
}

/// A video source, unchanged, whose clock is observed.
pub(crate) struct TimedVideo {
    inner: Box<dyn VideoFrameSource>,
    clock: VideoClock,
}

impl TimedVideo {
    pub(crate) fn new(inner: Box<dyn VideoFrameSource>, clock: VideoClock) -> Self {
        Self { inner, clock }
    }
}

#[async_trait]
impl VideoFrameSource for TimedVideo {
    async fn next_frame(&mut self) -> Result<Option<RawVideoFrame>, VideoSourceError> {
        let frame = self.inner.next_frame().await?;
        if let Some(frame) = &frame {
            self.clock.0.lock().unwrap().observe(
                Instant::now(),
                Duration::from_millis(frame.capture_timestamp_ms),
            );
        }
        Ok(frame)
    }

    fn dropped_frames(&self) -> u64 {
        self.inner.dropped_frames()
    }

    fn delivered_size(&self) -> Option<(usize, usize)> {
        self.inner.delivered_size()
    }

    fn subprocess_pid(&self) -> Option<u32> {
        self.inner.subprocess_pid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use holochain_moq_audio::{AudioFrame, SyntheticAudioFrameSource};
    use holochain_moq_realtime::MediaObject;

    #[derive(Default)]
    struct Recorder {
        packets: Vec<(Instant, MediaObject)>,
        messages: Vec<Bytes>,
    }

    #[async_trait]
    impl MediaPublication for Recorder {
        async fn send_object(&mut self, object: &MediaObject) -> anyhow::Result<()> {
            self.packets.push((Instant::now(), object.clone()));
            Ok(())
        }
    }

    #[async_trait]
    impl Publication for Recorder {
        async fn send(&mut self, payload: Bytes) -> anyhow::Result<()> {
            self.messages.push(payload);
            Ok(())
        }
    }

    fn sound(frames: u64, samples: usize) -> ShareSound {
        let source = SyntheticAudioFrameSource::new(SAMPLE_RATE, 1, samples, frames);
        ShareSound::new(Box::new(source), SAMPLE_RATE, 1, PACKET_SAMPLES).unwrap()
    }

    #[tokio::test]
    async fn a_burst_is_spread_out_and_complete() {
        let (mut packets, mut info) = (Recorder::default(), Recorder::default());
        let video = VideoClock::default();
        send(&mut sound(7, 960), &mut packets, &mut info, &video)
            .await
            .unwrap();
        let sent: Vec<u64> = packets.packets.iter().map(|(_, o)| o.sequence).collect();
        assert_eq!(sent, [0, 1, 2, 3, 4, 5, 6]);
        for pair in packets.packets.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            assert!(gap >= Duration::from_millis(5), "{gap:?}");
        }
        // No video was seen, so the two clocks cannot be related.
        assert_eq!(info.messages.len(), 1);
        assert_eq!(AudioInfo::decode(&info.messages[0]).unwrap().sync, None);
    }

    #[tokio::test]
    async fn the_sync_point_is_sent_once_when_both_clocks_are_known() {
        let (mut packets, mut info) = (Recorder::default(), Recorder::default());
        let video = VideoClock::default();
        video
            .0
            .lock()
            .unwrap()
            .observe(Instant::now(), Duration::from_millis(500));
        let frames = u64::from(SYNC_AFTER) + 5;
        send(&mut sound(frames, 960), &mut packets, &mut info, &video)
            .await
            .unwrap();
        assert_eq!(info.messages.len(), 2, "the format, then the sync point");
        let sync = AudioInfo::decode(&info.messages[1]).unwrap().sync.unwrap();
        assert!(sync.video_timestamp_ms >= 500, "{sync:?}");
        assert!(sync.audio_start_sample >= u64::from(SYNC_AFTER) * 960);
    }

    #[tokio::test]
    async fn frames_of_another_size_are_an_error() {
        let (mut packets, mut info) = (Recorder::default(), Recorder::default());
        let result = send(
            &mut sound(3, 480),
            &mut packets,
            &mut info,
            &VideoClock::default(),
        )
        .await;
        assert!(matches!(
            result,
            Err(AudioTransportError::Source(
                AudioSourceError::UnsupportedFormat(_)
            ))
        ));
        assert!(packets.packets.is_empty());
    }

    #[test]
    fn a_format_opus_does_not_have_is_refused() {
        let source = || Box::new(SyntheticAudioFrameSource::new(44_100, 1, 882, 1));
        assert!(ShareSound::new(source(), 44_100, 1, 882).is_err());
    }

    #[test]
    fn the_earliest_observation_gives_the_start_of_a_clock() {
        let begin = Instant::now();
        let at = |ms| begin + Duration::from_millis(ms);
        let mut start = Start::default();
        // Positions 100, 200 and 300 ms, seen 40, 5 and 90 ms late.
        start.observe(at(1_140), Duration::from_millis(100));
        start.observe(at(1_205), Duration::from_millis(200));
        start.observe(at(1_390), Duration::from_millis(300));
        assert_eq!(start.0, Some(at(1_005)));
    }

    #[test]
    fn the_sync_point_names_the_same_instant_on_both_clocks() {
        let begin = Instant::now();
        let at = |ms| begin + Duration::from_millis(ms);
        // The microphone started 250 ms after the video.
        let sync = sync_point(at(1_250), at(1_000), at(3_250), 48_000);
        assert_eq!(
            (sync.audio_start_sample, sync.video_timestamp_ms),
            (96_000, 2_250)
        );
    }

    #[tokio::test]
    async fn a_source_that_fails_or_stays_silent_is_not_opened() {
        struct Silent;
        #[async_trait]
        impl AudioFrameSource for Silent {
            async fn next_frame(&mut self) -> Result<Option<AudioFrame>, AudioSourceError> {
                std::future::pending().await
            }
        }
        let limit = Duration::from_millis(50);
        assert!(matches!(
            wait_for_sound(&mut Silent, limit).await,
            Err(AudioSourceError::DeviceUnavailable(_))
        ));
        let mut broken =
            SyntheticAudioFrameSource::new(SAMPLE_RATE, 1, 960, 9).fail_after(0, "unplugged");
        assert!(matches!(
            wait_for_sound(&mut broken, limit).await,
            Err(AudioSourceError::DeviceDisconnected(_))
        ));
        let mut good = SyntheticAudioFrameSource::new(SAMPLE_RATE, 1, 960, 9);
        assert!(wait_for_sound(&mut good, limit).await.is_ok());
    }
}
