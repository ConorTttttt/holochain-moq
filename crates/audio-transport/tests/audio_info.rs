//! The audio description over a real shared connection: a viewer who joins late learns the format
//! from the info track and decodes the audio track with it.

use bytes::Bytes;
use holochain_moq_audio::SyntheticAudioFrameSource;
use holochain_moq_audio_transport::{
    audio_info_track, audio_track, publish_audio, AudioInfo, AudioReceiver, SyncPoint,
};
use holochain_moq_codec_opus::{AudioEncoder, OpusConfig};
use holochain_moq_realtime::{
    certs, transport::Publication, MoqLivePublication, MoqSubscribeNode, SubscribeTransport,
    Subscription, TrackSpec,
};
use std::time::Duration;
use tokio::time::timeout;

const T: Duration = Duration::from_secs(20);
const VIDEO: &str = "screen";
const RATE: u32 = 24_000;
const SAMPLES: usize = 480; // 20 ms

#[tokio::test(flavor = "multi_thread")]
async fn a_late_viewer_learns_the_format_and_decodes_the_audio() {
    let dir = std::env::temp_dir().join(format!("moq-audio-info-{}", std::process::id()));
    let (cert, key, pin) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let (audio, info) = (audio_track(VIDEO), audio_info_track(VIDEO));
    let added = [&audio, &info].map(|name| TrackSpec {
        name: name.clone(),
        priority: 1,
    });
    let (mut publication, mut handles) = MoqLivePublication::bind_with_tracks(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        VIDEO,
        &added,
        Default::default(),
        None,
        Default::default(),
    )
    .unwrap();
    let mut info_out = handles.pop().unwrap();
    let mut audio_out = handles.pop().unwrap();

    let first = AudioInfo {
        sample_rate: RATE,
        channels: 1,
        samples_per_channel: SAMPLES as u32,
        sync: None,
    };
    let sent = AudioInfo {
        sync: Some(SyncPoint {
            audio_start_sample: 4_800,
            video_timestamp_ms: 150,
        }),
        ..first
    };
    info_out.send(first.encode().unwrap()).await.unwrap();
    info_out.send(sent.encode().unwrap()).await.unwrap();
    publication.send(Bytes::from_static(b"video")).await.unwrap();
    let publishing = tokio::spawn(async move {
        let mut source = SyntheticAudioFrameSource::new(RATE, 1, SAMPLES, 100_000).paced();
        let mut encoder = AudioEncoder::new(OpusConfig::new(RATE, 1)).unwrap();
        let never = std::future::pending();
        let _ = publish_audio(&mut source, &mut encoder, &mut audio_out, never).await;
    });
    tokio::time::sleep(Duration::from_millis(500)).await;

    let url = format!("https://{}", publication.local_addr());
    let mut node =
        MoqSubscribeNode::new_with_pinned_identity(url.parse().unwrap(), "alice", pin).unwrap();
    node.connect().await.unwrap();
    let mut subs = node
        .subscribe_tracks_with_cancel(&[VIDEO, &audio, &info], std::future::pending())
        .await
        .unwrap();
    let mut info_in = subs.pop().unwrap();
    let audio_in = subs.pop().unwrap();

    let message = timeout(T, info_in.recv()).await.unwrap().unwrap().unwrap();
    let received = AudioInfo::decode(&message).unwrap();
    assert_eq!(received, sent, "the newest description");

    let mut receiver = AudioReceiver::new(audio_in, received.opus_config()).unwrap();
    for _ in 0..20 {
        let frame = timeout(T, receiver.next_frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!((frame.sample_rate, frame.channels), (RATE, 1));
        assert_eq!(frame.samples_per_channel(), SAMPLES);
        assert!(frame.start_sample > 0, "joined late");
    }
    publishing.abort();
    let _ = std::fs::remove_dir_all(&dir);
}
