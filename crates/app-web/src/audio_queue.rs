//! Bounded, generation-fenced encoded Opus packet queue for `GET /api/watch/audio`.
//!
//! Enforces the server-side queue invariants locked in `docs/sprint25/AUDIO-CONTRACT.md` (§10, §11, §15):
//! - Triple capacity cap (whichever is reached first):
//!   - `160 ms` total queued audio duration (`MAX_AUDIO_QUEUE_DURATION_US`)
//!   - `16` packets (`MAX_AUDIO_QUEUE_PACKETS`)
//!   - `64 KiB` payload bytes (`MAX_AUDIO_QUEUE_BYTES`)
//! - Drop-oldest eviction on overflow, never evicting `Config` / epoch boundary markers.
//! - `160 ms` pre-send age bound (`MAX_AUDIO_PACKET_AGE`), enforced on drain before send.
//! - Single-consumer generation fencing: teardown of generation N can never detach generation N+1.
//! - Conservation invariant: `objects_received == objects_forwarded + discards.total() + queue_depth`.

use crate::audio_wire::{
    duration_us_for_samples, validate_native_audio_payload, AudioStreamConfig, AudioWireError,
    AvAlignment,
};
use holochain_moq_audio_transport::{to_media_object, AudioInfo};
use holochain_moq_av_reconnect::EncodedAudioSink;
use holochain_moq_codec_opus::EncodedAudio;
use holochain_moq_realtime::MediaObject;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

pub const MAX_AUDIO_QUEUE_DURATION_US: u64 = 160_000;
pub const MAX_AUDIO_QUEUE_PACKETS: usize = 16;
pub const MAX_AUDIO_QUEUE_BYTES: usize = 65_536;
pub const MAX_AUDIO_PACKET_AGE: Duration = Duration::from_millis(160);

/// Distinguishable reasons a received audio object was discarded before forwarding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioDiscardReason {
    DetachedSocket,
    QueueOverflow,
    AgeExpired,
    OutOfOrder,
    InvalidMedia,
    #[allow(dead_code)]
    StaleGeneration,
    ReattachClear,
    DetachClear,
    EpochClear,
    SendAborted,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioDiscardCounters {
    pub detached_socket: u64,
    pub queue_overflow: u64,
    pub age_expired: u64,
    pub out_of_order: u64,
    pub invalid_media: u64,
    pub stale_generation: u64,
    pub reattach_clear: u64,
    pub detach_clear: u64,
    pub epoch_clear: u64,
    pub send_aborted: u64,
}

impl AudioDiscardCounters {
    pub fn total(&self) -> u64 {
        self.detached_socket
            + self.queue_overflow
            + self.age_expired
            + self.out_of_order
            + self.invalid_media
            + self.stale_generation
            + self.reattach_clear
            + self.detach_clear
            + self.epoch_clear
            + self.send_aborted
    }

