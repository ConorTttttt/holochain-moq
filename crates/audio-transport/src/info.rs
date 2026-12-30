//! What a viewer must know before it can play the audio of a share.
//!
//! Audio beside a video track `v` uses two more tracks of the same connection: [`audio_track`]
//! (`v.audio`) carries the packets, and [`audio_info_track`] (`v.audio-info`) carries one
//! [`AudioInfo`]. That is a track of its own because the transport keeps only the newest object of a
//! track: a viewer who joins late still receives the message, but never an old packet.
//!
//! The message (big-endian, exactly [`AUDIO_INFO_LEN`] bytes) is one object of its own group,
//! without the `MediaObject` framing:
//!
//! | Offset | Type | Field |
//! |---|---|---|
//! | 0 | `u8` | version, 1 |
//! | 1 | `u8` | flags: bit 0 = the sync point is present; all others 0 |
//! | 2 | `u32` | sample rate in Hz |
//! | 6 | `u8` | channels |
//! | 7 | `u32` | samples per channel in each packet |
//! | 11 | `u64` | sync point: audio sample position (0 if absent) |
//! | 19 | `u64` | sync point: video timestamp in ms (0 if absent) |
//!
//! A later message replaces the earlier one, e.g. once the publisher knows the sync point.

use crate::AudioTransportError;
use bytes::{BufMut, Bytes, BytesMut};
use holochain_moq_codec_opus::OpusConfig;

/// Track of the audio packets that belong to `video_track`.
pub fn audio_track(video_track: &str) -> String {
    format!("{video_track}.audio")
}

/// Track of the [`AudioInfo`] that belongs to `video_track`.
pub fn audio_info_track(video_track: &str) -> String {
    format!("{video_track}.audio-info")
}

/// Size of an encoded [`AudioInfo`].
pub const AUDIO_INFO_LEN: usize = 27;

const VERSION: u8 = 1;
const FLAG_SYNC: u8 = 1;

/// An audio position and a video timestamp that are the same instant, as measured by the
/// publisher. Both come from the media clocks; `MediaTimeline::aligned` takes the same pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncPoint {
    pub audio_start_sample: u64,
    pub video_timestamp_ms: u64,
}

/// The format of an audio track and its relation to the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u16,
    /// Samples per channel in each packet.
    pub samples_per_channel: u32,
    /// Absent if the publisher does not know how the two clocks relate.
    pub sync: Option<SyncPoint>,
}

impl AudioInfo {
    /// The configuration for [`AudioReceiver::new`](crate::AudioReceiver::new).
    pub fn opus_config(&self) -> OpusConfig {
        OpusConfig::new(self.sample_rate, self.channels)
    }

    fn validate(&self) -> Result<(), AudioTransportError> {
        let config = self.opus_config();
        config
            .validate()
            .map_err(|e| AudioTransportError::MalformedInfo(e.to_string()))?;
        if !config.is_valid_frame_size(self.samples_per_channel as usize) {
            return Err(AudioTransportError::MalformedInfo(format!(
                "{} samples per channel is not an Opus frame size at {} Hz",
                self.samples_per_channel, self.sample_rate
            )));
        }
        Ok(())
    }

    /// The message for the [`audio_info_track`]. Fails for a format Opus does not have.
    pub fn encode(&self) -> Result<Bytes, AudioTransportError> {
        self.validate()?;
        let sync = self.sync.unwrap_or(SyncPoint {
            audio_start_sample: 0,
            video_timestamp_ms: 0,
        });
        let mut out = BytesMut::with_capacity(AUDIO_INFO_LEN);
        out.put_u8(VERSION);
        out.put_u8(if self.sync.is_some() { FLAG_SYNC } else { 0 });
        out.put_u32(self.sample_rate);
        out.put_u8(self.channels as u8); // 1 or 2, see `validate`
        out.put_u32(self.samples_per_channel);
        out.put_u64(sync.audio_start_sample);
        out.put_u64(sync.video_timestamp_ms);
        Ok(out.freeze())
    }

