//! Sprint 2.5 Deliverable B: binary wire framing for `GET /api/watch/audio`.
//!
//! Implements the locked contract in `docs/sprint25/AUDIO-CONTRACT.md` (§4, §5, §6):
//! - `OP_AUDIO_CONFIG` (`0x02`): fixed 39-byte big-endian configuration & epoch frame,
//!   sent before any media packet on attach, reattach, epoch transition, or reconfigure.
//! - `OP_AUDIO_PACKET` (`0x01`): 14-byte big-endian WebSocket envelope followed by the
//!   **unchanged** native 21-byte `holochain-moq-audio-transport` payload header and
//!   raw Opus packet (`1..=1276` bytes, RFC 6716).
//!
//! Native protocol preservation: this module never re-encodes, decodes, or mutates the
//! native `MediaObject::payload` bytes (`version=1`, `start_sample:u64`, `timestamp_us:u64`,
//! `samples_per_channel:u32`, raw Opus packet).

use bytes::{BufMut, Bytes, BytesMut};
use holochain_moq_realtime::MediaObject;
use std::fmt;

pub const OP_AUDIO_PACKET: u8 = 0x01;
pub const OP_AUDIO_CONFIG: u8 = 0x02;

pub const FLAG_HAS_AV_ALIGNMENT: u8 = 0x01;

pub const AUDIO_CONFIG_LEN: usize = 39;
pub const AUDIO_PACKET_ENVELOPE_LEN: usize = 14;
pub const NATIVE_AUDIO_HEADER_LEN: usize = 21;
pub const NATIVE_AUDIO_HEADER_VERSION: u8 = 1;
pub const MAX_OPUS_PACKET_BYTES: usize = 1276;
pub const MIN_AUDIO_PACKET_LEN: usize = AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN + 1;
pub const MAX_AUDIO_PACKET_LEN: usize =
    AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN + MAX_OPUS_PACKET_BYTES;

/// Valid Opus sample rates in Hz (matches `holochain-moq-codec-opus`).
pub const VALID_SAMPLE_RATES: [u32; 5] = [8_000, 12_000, 16_000, 24_000, 48_000];

/// Valid Opus frame durations in microseconds (2.5, 5, 10, 20, 40, 60 ms).
pub const VALID_FRAME_DURATIONS_US: [u32; 6] = [2_500, 5_000, 10_000, 20_000, 40_000, 60_000];

/// Exact non-accumulating integer conversion: `floor(start_sample * 1_000_000 / sample_rate)`.
/// Matches `holochain_moq_audio::timestamp_us_for` identically.
pub fn timestamp_us_for(start_sample: u64, sample_rate: u32) -> u64 {
    ((start_sample as u128 * 1_000_000) / sample_rate as u128) as u64
}

/// Duration in microseconds for `samples_per_channel` at `sample_rate`.
pub fn duration_us_for_samples(samples_per_channel: u32, sample_rate: u32) -> u64 {
    ((samples_per_channel as u128 * 1_000_000) / sample_rate as u128) as u64
}

/// Returns true iff `sample_rate` is one of Opus's supported rates.
pub fn is_valid_sample_rate(sample_rate: u32) -> bool {
    VALID_SAMPLE_RATES.contains(&sample_rate)
}

/// Returns true iff `channels` is mono (1) or stereo (2).
pub fn is_valid_channels(channels: u8) -> bool {
    matches!(channels, 1 | 2)
}

/// Returns true iff `frame_duration_us` is one of Opus's supported frame durations.
pub fn is_valid_frame_duration_us(frame_duration_us: u32) -> bool {
    VALID_FRAME_DURATIONS_US.contains(&frame_duration_us)
}