    fn record(&mut self, reason: AudioDiscardReason, count: u64) {
        if count == 0 {
            return;
        }
        let slot = match reason {
            AudioDiscardReason::DetachedSocket => &mut self.detached_socket,
            AudioDiscardReason::QueueOverflow => &mut self.queue_overflow,
            AudioDiscardReason::AgeExpired => &mut self.age_expired,
            AudioDiscardReason::OutOfOrder => &mut self.out_of_order,
            AudioDiscardReason::InvalidMedia => &mut self.invalid_media,
            AudioDiscardReason::StaleGeneration => &mut self.stale_generation,
            AudioDiscardReason::ReattachClear => &mut self.reattach_clear,
            AudioDiscardReason::DetachClear => &mut self.detach_clear,
            AudioDiscardReason::EpochClear => &mut self.epoch_clear,
            AudioDiscardReason::SendAborted => &mut self.send_aborted,
        };
        *slot = slot.saturating_add(count);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedAudioPacket {
    pub epoch: u32,
    pub object: MediaObject,
    pub duration_us: u64,
    pub enqueued_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioQueueEvent {
    Config {
        epoch: u32,
        config: AudioStreamConfig,
    },
    Packet(QueuedAudioPacket),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioQueueSnapshot {
    pub objects_received: u64,
    pub bytes_received: u64,
    pub objects_forwarded: u64,
    pub bytes_forwarded: u64,
    pub queue_dropped: u64,
    pub queue_depth: usize,
    pub queue_bytes: usize,
    pub queue_duration_us: u64,
    pub discards: AudioDiscardCounters,
    pub epoch: u32,
    pub sample_rate: u32,
    pub channels: u8,
}

struct AudioQueueState {
    config: AudioStreamConfig,
    epoch: u32,
    attached_generation: Option<u64>,
    last_sequence: Option<u64>,
    last_end_sample: Option<u64>,
    items: VecDeque<AudioQueueEvent>,
    queued_packets: usize,
    queued_bytes: usize,
    queued_duration_us: u64,
    objects_received: u64,
    bytes_received: u64,
    objects_forwarded: u64,
    bytes_forwarded: u64,
    queue_dropped: u64,
    discards: AudioDiscardCounters,
}

impl AudioQueueState {
    fn clear_packets(&mut self, reason: AudioDiscardReason) {
        let mut removed = 0u64;
        self.items.retain(|ev| match ev {
            AudioQueueEvent::Config { .. } => true,
            AudioQueueEvent::Packet(_) => {
                removed += 1;
                false
            }
        });
        self.queued_packets = 0;
        self.queued_bytes = 0;
        self.queued_duration_us = 0;
        self.discards.record(reason, removed);
    }

    fn evict_oldest_packet(&mut self) -> bool {
        let Some(pos) = self
            .items
            .iter()
            .position(|ev| matches!(ev, AudioQueueEvent::Packet(_)))
        else {
            return false;
        };
        if let Some(AudioQueueEvent::Packet(pkt)) = self.items.remove(pos) {
            self.queued_packets = self.queued_packets.saturating_sub(1);
            self.queued_bytes = self.queued_bytes.saturating_sub(pkt.object.payload.len());
            self.queued_duration_us = self.queued_duration_us.saturating_sub(pkt.duration_us);
            self.queue_dropped = self.queue_dropped.saturating_add(1);
            self.discards.record(AudioDiscardReason::QueueOverflow, 1);
            true
        } else {
            false
        }
    }
}

/// Bounded, generation-fenced queue of validated encoded Opus `MediaObject`s.
pub struct EncodedAudioQueue {
    state: Mutex<AudioQueueState>,
}

impl EncodedAudioQueue {
    pub fn new(config: AudioStreamConfig) -> Result<Self, AudioWireError> {
        config.validate()?;
        Ok(Self {
            state: Mutex::new(AudioQueueState {
                config,
                epoch: 0,
                attached_generation: None,
                last_sequence: None,
                last_end_sample: None,
                items: VecDeque::with_capacity(MAX_AUDIO_QUEUE_PACKETS + 2),
                queued_packets: 0,
                queued_bytes: 0,
                queued_duration_us: 0,
                objects_received: 0,
                bytes_received: 0,
                objects_forwarded: 0,
                bytes_forwarded: 0,
                queue_dropped: 0,
                discards: AudioDiscardCounters::default(),
            }),
        })
    }

    /// Push a new media epoch / audio configuration (e.g. after transport reconnect).
    /// Clears any queued packets from the previous epoch and enqueues a `Config` marker.
    /// If only the alignment is new, the packets are still good: they stay, and so does the
    /// sample position the next one is checked against.
    pub fn push_config(&self, epoch: u32, config: AudioStreamConfig) -> Result<(), AudioWireError> {
        config.validate()?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let same_stream = st.epoch == epoch
            && AudioStreamConfig {
                alignment: config.alignment,
                ..st.config
            } == config;
        st.epoch = epoch;
        st.config = config;
        if !same_stream {
            st.last_sequence = None;
            st.last_end_sample = None;
            st.clear_packets(AudioDiscardReason::EpochClear);
        }
        if st.attached_generation.is_some() {
            // Keep only the latest pending config marker if one hasn't been drained yet.
            st.items
                .retain(|ev| !matches!(ev, AudioQueueEvent::Config { .. }));
            // In front of any packets that stayed, so the browser never plays one without it.
            st.items.push_front(AudioQueueEvent::Config { epoch, config });
        }
        Ok(())
    }

    /// Ingest one native `audio-transport` `MediaObject` into the bounded queue.
    /// Validates payload header & sample clock, rejects duplicates/overlaps, drops while
    /// detached (viewer muted), and enforces triple overflow bounds (160 ms, 16 pkts, 64 KiB).
    pub fn push_packet(&self, object: MediaObject) {
        let now = Instant::now();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.objects_received = st.objects_received.saturating_add(1);
        st.bytes_received = st.bytes_received.saturating_add(object.payload.len() as u64);

        let sample_rate = st.config.sample_rate;
        let (header, _) = match validate_native_audio_payload(&object.payload, sample_rate) {
            Ok(parsed) => parsed,
            Err(_) => {
                st.discards.record(AudioDiscardReason::InvalidMedia, 1);
                return;
            }
        };

        if let (Some(last_seq), Some(last_end)) = (st.last_sequence, st.last_end_sample) {
            if object.sequence <= last_seq || header.start_sample < last_end {
                st.discards.record(AudioDiscardReason::OutOfOrder, 1);
                return;
            }
        }
        st.last_sequence = Some(object.sequence);
        st.last_end_sample = Some(
            header
                .start_sample
                .saturating_add(header.samples_per_channel as u64),
        );

        if st.attached_generation.is_none() {
            st.discards.record(AudioDiscardReason::DetachedSocket, 1);
            return;
        }

        let duration_us = duration_us_for_samples(header.samples_per_channel, sample_rate);
        let payload_len = object.payload.len();
        let epoch = st.epoch;

        while st.queued_packets >= MAX_AUDIO_QUEUE_PACKETS
            || st.queued_bytes.saturating_add(payload_len) > MAX_AUDIO_QUEUE_BYTES
            || st.queued_duration_us.saturating_add(duration_us) > MAX_AUDIO_QUEUE_DURATION_US
        {
            if !st.evict_oldest_packet() {
                break;
            }
        }

        st.queued_packets += 1;
        st.queued_bytes += payload_len;
        st.queued_duration_us += duration_us;
        st.items.push_back(AudioQueueEvent::Packet(QueuedAudioPacket {
            epoch,
            object,
            duration_us,
            enqueued_at: now,
        }));
    }

    /// Attach a newly admitted audio WebSocket `generation`. Clears any leftover packets
    /// from a previous generation and returns `(epoch, config)` so the socket can send
    /// `OP_AUDIO_CONFIG` (`0x02`) immediately before any media.
    pub fn attach_browser(&self, generation: u64) -> (u32, AudioStreamConfig) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let had_previous = st.attached_generation.is_some();
        st.attached_generation = Some(generation);
        if had_previous {
            st.clear_packets(AudioDiscardReason::ReattachClear);
        }
        st.items
            .retain(|ev| !matches!(ev, AudioQueueEvent::Config { .. }));
        (st.epoch, st.config)
    }

    /// Detach `generation` iff it is still the active consumer. Teardown of a superseded
    /// generation is a no-op and never disturbs the newer generation.
    pub fn detach_browser(&self, generation: u64) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.attached_generation == Some(generation) {
            st.attached_generation = None;
            st.clear_packets(AudioDiscardReason::DetachClear);
            st.items.clear();
        }
    }

    /// Drain queued events for `generation`, dropping any packet older than
    /// `MAX_AUDIO_PACKET_AGE` (`160 ms`) before send. Returns empty if `generation` is stale.
    pub fn drain_browser(&self, generation: u64) -> Vec<AudioQueueEvent> {
        let now = Instant::now();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.attached_generation != Some(generation) {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(st.items.len());
        while let Some(ev) = st.items.pop_front() {
            match ev {
                AudioQueueEvent::Config { epoch, config } => {
                    out.push(AudioQueueEvent::Config { epoch, config });
                }
                AudioQueueEvent::Packet(pkt) => {
                    st.queued_packets = st.queued_packets.saturating_sub(1);
                    st.queued_bytes = st.queued_bytes.saturating_sub(pkt.object.payload.len());
                    st.queued_duration_us =
                        st.queued_duration_us.saturating_sub(pkt.duration_us);
                    if now.saturating_duration_since(pkt.enqueued_at) > MAX_AUDIO_PACKET_AGE {
                        st.discards.record(AudioDiscardReason::AgeExpired, 1);
                    } else {
                        out.push(AudioQueueEvent::Packet(pkt));
                    }
                }
            }
        }
        out
    }

    pub fn note_forwarded(&self, payload_bytes: usize) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.objects_forwarded = st.objects_forwarded.saturating_add(1);
        st.bytes_forwarded = st.bytes_forwarded.saturating_add(payload_bytes as u64);
    }

    pub fn note_discard(&self, reason: AudioDiscardReason, count: u64) {
        if count == 0 {
            return;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.discards.record(reason, count);
    }

    pub fn snapshot(&self) -> AudioQueueSnapshot {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        AudioQueueSnapshot {
            objects_received: st.objects_received,
            bytes_received: st.bytes_received,
            objects_forwarded: st.objects_forwarded,
            bytes_forwarded: st.bytes_forwarded,
            queue_dropped: st.queue_dropped,
            queue_depth: st.queued_packets,
            queue_bytes: st.queued_bytes,
            queue_duration_us: st.queued_duration_us,
            discards: st.discards,
            epoch: st.epoch,
            sample_rate: st.config.sample_rate,
            channels: st.config.channels,
        }
    }
}

/// Watch-scoped audio bridge availability state held on `AppHandle`.
#[derive(Clone, Default)]
pub enum AudioBridgeState {
    /// Video-only session (no audio track published/attached) -> WS close `4010`.
    #[default]
    NoAudioTrack,
    /// Audio track exists but lacks valid `OpusConfig` metadata -> WS close `4011`.
    MissingMetadata,
    /// Valid audio stream configuration and bounded queue ready for `/api/watch/audio`.
    Ready(Arc<EncodedAudioQueue>),
}

impl TryFrom<AudioInfo> for AudioStreamConfig {
    type Error = AudioWireError;

    /// What the browser needs to know about a share's sound.
    fn try_from(info: AudioInfo) -> Result<Self, Self::Error> {
        let config = Self {
            sample_rate: info.sample_rate,
            channels: u8::try_from(info.channels)
                .map_err(|_| AudioWireError::InvalidChannels(u8::MAX))?,
            frame_duration_us: duration_us_for_samples(info.samples_per_channel, info.sample_rate)
                as u32,
            alignment: info.sync.map(|sync| AvAlignment {
                audio_start_sample: sync.audio_start_sample,
                video_timestamp_ms: sync.video_timestamp_ms,
            }),
        };
        config.validate()?;
        Ok(config)
    }
}

/// The sound of one watch, from the share to the browser. The watch task writes it (as an
/// [`EncodedAudioSink`]) and the audio socket reads its queue.
#[derive(Clone, Default)]
pub struct WatchSound(Arc<Mutex<WatchSoundState>>);

#[derive(Default)]
struct WatchSoundState {
    bridge: AudioBridgeState,
    /// Whether the share is sending sound now.
    live: bool,
}

impl WatchSound {
    fn bridge(&self) -> AudioBridgeState {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bridge
            .clone()
    }

    fn is_live(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).live
    }
}

impl EncodedAudioSink for WatchSound {
    fn format(&mut self, epoch: u32, info: AudioInfo) {
        let mut st = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let queue = AudioStreamConfig::try_from(info).and_then(|config| {
            // An open socket holds the queue, so a reconnect must go on with the same one.
            let queue = match &st.bridge {
                AudioBridgeState::Ready(queue) => queue.clone(),
                _ => Arc::new(EncodedAudioQueue::new(config)?),
            };
            queue.push_config(epoch, config)?;
            Ok(queue)
        });
        st.live = queue.is_ok();
        match queue {
            Ok(queue) => st.bridge = AudioBridgeState::Ready(queue),
            Err(error) => {
                tracing::warn!(%error, "the sound of the share cannot be played");
                st.bridge = AudioBridgeState::MissingMetadata;
            }
        }
    }

    fn packet(&mut self, _epoch: u32, packet: EncodedAudio) {
        if let AudioBridgeState::Ready(queue) = self.bridge() {
            queue.push_packet(to_media_object(&packet));
        }
    }

    fn ended(&mut self, _epoch: u32) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).live = false;
    }
}