    /// Reads a message from an untrusted publisher: anything not exactly as documented is an error.
    pub fn decode(message: &[u8]) -> Result<Self, AudioTransportError> {
        let malformed = |what: String| Err(AudioTransportError::MalformedInfo(what));
        // The version first: another version may have another length.
        match message.first() {
            Some(&VERSION) => {}
            Some(version) => return malformed(format!("unsupported version {version}")),
            None => return malformed("empty".to_string()),
        }
        if message.len() != AUDIO_INFO_LEN {
            return malformed(format!("{} bytes", message.len()));
        }
        let u32_at = |i: usize| u32::from_be_bytes(message[i..i + 4].try_into().unwrap());
        let u64_at = |i: usize| u64::from_be_bytes(message[i..i + 8].try_into().unwrap());
        let sync = SyncPoint {
            audio_start_sample: u64_at(11),
            video_timestamp_ms: u64_at(19),
        };
        let sync = match message[1] {
            FLAG_SYNC => Some(sync),
            0 if sync.audio_start_sample == 0 && sync.video_timestamp_ms == 0 => None,
            0 => return malformed("a sync point without its flag".to_string()),
            flags => return malformed(format!("unknown flags {flags:#04x}")),
        };
        let info = Self {
            sample_rate: u32_at(2),
            channels: message[6].into(),
            samples_per_channel: u32_at(7),
            sync,
        };
        info.validate()?;
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: AudioInfo = AudioInfo {
        sample_rate: 48_000,
        channels: 2,
        samples_per_channel: 960,
        sync: Some(SyncPoint {
            audio_start_sample: 0x0102,
            video_timestamp_ms: 0x0304,
        }),
    };

    fn rejected(message: &[u8]) -> bool {
        matches!(
            AudioInfo::decode(message),
            Err(AudioTransportError::MalformedInfo(_))
        )
    }

    #[test]
    fn track_names_follow_the_video_track() {
        assert_eq!(audio_track("screen"), "screen.audio");
        assert_eq!(audio_info_track("screen"), "screen.audio-info");
    }

    /// Other builds depend on these exact bytes.
    #[test]
    fn the_wire_format_is_fixed() {
        let expected = [
            1, 1, 0, 0, 0xBB, 0x80, 2, 0, 0, 3, 0xC0, // format
            0, 0, 0, 0, 0, 0, 1, 2, // audio position
            0, 0, 0, 0, 0, 0, 3, 4, // video timestamp
        ];
        assert_eq!(INFO.encode().unwrap()[..], expected);
        assert_eq!(AudioInfo::decode(&expected).unwrap(), INFO);
    }

    #[test]
    fn every_opus_format_round_trips_with_and_without_a_sync_point() {
        for sample_rate in [8_000, 12_000, 16_000, 24_000, 48_000] {
            for channels in [1, 2] {
                for samples_per_channel in [
                    sample_rate / 400,
                    sample_rate / 200,
                    sample_rate / 100,
                    sample_rate / 50,
                    sample_rate / 25,
                    sample_rate * 3 / 50,
                ] {
                    let largest = SyncPoint {
                        audio_start_sample: u64::MAX,
                        video_timestamp_ms: u64::MAX,
                    };
                    for sync in [None, INFO.sync, Some(largest)] {
                        let info = AudioInfo {
                            sample_rate,
                            channels,
                            samples_per_channel,
                            sync,
                        };
                        let message = info.encode().unwrap();
                        assert_eq!(message.len(), AUDIO_INFO_LEN);
                        assert_eq!(AudioInfo::decode(&message).unwrap(), info);
                    }
                }
            }
        }
    }

    /// Zero is a valid position, so only the flag says whether there is a sync point.
    #[test]
    fn a_sync_point_at_zero_is_not_a_missing_one() {
        let info = AudioInfo {
            sync: Some(SyncPoint {
                audio_start_sample: 0,
                video_timestamp_ms: 0,
            }),
            ..INFO
        };
        assert_eq!(AudioInfo::decode(&info.encode().unwrap()).unwrap(), info);
    }

    #[test]
    fn malformed_messages_are_rejected() {
        let good = INFO.encode().unwrap().to_vec();
        for len in 0..good.len() {
            assert!(rejected(&good[..len]), "{len} bytes");
        }
        assert!(rejected(&[&good[..], &[0]].concat()), "one byte too many");
        for (what, at, value) in [
            ("version 0", 0, 0),
            ("a later version", 0, 2),
            ("unknown flag", 1, 0b11),
            ("sync point without its flag", 1, 0),
            ("44.1 kHz or similar", 5, 0x81),
            ("no channels", 6, 0),
            ("three channels", 6, 3),
            ("not an Opus frame size", 10, 0xC1),
        ] {
            let mut bad = good.clone();
            bad[at] = value;
            assert!(rejected(&bad), "{what}");
        }
    }

    #[test]
    fn a_format_opus_does_not_have_is_not_published() {
        for info in [
            AudioInfo {
                sample_rate: 44_100,
                ..INFO
            },
            AudioInfo {
                channels: 258, // 2 if it were cut to one byte
                ..INFO
            },
            AudioInfo {
                samples_per_channel: 0,
                ..INFO
            },
        ] {
            assert!(info.encode().is_err(), "{info:?}");
        }
    }
}
