//! The sound of a share, read beside its video over the same session.
//!
//! The video track alone decides how a watch goes: a missing, broken or ended sound track never
//! ends or reconnects anything. Losing the connection ends both tracks, and the new session brings
//! new ones, so the sound always belongs to the video's epoch.

use crate::{
    AvHalf, AvReconnectError, EncodedFeed, EncodedVideoSink, PlayEnd, StreamEvent,
};
use bytes::Bytes;
use holochain_moq_audio_transport::{from_media_object, AudioInfo, AudioTransportError};
use holochain_moq_codec_opus::EncodedAudio;
use holochain_moq_node::{PeerDirectory, ReconnectError};
use holochain_moq_realtime::{
    is_track_absent, transport::Subscription, MediaObject, MoqSubscription,
};
use std::future::Future;

/// Receives the still-encoded sound of a share, the counterpart of [`EncodedVideoSink`].
///
/// `epoch` is the video's: a new one starts with each reconnect and restarts the audio positions.
/// Without sound in the share no method is called.
pub trait EncodedAudioSink: Send {
    /// The sound of `epoch` has this format. Always called before the first packet, and again when
    /// the publisher replaces the message, e.g. to add the sync point.
    fn format(&mut self, epoch: u32, info: AudioInfo);
    /// One Opus packet of the size `format` announced. A gap in `start_sample` means lost packets.
    fn packet(&mut self, epoch: u32, packet: EncodedAudio);
    /// No more sound in `epoch` (stopped, failed or the connection was lost); the video may go on.
    /// Not called when playing itself returns.
    fn ended(&mut self, epoch: u32);
}

#[derive(Debug)]
enum SoundEvent {
    Format(AudioInfo),
    Packet(EncodedAudio),
    Ended,
}

/// The two sound tracks of one session. `None`: there is nothing (more) to read.
struct SoundTracks<S> {
    tracks: Option<(S, Option<S>)>,
    /// The format, once known. Packets before it cannot be played and are dropped.
    info: Option<AudioInfo>,
}

impl SoundTracks<MoqSubscription> {
    /// `added`: the subscriptions of the current session, packets first.
    fn new(added: Vec<MoqSubscription>) -> Self {
        let mut added = added.into_iter();
        Self {
            tracks: added.next().map(|packets| (packets, added.next())),
            info: None,
        }
    }
}

impl<S: Subscription> SoundTracks<S> {
    /// The next event; pending forever once there is nothing to read. Cancel safe.
    async fn next(&mut self) -> SoundEvent {
        loop {
            let Some((packets, info)) = self.tracks.as_mut() else {
                return std::future::pending().await;
            };
            let (from_info, received) = match info {
                Some(info) => tokio::select! {
                    biased;
                    received = info.recv() => (true, received),
                    received = packets.recv() => (false, received),
                },
                None => (false, packets.recv().await),
            };
            let event = match received {
                Ok(Some(message)) if from_info => self.on_info(&message).map(Some),
                Ok(Some(message)) => self.on_packet(&message),
                // The format stays valid when its track ends; the packets decide.
                _ if from_info && self.info.is_some() => {
                    self.tracks.as_mut().expect("just read").1 = None;
                    Ok(None)
                }
                Ok(None) => Ok(Some(SoundEvent::Ended)),
                Err(error) => {
                    if !is_track_absent(&error) {
                        tracing::debug!(%error, "the sound track failed");
                    }
                    Ok(Some(SoundEvent::Ended))
                }
            };
            let event = event.unwrap_or_else(|error| {
                tracing::warn!(%error, "unusable sound; playing the video without it");
                Some(SoundEvent::Ended)
            });
            match event {
                Some(SoundEvent::Ended) => {
                    if self.end() {
                        return SoundEvent::Ended;
                    }
                }
                Some(event) => return event,
                None => {}
            }
        }
    }

    /// Stop reading. Whether the sound had started.
    fn end(&mut self) -> bool {
        self.tracks = None;
        self.info.take().is_some()
    }

    fn on_info(&mut self, message: &[u8]) -> Result<SoundEvent, AudioTransportError> {
        let info = AudioInfo::decode(message)?;
        self.info = Some(info);
        Ok(SoundEvent::Format(info))
    }

    fn on_packet(&mut self, message: &Bytes) -> Result<Option<SoundEvent>, AudioTransportError> {
        let Some(info) = self.info else {
            return Ok(None);
        };
        let object = MediaObject::decode(message)
            .map_err(|e| AudioTransportError::MalformedObject(format!("{e:#}")))?;
        let packet = from_media_object(&object)?;
        if packet.samples_per_channel != info.samples_per_channel as usize {
            return Err(AudioTransportError::MalformedObject(format!(
                "a packet of {} samples, but the format says {}",
                packet.samples_per_channel, info.samples_per_channel
            )));
        }
        Ok(Some(SoundEvent::Packet(packet)))
    }
}

