//! The optional sound of a share, over the real stack: real AV1 and Opus, real QUIC/MoQ, discovery
//! through a (counting, in-memory) directory and the decode-free viewer. No capture hardware: the
//! sources are synthetic.

use async_trait::async_trait;
use holochain_moq_audio::{AudioFrame, AudioFrameSource, AudioSourceError, SyntheticAudioFrameSource};
use holochain_moq_audio_transport::AudioInfo;
use holochain_moq_av_reconnect::{EncodedAudioSink, EncodedVideoSink};
use holochain_moq_codec_av1::Av1Config;
use holochain_moq_codec_opus::{AudioDecoder, EncodedAudio};
use holochain_moq_node::{
    DirectoryError, InMemoryPeerDirectory, PeerDirectory, RealtimeNode, RetryPolicy,
    SessionDirectory,
};
use holochain_moq_protocol::{
    AgentPubKeyB64, EndpointAdvertisement, Peer, PeerEndpoint, Session, SessionId, Stream, StreamId,
};
use holochain_moq_realtime::MediaObject;
use holochain_moq_screenshare::{
    no_probe, system_clock, watch_encoded, watch_encoded_with_sound, PlayEnd, ShareConfig,
    ShareSound, Sharer, SoundHandle, SoundState, WatchError,
};
use holochain_moq_video::SyntheticVideoFrameSource;
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{sync::oneshot, task::JoinHandle};

const T: Duration = Duration::from_secs(45);
const RATE: u32 = 48_000;
const SAMPLES: usize = 960; // 20 ms
const FPS: u32 = 15;

// ---- the network ---------------------------------------------------------------------------------

/// The directory, counting every call: these would be Holochain calls.
struct Counting(InMemoryPeerDirectory, Arc<AtomicUsize>);

impl Counting {
    fn inner(&self) -> &InMemoryPeerDirectory {
        self.1.fetch_add(1, Ordering::SeqCst);
        &self.0
    }
}

#[async_trait]
impl PeerDirectory for Counting {
    async fn local_identity(&self) -> Result<AgentPubKeyB64, DirectoryError> {
        self.inner().local_identity().await
    }
    async fn find_peer(&self, a: &AgentPubKeyB64) -> Result<Option<Peer>, DirectoryError> {
        self.inner().find_peer(a).await
    }
    async fn find_advertisements(
        &self,
        a: &AgentPubKeyB64,
    ) -> Result<Option<Vec<EndpointAdvertisement>>, DirectoryError> {
        self.inner().find_advertisements(a).await
    }
    async fn find_stream(&self, id: &StreamId) -> Result<Option<Stream>, DirectoryError> {
        self.inner().find_stream(id).await
    }
    async fn list_streams(&self) -> Result<Vec<Stream>, DirectoryError> {
        self.inner().list_streams().await
    }
    async fn publish_endpoint(&self, e: PeerEndpoint) -> Result<(), DirectoryError> {
        self.inner().publish_endpoint(e).await
    }
    async fn publish_stream(&self, s: Stream) -> Result<(), DirectoryError> {
        self.inner().publish_stream(s).await
    }
}

#[async_trait]
impl SessionDirectory for Counting {
    async fn publish_session(&self, s: Session) -> Result<(), DirectoryError> {
        self.inner().publish_session(s).await
    }
    async fn find_session(&self, id: &SessionId) -> Result<Option<Session>, DirectoryError> {
        self.inner().find_session(id).await
    }
    async fn list_live_sessions(&self) -> Result<Vec<Session>, DirectoryError> {
        self.inner().list_live_sessions().await
    }
}

type Node = Arc<RealtimeNode<Counting>>;

/// Alice, Bob, and how often either has used the directory.
fn network() -> (Node, Node, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let alice = InMemoryPeerDirectory::new("alice");
    let bob = alice.as_agent("bob");
    let node = |directory| Arc::new(RealtimeNode::new(Counting(directory, calls.clone())));
    let (alice, bob) = (node(alice), node(bob));
    (alice, bob, calls)
}

// ---- the share -----------------------------------------------------------------------------------