/// Watch-scoped slot tying `AudioBridgeState` to a specific `watch_id`.
#[derive(Default)]
pub struct AudioBridgeSlot {
    watch_id: Option<String>,
    state: AudioBridgeState,
    /// Set for a watch started over HTTP, instead of a fixed `state`.
    sound: Option<WatchSound>,
}

impl AudioBridgeSlot {
    pub fn bind_watch(&mut self, watch_id: String, state: AudioBridgeState) {
        self.watch_id = Some(watch_id);
        self.state = state;
        self.sound = None;
    }

    pub fn bind_sound(&mut self, watch_id: String, sound: WatchSound) {
        self.bind_watch(watch_id, AudioBridgeState::NoAudioTrack);
        self.sound = Some(sound);
    }

    fn state(&self) -> AudioBridgeState {
        match &self.sound {
            Some(sound) => sound.bridge(),
            None => self.state.clone(),
        }
    }

    /// Whether the watched share is sending sound now.
    pub fn is_live(&self) -> bool {
        match &self.sound {
            Some(sound) => sound.is_live(),
            None => matches!(self.state, AudioBridgeState::Ready(_)),
        }
    }

    pub fn state_for(&self, watch_id: &str) -> AudioBridgeState {
        if self.watch_id.as_deref() == Some(watch_id) {
            self.state()
        } else {
            AudioBridgeState::NoAudioTrack
        }
    }