impl<D: PeerDirectory> AvHalf<D, EncodedFeed> {
    /// [`play_encoded`](Self::play_encoded) for a half that was connected with
    /// [`connect_live_admitted_with_sound`](Self::connect_live_admitted_with_sound): the sound goes
    /// to `sound` while the video goes to `video`. The result is the video's. Playing the half
    /// again after `stop` gives no sound until the next reconnect.
    pub async fn play_encoded_with_sound<S: EncodedVideoSink>(
        &mut self,
        video: &mut S,
        sound: &mut dyn EncodedAudioSink,
        stop: impl Future<Output = ()>,
    ) -> Result<PlayEnd, AvReconnectError> {
        tokio::pin!(stop);
        let mut epoch = self.epoch();
        let mut tracks = SoundTracks::new(self.session.take_added_tracks());
        loop {
            let event = {
                // Kept across sound events: dropping it would restart a reconnect in progress.
                let next = self.next_in_epoch();
                tokio::pin!(next);
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut stop => return Ok(PlayEnd::Stopped),
                        event = &mut next => break event,
                        event = tracks.next() => match event {
                            SoundEvent::Format(info) => sound.format(epoch, info),
                            SoundEvent::Packet(packet) => sound.packet(epoch, packet),
                            SoundEvent::Ended => sound.ended(epoch),
                        },
                    }
                }
            };
            match event {
                Ok(StreamEvent::Media(e)) => video.present(e.media),
                Ok(StreamEvent::Reconnected { .. }) => {
                    if tracks.end() {
                        sound.ended(epoch);
                    }
                    epoch = self.epoch();
                    tracks = SoundTracks::new(self.session.take_added_tracks());
                    video.epoch_started(epoch);
                }
                Ok(StreamEvent::Completed) => return Ok(PlayEnd::Completed),
                Err(AvReconnectError::Session(ReconnectError::ShutDown)) => {
                    return Ok(PlayEnd::ShutDown)
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use holochain_moq_audio_transport::to_media_object;
    use std::{collections::VecDeque, time::Duration};

    const INFO: AudioInfo = AudioInfo {
        sample_rate: 48_000,
        channels: 1,
        samples_per_channel: 960,
        sync: None,
    };

    /// Gives its messages, then ends cleanly, fails, or stays silent.
    struct Track(VecDeque<Bytes>, End);
    enum End {
        Clean,
        Failed,
        Silent,
    }

    #[async_trait]
    impl Subscription for Track {
        async fn recv(&mut self) -> anyhow::Result<Option<Bytes>> {
            if let Some(message) = self.0.pop_front() {
                return Ok(Some(message));
            }
            match self.1 {
                End::Clean => Ok(None),
                End::Failed => anyhow::bail!("lost"),
                End::Silent => std::future::pending().await,
            }
        }
    }

    fn packet(sequence: u64, samples_per_channel: usize) -> Bytes {
        let start_sample = sequence * samples_per_channel as u64;
        to_media_object(&EncodedAudio {
            sequence,
            start_sample,
            timestamp_us: start_sample * 1_000_000 / 48_000,
            samples_per_channel,
            packet: vec![0xFC, 1, 2],
        })
        .encode()
    }

    /// What the tracks give until they are silent: `f`ormat, packet number, `e`nded.
    async fn events(packets: Vec<Bytes>, end: End, info: Vec<Bytes>, info_end: End) -> Vec<String> {
        let mut tracks = SoundTracks {
            tracks: Some((
                Track(packets.into(), end),
                Some(Track(info.into(), info_end)),
            )),
            info: None,
        };
        let mut seen = vec![];
        while let Ok(event) = tokio::time::timeout(Duration::from_millis(50), tracks.next()).await {
            seen.push(match event {
                SoundEvent::Format(_) => "f".to_string(),
                SoundEvent::Packet(p) => p.sequence.to_string(),
                SoundEvent::Ended => "e".to_string(),
            });
        }
        seen
    }

    fn info() -> Vec<Bytes> {
        vec![INFO.encode().unwrap()]
    }

    #[tokio::test]
    async fn the_format_comes_first_and_survives_the_end_of_its_track() {
        let packets = || vec![packet(4, 960), packet(5, 960)];
        for info_end in [End::Silent, End::Clean, End::Failed] {
            assert_eq!(
                events(packets(), End::Clean, info(), info_end).await,
                ["f", "4", "5", "e"]
            );
        }
        assert_eq!(
            events(packets(), End::Silent, info(), End::Silent).await,
            ["f", "4", "5"]
        );
    }

    #[tokio::test]
    async fn sound_without_a_usable_format_is_never_reported() {
        let packets = || vec![packet(0, 960)];
        let junk = vec![Bytes::from_static(b"junk")];
        assert!(events(packets(), End::Silent, junk, End::Silent)
            .await
            .is_empty());
        for info_end in [End::Clean, End::Failed, End::Silent] {
            assert!(events(packets(), End::Silent, vec![], info_end)
                .await
                .is_empty());
        }
    }

    #[tokio::test]
    async fn a_bad_packet_ends_the_sound_once() {
        for bad in [Bytes::from_static(b"junk"), packet(1, 480)] {
            let packets = vec![packet(0, 960), bad, packet(2, 960)];
            assert_eq!(
                events(packets, End::Silent, info(), End::Silent).await,
                ["f", "0", "e"]
            );
        }
    }
}