fn cfg(label: &str, bind: SocketAddr) -> ShareConfig {
    ShareConfig {
        bind,
        cert_dir: std::env::temp_dir().join(format!(
            "moq-sound-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        )),
        av1: Av1Config {
            fps: FPS,
            keyframe_interval: 5,
            ..Default::default()
        },
        title: None,
        session_ttl: Duration::from_secs(3600),
    }
}

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

/// A tone that never ends, in real time like a microphone.
fn tone() -> SyntheticAudioFrameSource {
    SyntheticAudioFrameSource::new(RATE, 1, SAMPLES, u64::MAX).paced()
}

fn sound(source: impl AudioFrameSource + 'static) -> ShareSound {
    ShareSound::new(Box::new(source), RATE, 1, SAMPLES as u32).unwrap()
}

struct Share {
    session: SessionId,
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    task: JoinHandle<Sharer>,
}

/// Announce and run a share of a moving test picture with `sound`.
async fn share(alice: &Node, sharer: Sharer) -> Share {
    let session = sharer
        .announce(alice, sharer.endpoint(), None)
        .await
        .unwrap()
        .session_id;
    let address = sharer.endpoint().address.parse().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let mut sharer = sharer;
    let task = tokio::spawn(async move {
        let video = SyntheticVideoFrameSource::new(64, 64, FPS, u64::MAX).paced();
        sharer
            .run(Box::new(video), async {
                let _ = stopped.await;
            })
            .await
            .expect("publishing the video");
        sharer
    });
    Share {
        session,
        address,
        stop,
        task,
    }
}

fn bind(label: &str, sound: Option<ShareSound>) -> Sharer {
    let id = SessionId(uuid::Uuid::new_v4());
    Sharer::bind_with_sound(&cfg(label, loopback()), id, None, sound).unwrap()
}

impl Share {
    async fn stop(self) -> Sharer {
        let _ = self.stop.send(());
        self.task.await.unwrap()
    }
}

// ---- the viewer ----------------------------------------------------------------------------------

#[derive(Default)]
struct Seen {
    epoch: u32,
    /// Epoch of each video object.
    video: Vec<u32>,
    formats: Vec<(u32, AudioInfo)>,
    packets: Vec<(u32, EncodedAudio)>,
    ended: Vec<u32>,
}

#[derive(Clone, Default)]
struct View(Arc<Mutex<Seen>>);

impl View {
    fn get<R>(&self, f: impl FnOnce(&Seen) -> R) -> R {
        f(&self.0.lock().unwrap())
    }

    async fn until(&self, what: &str, enough: impl Fn(&Seen) -> bool) {
        tokio::time::timeout(T, async {
            while !self.get(&enough) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    /// Wait for `n` more video objects.
    async fn more_video(&self, n: usize) {
        let before = self.get(|s| s.video.len());
        self.until("more video", |s| s.video.len() >= before + n)
            .await;
    }
}

impl EncodedVideoSink for View {
    fn epoch_started(&mut self, epoch: u32) {
        self.0.lock().unwrap().epoch = epoch;
    }
    fn present(&mut self, _: MediaObject) {
        let mut seen = self.0.lock().unwrap();
        let epoch = seen.epoch;
        seen.video.push(epoch);
    }
}

impl EncodedAudioSink for View {
    fn format(&mut self, epoch: u32, info: AudioInfo) {
        self.0.lock().unwrap().formats.push((epoch, info));
    }
    fn packet(&mut self, epoch: u32, packet: EncodedAudio) {
        self.0.lock().unwrap().packets.push((epoch, packet));
    }
    fn ended(&mut self, epoch: u32) {
        self.0.lock().unwrap().ended.push(epoch);
    }
}

struct Viewer {
    view: View,
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<PlayEnd, WatchError>>,
}

fn policy() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 40,
        initial_delay: Duration::from_millis(50),
        max_delay: Duration::from_millis(250),
    }
}

fn watch(bob: &Node, id: SessionId, with_sound: bool) -> Viewer {
    let view = View::default();
    let (stop, stopped) = oneshot::channel::<()>();
    let (node, mut video, mut audio) = (bob.clone(), view.clone(), view.clone());
    let task = tokio::spawn(async move {
        let stop = async {
            let _ = stopped.await;
        };
        if with_sound {
            watch_encoded_with_sound(
                node,
                &id,
                &mut video,
                Some(&mut audio),
                policy(),
                system_clock(),
                None,
                |_| {},
                stop,
                no_probe(),
            )
            .await
        } else {
            watch_encoded(
                node,
                &id,
                &mut video,
                policy(),
                system_clock(),
                None,
                |_| {},
                stop,
            )
            .await
        }
    });
    Viewer { view, stop, task }
}

impl Viewer {
    async fn stop(self) {
        let _ = self.stop.send(());
        let end = tokio::time::timeout(T, self.task).await.unwrap().unwrap();
        assert_eq!(end.unwrap(), PlayEnd::Stopped);
    }
}

// ---- tests ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_gets_picture_and_sound_without_holochain_calls() {
    let (alice, bob, calls) = network();
    let share = share(&alice, bind("both", Some(sound(tone())))).await;
    let viewer = watch(&bob, share.session, true);
    viewer
        .view
        .until("both tracks", |s| s.video.len() >= 3 && s.packets.len() >= 3)
        .await;
    let calls_before = calls.load(Ordering::SeqCst);
    viewer
        .view
        .until("the sync point and more of both", |s| {
            s.formats.iter().any(|(_, f)| f.sync.is_some())
                && s.video.len() >= 10
                && s.packets.len() >= 60
        })
        .await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        calls_before,
        "delivering media used the directory"
    );

    viewer.view.get(|s| {
        for (epoch, f) in &s.formats {
            assert_eq!(
                (*epoch, f.sample_rate, f.channels, f.samples_per_channel),
                (0, RATE, 1, SAMPLES as u32)
            );
        }
        // Both sources started together and run in real time, so the two positions of the sync
        // point are close. The bound only has to be safe on a busy machine.
        let sync = s.formats.iter().find_map(|(_, f)| f.sync).unwrap();
        let audio_ms = sync.audio_start_sample * 1000 / u64::from(RATE);
        assert!(
            audio_ms.abs_diff(sync.video_timestamp_ms) < 1_000,
            "{sync:?}"
        );
        for pair in s.packets.windows(2) {
            assert!(pair[1].1.start_sample > pair[0].1.start_sample);
        }
        assert!(s.ended.is_empty());
        let mut decoder = AudioDecoder::new(s.formats[0].1.opus_config()).unwrap();
        let loud = s
            .packets
            .iter()
            .map(|(_, p)| peak(&decoder.decode(p).unwrap()))
            .max();
        assert!(loud > Some(1_000), "the tone was not in the packets");
    });

    // Ending the share ends the watch normally.
    share.stop().await.finish().await;
    let end = tokio::time::timeout(T, viewer.task).await.unwrap().unwrap();
    assert_eq!(end.unwrap(), PlayEnd::Completed);
}

fn peak(frame: &AudioFrame) -> u16 {
    frame.samples.iter().map(|s| s.unsigned_abs()).max().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_microphone_that_fails_ends_the_sound_and_the_video_continues() {
    let (alice, bob, _) = network();
    // Five seconds of sound, so the viewer is there when it fails.
    let source = tone().fail_after(250, "unplugged");
    let sound = sound(source);
    let handle = sound.handle();
    let share = share(&alice, bind("fails", Some(sound))).await;
    let viewer = watch(&bob, share.session, true);
    viewer
        .view
        .until("the sound to end", |s| !s.packets.is_empty() && s.ended == [0])
        .await;
    match handle.state() {
        SoundState::Ended { error: Some(e) } => assert!(e.contains("unplugged"), "{e}"),
        other => panic!("{other:?}"),
    }
    let packets = viewer.view.get(|s| s.packets.len());
    viewer.view.more_video(10).await;
    assert_eq!(viewer.view.get(|s| s.packets.len()), packets);

    // Somebody who joins now has the video. At most they are told that the sound is over.
    let late = watch(&bob, share.session, true);
    late.view.more_video(10).await;
    late.view.get(|s| {
        assert!(s.packets.len() <= 1);
        assert!(s.formats.is_empty() || s.ended == [0]);
    });

    late.stop().await;
    viewer.stop().await;
    share.stop().await.finish().await;
}

/// Never delivers anything, like a stuck device.
struct Stalled;

#[async_trait]
impl AudioFrameSource for Stalled {
    async fn next_frame(&mut self) -> Result<Option<AudioFrame>, AudioSourceError> {
        std::future::pending().await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_or_flooding_sound_does_not_hold_up_the_video() {
    let flood = SyntheticAudioFrameSource::new(RATE, 1, SAMPLES, u64::MAX);
    for (label, sound) in [("stalled", sound(Stalled)), ("flood", sound(flood))] {
        let (alice, bob, _) = network();
        let share = share(&alice, bind(label, Some(sound))).await;
        let viewer = watch(&bob, share.session, true);
        viewer.view.more_video(20).await;
        viewer.view.get(|s| {
            assert_eq!(s.packets.is_empty(), label == "stalled", "{label}");
            assert!(s.video.iter().all(|epoch| *epoch == 0), "{label}");
        });
        viewer.stop().await;
        share.stop().await.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn muting_sends_silence_and_keeps_the_audio_clock_running() {
    let (alice, bob, _) = network();
    let sound = sound(tone());
    let handle: SoundHandle = sound.handle();
    assert_eq!(handle.state(), SoundState::Starting);
    handle.set_muted(true);
    let share = share(&alice, bind("mute", Some(sound))).await;
    let viewer = watch(&bob, share.session, true);
    viewer
        .view
        .until("silent packets", |s| s.packets.len() >= 20)
        .await;
    assert_eq!(handle.state(), SoundState::Live);
    // Everything sent up to here was muted.
    let muted = viewer.view.get(|s| s.packets.len());
    handle.set_muted(false);
    viewer
        .view
        .until("packets after unmuting", |s| s.packets.len() >= muted + 40)
        .await;

    viewer.view.get(|s| {
        let mut decoder = AudioDecoder::new(s.formats[0].1.opus_config()).unwrap();
        let peaks: Vec<u16> = s
            .packets
            .iter()
            .map(|(_, p)| peak(&decoder.decode(p).unwrap()))
            .collect();
        let (silent, after) = peaks.split_at(muted);
        assert!(silent.iter().all(|p| *p < 100), "{silent:?}");
        assert!(after.iter().any(|p| *p > 1_000), "{after:?}");
        assert!(s.ended.is_empty() && !handle.is_muted());
    });
    viewer.stop().await;
    share.stop().await.finish().await;
    assert_eq!(handle.state(), SoundState::Ended { error: None });
}

#[tokio::test(flavor = "multi_thread")]
async fn old_and_new_viewers_and_shares_work_together() {
    let (alice, bob, _) = network();
    // A share without sound, as every older version publishes it.
    let silent = share(&alice, bind("silent", None)).await;
    let viewer = watch(&bob, silent.session, true);
    viewer.view.more_video(10).await;
    viewer.view.get(|s| {
        assert!(s.formats.is_empty() && s.packets.is_empty() && s.ended.is_empty());
        assert!(s.video.iter().all(|epoch| *epoch == 0), "it reconnected");
    });
    viewer.stop().await;
    silent.stop().await.finish().await;

    // A viewer that only knows the video track.
    let (alice, bob, _) = network();
    let loud = share(&alice, bind("loud", Some(sound(tone())))).await;
    let viewer = watch(&bob, loud.session, false);
    viewer.view.more_video(10).await;
    viewer.stop().await;
    loud.stop().await.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn both_tracks_reconnect_together_as_one_new_epoch() {
    let (alice, bob, _) = network();
    let first = share(&alice, bind("restart-1", Some(sound(tone())))).await;
    let (id, address) = (first.session, first.address);
    let viewer = watch(&bob, id, true);
    viewer
        .view
        .until("the first session", |s| {
            s.video.len() >= 3 && s.packets.len() >= 3
        })
        .await;
    first.stop().await.abort().await;

    // The same session comes back at the same address, which may take the system a moment to free.
    let give_up = tokio::time::Instant::now() + Duration::from_secs(6);
    let second = loop {
        let again = Some(sound(tone()));
        match Sharer::bind_with_sound(&cfg("restart-2", address), id, None, again) {
            Ok(sharer) => break sharer,
            Err(e) if tokio::time::Instant::now() >= give_up => panic!("{e:#}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let second = share(&alice, second).await;
    viewer
        .view
        .until("both tracks of the second session", |s| {
            s.video.iter().filter(|e| **e == 1).count() >= 3
                && s.packets.iter().filter(|(e, _)| *e == 1).count() >= 3
        })
        .await;
    viewer.view.get(|s| {
        assert_eq!(s.epoch, 1, "one reconnect for both tracks");
        assert_eq!(s.ended, [0], "the first session's sound ended once");
        assert!(s.packets.windows(2).all(|w| w[0].0 <= w[1].0));
        let format = s.formats.iter().find(|(e, _)| *e == 1);
        assert!(format.is_some(), "the new epoch announces its format");
    });
    viewer.stop().await;
    second.stop().await.finish().await;
}