/// Returns true iff `samples_per_channel` is a valid Opus frame size at `sample_rate`
/// (2.5 / 5 / 10 / 20 / 40 / 60 ms), matching `OpusConfig::is_valid_frame_size`.
pub fn is_valid_opus_frame_size(sample_rate: u32, samples_per_channel: u32) -> bool {
    if !is_valid_sample_rate(sample_rate) {
        return false;
    }
    let r = sample_rate as u64;
    let spc = samples_per_channel as u64;
    [r / 400, r / 200, r / 100, r / 50, r / 25, r * 3 / 50].contains(&spc)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioWireError {
    EmptyMessage,
    UnknownOpcode(u8),
    InvalidLength { expected: usize, actual: usize },
    ReservedFlagsSet(u8),
    InvalidSampleRate(u32),
    InvalidChannels(u8),
    InvalidFrameDurationUs(u32),
    UnexpectedAlignmentFields,
    UnsupportedNativeVersion(u8),
    EmptyOpusPayload,
    OpusPayloadTooLarge(usize),
    InvalidFrameSize {
        samples_per_channel: u32,
        sample_rate: u32,
    },
    TimestampMismatch {
        start_sample: u64,
        timestamp_us: u64,
        expected_us: u64,
    },
}

impl fmt::Display for AudioWireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyMessage => write!(f, "empty audio wire message"),
            Self::UnknownOpcode(op) => write!(f, "unknown audio opcode 0x{op:02x}"),
            Self::InvalidLength { expected, actual } => {
                write!(f, "invalid audio frame length: expected {expected}, got {actual}")
            }
            Self::ReservedFlagsSet(flags) => {
                write!(f, "reserved audio header flags set: 0x{flags:02x}")
            }
            Self::InvalidSampleRate(r) => write!(f, "invalid Opus sample_rate {r}"),
            Self::InvalidChannels(c) => write!(f, "invalid Opus channels {c}"),
            Self::InvalidFrameDurationUs(d) => write!(f, "invalid Opus frame_duration_us {d}"),
            Self::UnexpectedAlignmentFields => {
                write!(f, "alignment fields must be 0 when has_av_alignment is clear")
            }
            Self::UnsupportedNativeVersion(v) => {
                write!(f, "unsupported native audio header version {v}")
            }
            Self::EmptyOpusPayload => write!(f, "audio packet has empty Opus payload"),
            Self::OpusPayloadTooLarge(n) => {
                write!(f, "Opus payload of {n} bytes exceeds RFC 6716 max ({MAX_OPUS_PACKET_BYTES})")
            }
            Self::InvalidFrameSize {
                samples_per_channel,
                sample_rate,
            } => write!(
                f,
                "{samples_per_channel} samples/ch is not a valid Opus frame size at {sample_rate} Hz"
            ),
            Self::TimestampMismatch {
                start_sample,
                timestamp_us,
                expected_us,
            } => write!(
                f,
                "timestamp_us {timestamp_us} disagrees with start_sample {start_sample} (expected {expected_us})"
            ),
        }
    }
}

impl std::error::Error for AudioWireError {}

/// Explicit publisher-provided A/V alignment pair (same semantics as `MediaTimeline::aligned`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvAlignment {
    pub audio_start_sample: u64,
    pub video_timestamp_ms: u64,
}

/// Out-of-band audio stream configuration associated with a watch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioStreamConfig {
    pub sample_rate: u32,
    pub channels: u8,
    pub frame_duration_us: u32,
    pub alignment: Option<AvAlignment>,
}

impl AudioStreamConfig {
    pub fn validate(&self) -> Result<(), AudioWireError> {
        if !is_valid_sample_rate(self.sample_rate) {
            return Err(AudioWireError::InvalidSampleRate(self.sample_rate));
        }
        if !is_valid_channels(self.channels) {
            return Err(AudioWireError::InvalidChannels(self.channels));
        }
        if !is_valid_frame_duration_us(self.frame_duration_us) {
            return Err(AudioWireError::InvalidFrameDurationUs(self.frame_duration_us));
        }
        Ok(())
    }