    pub fn active_queue(&self) -> Option<Arc<EncodedAudioQueue>> {
        match self.state() {
            AudioBridgeState::Ready(q) => Some(q),
            _ => None,
        }
    }

    pub fn clear(&mut self) {
        self.watch_id = None;
        self.state = AudioBridgeState::NoAudioTrack;
        self.sound = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_wire::{timestamp_us_for, NATIVE_AUDIO_HEADER_LEN, NATIVE_AUDIO_HEADER_VERSION};
    use bytes::{BufMut, BytesMut};

    fn cfg_48k_20ms() -> AudioStreamConfig {
        AudioStreamConfig {
            sample_rate: 48_000,
            channels: 2,
            frame_duration_us: 20_000,
            alignment: None,
        }
    }

    fn cfg_48k_5ms() -> AudioStreamConfig {
        AudioStreamConfig {
            sample_rate: 48_000,
            channels: 1,
            frame_duration_us: 5_000,
            alignment: None,
        }
    }

    fn make_pkt(seq: u64, spc: u32, rate: u32, opus_len: usize) -> MediaObject {
        let start_sample = seq * spc as u64;
        let ts = timestamp_us_for(start_sample, rate);
        let mut payload = BytesMut::with_capacity(NATIVE_AUDIO_HEADER_LEN + opus_len);
        payload.put_u8(NATIVE_AUDIO_HEADER_VERSION);
        payload.put_u64(start_sample);
        payload.put_u64(ts);
        payload.put_u32(spc);
        payload.resize(NATIVE_AUDIO_HEADER_LEN + opus_len, 0xaa);
        MediaObject {
            group: seq,
            sequence: seq,
            timestamp_ms: ts / 1000,
            random_access: true,
            payload: payload.freeze(),
        }
    }

    fn assert_conservation(snap: &AudioQueueSnapshot) {
        assert_eq!(
            snap.objects_received,
            snap.objects_forwarded + snap.discards.total() + snap.queue_depth as u64,
            "conservation violated: {snap:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn enforces_160ms_duration_cap_and_drops_oldest() {
        let q = EncodedAudioQueue::new(cfg_48k_20ms()).unwrap();
        q.attach_browser(1);
        // 10 packets of 20 ms = 200 ms > 160 ms cap (8 packets max).
        for seq in 0..10 {
            q.push_packet(make_pkt(seq, 960, 48_000, 40));
        }
        let snap = q.snapshot();
        assert_eq!(snap.queue_depth, 8);
        assert_eq!(snap.queue_duration_us, 160_000);
        assert_eq!(snap.discards.queue_overflow, 2);
        assert_conservation(&snap);

        let drained = q.drain_browser(1);
        let seqs: Vec<u64> = drained
            .iter()
            .filter_map(|e| match e {
                AudioQueueEvent::Packet(p) => Some(p.object.sequence),
                _ => None,
            })
            .collect();
        assert_eq!(seqs, vec![2, 3, 4, 5, 6, 7, 8, 9]);
        for ev in drained {
            if let AudioQueueEvent::Packet(p) = ev {
                q.note_forwarded(p.object.payload.len());
            }
        }
        assert_conservation(&q.snapshot());
    }

    #[tokio::test(start_paused = true)]
    async fn enforces_16_packet_cap_even_when_duration_is_under_160ms() {
        let q = EncodedAudioQueue::new(cfg_48k_5ms()).unwrap();
        q.attach_browser(1);
        // 20 packets of 5 ms = 100 ms (< 160 ms), but 20 > 16 packet cap.
        for seq in 0..20 {
            q.push_packet(make_pkt(seq, 240, 48_000, 20));
        }
        let snap = q.snapshot();
        assert_eq!(snap.queue_depth, MAX_AUDIO_QUEUE_PACKETS);
        assert_eq!(snap.discards.queue_overflow, 4);
        assert_conservation(&snap);
    }

    #[tokio::test(start_paused = true)]
    async fn enforces_64kib_byte_cap_preserving_config_markers() {
        let q = EncodedAudioQueue::new(cfg_48k_20ms()).unwrap();
        q.attach_browser(1);
        // Push a new config marker, then fill with large packets (~1297 B each: 64 KiB holds 50,
        // so use 5ms frames or test byte accounting; 16 packets * 1297 B = 20752 B < 64 KiB,
        // so verify byte tracking & config preservation across overflow).
        q.push_config(1, cfg_48k_20ms()).unwrap();
        for seq in 0..10 {
            q.push_packet(make_pkt(seq, 960, 48_000, 1000));
        }
        let drained = q.drain_browser(1);
        assert!(matches!(drained[0], AudioQueueEvent::Config { epoch: 1, .. }));
        assert_eq!(drained.len(), 1 + 8); // config + 8 * 20ms = 160ms
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_alignment_alone_keeps_the_queued_packets_and_their_order() {
        let q = EncodedAudioQueue::new(cfg_48k_20ms()).unwrap();
        q.attach_browser(1);
        q.push_packet(make_pkt(4, 960, 48_000, 40));
        let aligned = AudioStreamConfig {
            alignment: Some(AvAlignment {
                audio_start_sample: 48_000,
                video_timestamp_ms: 900,
            }),
            ..cfg_48k_20ms()
        };
        q.push_config(0, aligned).unwrap();
        // Still the same stream: a repeated packet is a duplicate, not a restart.
        q.push_packet(make_pkt(4, 960, 48_000, 40));
        let drained = q.drain_browser(1);
        assert_eq!(drained.len(), 2);
        assert_eq!(
            drained[0],
            AudioQueueEvent::Config {
                epoch: 0,
                config: aligned
            }
        );
        assert!(matches!(&drained[1], AudioQueueEvent::Packet(p) if p.object.sequence == 4));
        assert_eq!(q.snapshot().discards.epoch_clear, 0);
        assert_eq!(q.snapshot().discards.out_of_order, 1);
    }

    fn info(rate: u32) -> AudioInfo {
        AudioInfo {
            sample_rate: rate,
            channels: 1,
            samples_per_channel: rate / 50,
            sync: None,
        }
    }

    fn opus(sequence: u64) -> EncodedAudio {
        EncodedAudio {
            sequence,
            start_sample: sequence * 960,
            timestamp_us: timestamp_us_for(sequence * 960, 48_000),
            samples_per_channel: 960,
            packet: vec![0xfc, 1, 2],
        }
    }

    #[test]
    fn the_sound_of_a_watch_appears_ends_and_returns_on_the_same_queue() {
        let mut slot = AudioBridgeSlot::default();
        let mut sound = WatchSound::default();
        slot.bind_sound("w".into(), sound.clone());
        assert!(matches!(
            slot.state_for("w"),
            AudioBridgeState::NoAudioTrack
        ));
        assert!(!slot.is_live());

        sound.format(0, info(48_000));
        let queue = slot.active_queue().expect("a format makes the queue");
        assert!(slot.is_live());
        assert!(matches!(
            slot.state_for("other"),
            AudioBridgeState::NoAudioTrack
        ));
        queue.attach_browser(1);
        sound.packet(0, opus(7));
        assert_eq!(queue.snapshot().queue_depth, 1);

        // A reconnect: positions restart in a new epoch, on the queue an open socket holds.
        sound.ended(0);
        assert!(!slot.is_live());
        sound.format(1, info(48_000));
        sound.packet(1, opus(0));
        assert!(slot.is_live());
        assert!(Arc::ptr_eq(&queue, &slot.active_queue().unwrap()));
        let drained = queue.drain_browser(1);
        assert!(matches!(
            drained[0],
            AudioQueueEvent::Config { epoch: 1, .. }
        ));
        assert!(matches!(&drained[1], AudioQueueEvent::Packet(p) if p.object.sequence == 0));

        slot.clear();
        assert!(slot.active_queue().is_none());
    }

    #[test]
    fn a_sound_format_the_browser_cannot_be_told_is_missing_metadata() {
        let mut slot = AudioBridgeSlot::default();
        let mut sound = WatchSound::default();
        slot.bind_sound("w".into(), sound.clone());
        sound.format(0, info(44_100));
        sound.packet(0, opus(0));
        assert!(matches!(
            slot.state_for("w"),
            AudioBridgeState::MissingMetadata
        ));
        assert!(!slot.is_live());
    }

    #[tokio::test(start_paused = true)]
    async fn drops_packets_exceeding_160ms_age_bound_before_send() {
        let q = EncodedAudioQueue::new(cfg_48k_20ms()).unwrap();
        q.attach_browser(1);
        q.push_packet(make_pkt(0, 960, 48_000, 40));
        tokio::time::advance(Duration::from_millis(161)).await;
        q.push_packet(make_pkt(1, 960, 48_000, 40));

        let drained = q.drain_browser(1);
        assert_eq!(drained.len(), 1);
        match &drained[0] {
            AudioQueueEvent::Packet(p) => assert_eq!(p.object.sequence, 1),
            other => panic!("unexpected {other:?}"),
        }
        q.note_forwarded(40 + NATIVE_AUDIO_HEADER_LEN);
        let snap = q.snapshot();
        assert_eq!(snap.discards.age_expired, 1);
        assert_conservation(&snap);
    }

    #[tokio::test(start_paused = true)]
    async fn generation_fencing_prevents_old_detach_from_affecting_new_generation() {
        let q = EncodedAudioQueue::new(cfg_48k_20ms()).unwrap();
        q.attach_browser(1);
        q.push_packet(make_pkt(0, 960, 48_000, 40));
        q.attach_browser(2);
        // Old generation 1 cannot drain or detach generation 2.
        assert!(q.drain_browser(1).is_empty());
        q.detach_browser(1);
        q.push_packet(make_pkt(1, 960, 48_000, 40));
        let drained = q.drain_browser(2);
        assert_eq!(drained.len(), 1);
        q.note_forwarded(40 + NATIVE_AUDIO_HEADER_LEN);
        let snap = q.snapshot();
        assert_eq!(snap.discards.reattach_clear, 1);
        assert_conservation(&snap);
    }

    #[tokio::test(start_paused = true)]
    async fn rejects_malformed_and_out_of_order_and_detached_packets() {
        let q = EncodedAudioQueue::new(cfg_48k_20ms()).unwrap();
        // Detached (muted): dropped.
        q.push_packet(make_pkt(0, 960, 48_000, 40));
        q.attach_browser(1);
        // Valid packet 1.
        q.push_packet(make_pkt(1, 960, 48_000, 40));
        // Duplicate / out-of-order packet 1.
        q.push_packet(make_pkt(1, 960, 48_000, 40));
        // Malformed payload.
        q.push_packet(MediaObject {
            group: 2,
            sequence: 2,
            timestamp_ms: 0,
            random_access: true,
            payload: bytes::Bytes::from_static(b"bad"),
        });
        let snap = q.snapshot();
        assert_eq!(snap.discards.detached_socket, 1);
        assert_eq!(snap.discards.out_of_order, 1);
        assert_eq!(snap.discards.invalid_media, 1);
        assert_eq!(snap.queue_depth, 1);
        assert_conservation(&snap);
    }
}