    /// Derived video offset in microseconds (`audio_offset_us = 0`), matching
    /// `holochain_moq_media_timeline::MediaTimeline::aligned`.
    pub fn video_offset_us(&self) -> Option<i64> {
        let align = self.alignment?;
        let audio_us =
            i64::try_from(timestamp_us_for(align.audio_start_sample, self.sample_rate))
                .unwrap_or(i64::MAX);
        let video_us =
            i64::try_from(align.video_timestamp_ms.saturating_mul(1_000)).unwrap_or(i64::MAX);
        Some(audio_us.saturating_sub(video_us))
    }
}

/// Wire representation of `OP_AUDIO_CONFIG` (`0x02`, fixed 39 bytes BE).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioConfigFrame {
    pub epoch: u32,
    pub audio_generation: u64,
    pub config: AudioStreamConfig,
}

impl AudioConfigFrame {
    pub fn encode(&self) -> Result<Bytes, AudioWireError> {
        self.config.validate()?;
        let mut buf = BytesMut::with_capacity(AUDIO_CONFIG_LEN);
        buf.put_u8(OP_AUDIO_CONFIG);
        match self.config.alignment {
            Some(align) => {
                buf.put_u8(FLAG_HAS_AV_ALIGNMENT);
                buf.put_u32(self.epoch);
                buf.put_u64(self.audio_generation);
                buf.put_u32(self.config.sample_rate);
                buf.put_u8(self.config.channels);
                buf.put_u32(self.config.frame_duration_us);
                buf.put_u64(align.audio_start_sample);
                buf.put_u64(align.video_timestamp_ms);
            }
            None => {
                buf.put_u8(0);
                buf.put_u32(self.epoch);
                buf.put_u64(self.audio_generation);
                buf.put_u32(self.config.sample_rate);
                buf.put_u8(self.config.channels);
                buf.put_u32(self.config.frame_duration_us);
                buf.put_u64(0);
                buf.put_u64(0);
            }
        }
        debug_assert_eq!(buf.len(), AUDIO_CONFIG_LEN);
        Ok(buf.freeze())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, AudioWireError> {
        if bytes.is_empty() {
            return Err(AudioWireError::EmptyMessage);
        }
        if bytes[0] != OP_AUDIO_CONFIG {
            return Err(AudioWireError::UnknownOpcode(bytes[0]));
        }
        if bytes.len() != AUDIO_CONFIG_LEN {
            return Err(AudioWireError::InvalidLength {
                expected: AUDIO_CONFIG_LEN,
                actual: bytes.len(),
            });
        }
        let flags = bytes[1];
        if flags & !FLAG_HAS_AV_ALIGNMENT != 0 {
            return Err(AudioWireError::ReservedFlagsSet(flags));
        }
        let epoch = u32::from_be_bytes(bytes[2..6].try_into().unwrap());
        let audio_generation = u64::from_be_bytes(bytes[6..14].try_into().unwrap());
        let sample_rate = u32::from_be_bytes(bytes[14..18].try_into().unwrap());
        let channels = bytes[18];
        let frame_duration_us = u32::from_be_bytes(bytes[19..23].try_into().unwrap());
        let align_audio_start_sample = u64::from_be_bytes(bytes[23..31].try_into().unwrap());
        let align_video_timestamp_ms = u64::from_be_bytes(bytes[31..39].try_into().unwrap());

        let has_alignment = (flags & FLAG_HAS_AV_ALIGNMENT) != 0;
        if !has_alignment && (align_audio_start_sample != 0 || align_video_timestamp_ms != 0) {
            return Err(AudioWireError::UnexpectedAlignmentFields);
        }
        let alignment = has_alignment.then_some(AvAlignment {
            audio_start_sample: align_audio_start_sample,
            video_timestamp_ms: align_video_timestamp_ms,
        });
        let config = AudioStreamConfig {
            sample_rate,
            channels,
            frame_duration_us,
            alignment,
        };
        config.validate()?;
        Ok(Self {
            epoch,
            audio_generation,
            config,
        })
    }
}

/// Parsed native 21-byte `audio-transport` header fields + raw Opus slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeAudioHeader {
    pub version: u8,
    pub start_sample: u64,
    pub timestamp_us: u64,
    pub samples_per_channel: u32,
}

/// Validate a native `audio-transport` `MediaObject::payload` (21-byte BE header + raw Opus)
/// against `sample_rate`, without mutating or copying the payload.
pub fn validate_native_audio_payload(
    payload: &[u8],
    sample_rate: u32,
) -> Result<(NativeAudioHeader, &[u8]), AudioWireError> {
    if !is_valid_sample_rate(sample_rate) {
        return Err(AudioWireError::InvalidSampleRate(sample_rate));
    }
    if payload.len() < NATIVE_AUDIO_HEADER_LEN {
        return Err(AudioWireError::InvalidLength {
            expected: NATIVE_AUDIO_HEADER_LEN + 1,
            actual: payload.len(),
        });
    }
    let version = payload[0];
    if version != NATIVE_AUDIO_HEADER_VERSION {
        return Err(AudioWireError::UnsupportedNativeVersion(version));
    }
    let opus = &payload[NATIVE_AUDIO_HEADER_LEN..];
    if opus.is_empty() {
        return Err(AudioWireError::EmptyOpusPayload);
    }
    if opus.len() > MAX_OPUS_PACKET_BYTES {
        return Err(AudioWireError::OpusPayloadTooLarge(opus.len()));
    }
    let start_sample = u64::from_be_bytes(payload[1..9].try_into().unwrap());
    let timestamp_us = u64::from_be_bytes(payload[9..17].try_into().unwrap());
    let samples_per_channel = u32::from_be_bytes(payload[17..21].try_into().unwrap());

    if !is_valid_opus_frame_size(sample_rate, samples_per_channel) {
        return Err(AudioWireError::InvalidFrameSize {
            samples_per_channel,
            sample_rate,
        });
    }
    let expected_us = timestamp_us_for(start_sample, sample_rate);
    if timestamp_us != expected_us {
        return Err(AudioWireError::TimestampMismatch {
            start_sample,
            timestamp_us,
            expected_us,
        });
    }
    Ok((
        NativeAudioHeader {
            version,
            start_sample,
            timestamp_us,
            samples_per_channel,
        },
        opus,
    ))
}

/// Encode a validated native `MediaObject` into an `OP_AUDIO_PACKET` (`0x01`) WebSocket binary frame.
/// Preserves `object.payload` byte-for-byte unchanged after the 14-byte envelope.
pub fn encode_audio_packet(
    epoch: u32,
    object: &MediaObject,
    sample_rate: u32,
) -> Result<Bytes, AudioWireError> {
    validate_native_audio_payload(&object.payload, sample_rate)?;
    let mut buf = BytesMut::with_capacity(AUDIO_PACKET_ENVELOPE_LEN + object.payload.len());
    buf.put_u8(OP_AUDIO_PACKET);
    buf.put_u8(0); // flags (reserved 0)
    buf.put_u32(epoch);
    buf.put_u64(object.sequence);
    buf.put_slice(&object.payload);
    Ok(buf.freeze())
}

/// Decoded view of an `OP_AUDIO_PACKET` (`0x01`) binary frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedAudioPacket<'a> {
    pub epoch: u32,
    pub sequence: u64,
    pub native: NativeAudioHeader,
    pub native_payload: &'a [u8],
    pub opus_packet: &'a [u8],
}

/// Decode and validate an `OP_AUDIO_PACKET` (`0x01`) binary frame against `sample_rate`.
pub fn decode_audio_packet(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<ParsedAudioPacket<'_>, AudioWireError> {
    if bytes.is_empty() {
        return Err(AudioWireError::EmptyMessage);
    }
    if bytes[0] != OP_AUDIO_PACKET {
        return Err(AudioWireError::UnknownOpcode(bytes[0]));
    }
    if bytes.len() < AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN {
        return Err(AudioWireError::InvalidLength {
            expected: MIN_AUDIO_PACKET_LEN,
            actual: bytes.len(),
        });
    }
    if bytes.len() > MAX_AUDIO_PACKET_LEN {
        return Err(AudioWireError::OpusPayloadTooLarge(
            bytes.len() - AUDIO_PACKET_ENVELOPE_LEN - NATIVE_AUDIO_HEADER_LEN,
        ));
    }
    let flags = bytes[1];
    if flags != 0 {
        return Err(AudioWireError::ReservedFlagsSet(flags));
    }
    let epoch = u32::from_be_bytes(bytes[2..6].try_into().unwrap());
    let sequence = u64::from_be_bytes(bytes[6..14].try_into().unwrap());
    let native_payload = &bytes[AUDIO_PACKET_ENVELOPE_LEN..];
    let (native, opus_packet) = validate_native_audio_payload(native_payload, sample_rate)?;
    Ok(ParsedAudioPacket {
        epoch,
        sequence,
        native,
        native_payload,
        opus_packet,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_decode(hex: &str) -> Vec<u8> {
        assert_eq!(hex.len() % 2, 0);
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    fn hex_encode(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn build_native_audio_object(
        sequence: u64,
        start_sample: u64,
        timestamp_us: u64,
        samples_per_channel: u32,
        opus_packet: &[u8],
    ) -> MediaObject {
        let mut payload = BytesMut::with_capacity(NATIVE_AUDIO_HEADER_LEN + opus_packet.len());
        payload.put_u8(NATIVE_AUDIO_HEADER_VERSION);
        payload.put_u64(start_sample);
        payload.put_u64(timestamp_us);
        payload.put_u32(samples_per_channel);
        payload.put_slice(opus_packet);
        MediaObject {
            group: sequence,
            sequence,
            timestamp_ms: timestamp_us / 1000,
            random_access: true,
            payload: payload.freeze(),
        }
    }

    #[test]
    fn vector_1_valid_audio_config_aligned() {
        const HEX: &str =
            "02010000000100000000000000020000bb800200004e20000000000001770000000000000005dc";
        let frame = AudioConfigFrame {
            epoch: 1,
            audio_generation: 2,
            config: AudioStreamConfig {
                sample_rate: 48_000,
                channels: 2,
                frame_duration_us: 20_000,
                alignment: Some(AvAlignment {
                    audio_start_sample: 96_000,
                    video_timestamp_ms: 1_500,
                }),
            },
        };
        let encoded = frame.encode().unwrap();
        assert_eq!(encoded.len(), 39);
        assert_eq!(hex_encode(&encoded), HEX);

        let decoded = AudioConfigFrame::decode(&hex_decode(HEX)).unwrap();
        assert_eq!(decoded, frame);
        assert_eq!(decoded.config.video_offset_us(), Some(500_000));
    }

    #[test]
    fn vector_2_valid_audio_config_unaligned() {
        const HEX: &str =
            "02000000000000000000000000010000bb80010000271000000000000000000000000000000000";
        let frame = AudioConfigFrame {
            epoch: 0,
            audio_generation: 1,
            config: AudioStreamConfig {
                sample_rate: 48_000,
                channels: 1,
                frame_duration_us: 10_000,
                alignment: None,
            },
        };
        let encoded = frame.encode().unwrap();
        assert_eq!(encoded.len(), 39);
        assert_eq!(hex_encode(&encoded), HEX);

        let decoded = AudioConfigFrame::decode(&hex_decode(HEX)).unwrap();
        assert_eq!(decoded, frame);
        assert_eq!(decoded.config.video_offset_us(), None);
    }

    #[test]
    fn vector_3_valid_audio_packet_preserves_native_bytes() {
        const HEX: &str =
            "01000000000100000000000000290100000000000099c000000000000c8320000003c0fc010203";
        let obj = build_native_audio_object(41, 39_360, 820_000, 960, &[0xfc, 0x01, 0x02, 0x03]);
        let encoded = encode_audio_packet(1, &obj, 48_000).unwrap();
        assert_eq!(encoded.len(), 39);
        assert_eq!(hex_encode(&encoded), HEX);
        assert_eq!(&encoded[AUDIO_PACKET_ENVELOPE_LEN..], &obj.payload[..]);

        let raw = hex_decode(HEX);
        let parsed = decode_audio_packet(&raw, 48_000).unwrap();
        assert_eq!(parsed.epoch, 1);
        assert_eq!(parsed.sequence, 41);
        assert_eq!(parsed.native.version, 1);
        assert_eq!(parsed.native.start_sample, 39_360);
        assert_eq!(parsed.native.timestamp_us, 820_000);
        assert_eq!(parsed.native.samples_per_channel, 960);
        assert_eq!(parsed.opus_packet, &[0xfc, 0x01, 0x02, 0x03]);
    }

    #[test]
    fn vector_4_invalid_audio_packet_timestamp_mismatch() {
        const HEX: &str =
            "01000000000100000000000000290100000000000099c000000000000c8321000003c0fc010203";
        let err = decode_audio_packet(&hex_decode(HEX), 48_000).unwrap_err();
        assert_eq!(
            err,
            AudioWireError::TimestampMismatch {
                start_sample: 39_360,
                timestamp_us: 820_001,
                expected_us: 820_000,
            }
        );
    }

    #[test]
    fn vector_5_invalid_audio_packet_empty_opus_payload() {
        const HEX: &str = "01000000000100000000000000290100000000000099c000000000000c8320000003c0";
        let err = decode_audio_packet(&hex_decode(HEX), 48_000).unwrap_err();
        assert_eq!(err, AudioWireError::EmptyOpusPayload);
    }

    #[test]
    fn vector_6_invalid_audio_packet_unsupported_native_version() {
        const HEX: &str =
            "01000000000100000000000000290200000000000099c000000000000c8320000003c0fc010203";
        let err = decode_audio_packet(&hex_decode(HEX), 48_000).unwrap_err();
        assert_eq!(err, AudioWireError::UnsupportedNativeVersion(2));
    }

    #[test]
    fn vector_7_invalid_audio_config_unsupported_sample_rate() {
        const HEX: &str =
            "02000000000000000000000000010000ac440200004e2000000000000000000000000000000000";
        let err = AudioConfigFrame::decode(&hex_decode(HEX)).unwrap_err();
        assert_eq!(err, AudioWireError::InvalidSampleRate(44_100));
    }

    #[test]
    fn vector_8_invalid_audio_config_unexpected_alignment_fields() {
        const HEX: &str =
            "02000000000000000000000000010000bb800200004e2000000000000177000000000000000000";
        let err = AudioConfigFrame::decode(&hex_decode(HEX)).unwrap_err();
        assert_eq!(err, AudioWireError::UnexpectedAlignmentFields);
    }

    #[test]
    fn oversized_opus_packet_and_reserved_flags_are_rejected() {
        let too_big = vec![0xaa; MAX_OPUS_PACKET_BYTES + 1];
        let obj = build_native_audio_object(0, 0, 0, 960, &too_big);
        assert_eq!(
            encode_audio_packet(0, &obj, 48_000),
            Err(AudioWireError::OpusPayloadTooLarge(MAX_OPUS_PACKET_BYTES + 1))
        );

        let mut cfg = hex_decode(
            "02000000000000000000000000010000bb80010000271000000000000000000000000000000000",
        );
        cfg[1] = 0x02;
        assert_eq!(
            AudioConfigFrame::decode(&cfg),
            Err(AudioWireError::ReservedFlagsSet(0x02))
        );
    }
}
