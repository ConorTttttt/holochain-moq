//! Streaming quality, validation, keyframe interval, and frame-rate enforcement tests
//! for `holochain-moq-codec-av1`.

use holochain_moq_codec_av1::{
    svt::SvtLibrary, Av1Config, Av1Source, Decoder, EncoderKind, QueuePolicy,
    MAX_RAV1E_SPEED_PRESET,
};
use holochain_moq_realtime::{KeyframeRequests, MediaObjectSource};
use holochain_moq_video::SyntheticVideoFrameSource;
use std::time::{Duration, Instant};

#[test]
fn av1_config_validation_rejects_out_of_bounds_settings() {
    assert!(Av1Config::default().validate().is_ok());

    let mut bad = Av1Config::default();
    bad.fps = 0;
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.keyframe_interval = 0;
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.raw_queue_capacity = 0;
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.speed_preset = MAX_RAV1E_SPEED_PRESET + 1;
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.quantizer = 256;
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.threads = 0;
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.tiles = 0;
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.encoder = EncoderKind::SvtAv1 {
        preset: 14,
        crf: 35,
        level_of_parallelism: 0,
        in_flight: 1,
    };
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.encoder = EncoderKind::SvtAv1 {
        preset: 10,
        crf: 64,
        level_of_parallelism: 0,
        in_flight: 1,
    };
    assert!(bad.validate().is_err());

    let mut bad = Av1Config::default();
    bad.encoder = EncoderKind::SvtAv1 {
        preset: 10,
        crf: 35,
        level_of_parallelism: 0,
        in_flight: 0,
    };
    assert!(bad.validate().is_err());
}

#[tokio::test]
async fn rav1e_encodes_and_decodes_low_bandwidth_and_standard_profiles_with_custom_preset() {
    for (w, h, fps, speed_preset, quantizer, keyint) in [
        (640, 360, 15, 10, 80, 5),
        (1280, 720, 15, 9, 60, 15),
    ] {
        let cfg = Av1Config {
            width: w,
            height: h,
            fps,
            frames: 6,
            pace: false,
            keyframe_interval: keyint,
            speed_preset,
            quantizer,
            encoder: EncoderKind::Rav1e,
            ..Default::default()
        };
        let mut src = Av1Source::new(cfg).unwrap();
        let mut dec = Decoder::new().unwrap();
        let mut objects = 0u64;
        let mut decoded = 0u64;
        while let Some(obj) = src.next_object().await.unwrap() {
            objects += 1;
            let pics = dec.decode(&obj.payload).unwrap();
            for p in pics {
                assert_eq!((p.width, p.height), (w, h));
                decoded += 1;
            }
        }
        assert_eq!(objects, 6);
        assert_eq!(decoded, 6);
        let snap = src.stats().snapshot();
        assert_eq!(snap.captured_frames, 6);
        assert_eq!(snap.encoded_frames, 6);
        assert_eq!(snap.published_objects, 6);
    }
}

#[tokio::test]
async fn long_periodic_keyframe_interval_still_honors_on_demand_keyframe_requests() {
    // 2-second periodic interval at 15 FPS = 30 frames.
    // Request a forced keyframe mid-GOP and verify the encoder honors it immediately.
    let hub = KeyframeRequests::new(Duration::from_millis(0), Duration::from_millis(0));
    let cfg = Av1Config {
        width: 128,
        height: 72,
        fps: 15,
        frames: 12,
        pace: false,
        keyframe_interval: 30,
        encoder: EncoderKind::Rav1e,
        ..Default::default()
    };
    let mut src = Av1Source::new(cfg).unwrap().with_keyframe_requests(hub.clone());
    let mut keyframes = Vec::new();
    let mut groups = Vec::new();
    while let Some(obj) = src.next_object().await.unwrap() {
        if obj.random_access {
            keyframes.push(obj.sequence);
        }
        groups.push(obj.group);
        if obj.sequence == 3 {
            hub.request();
        }
    }
    assert_eq!(keyframes[0], 0, "frame 0 is always a keyframe");
    assert!(
        keyframes.len() >= 2,
        "on-demand request must force a keyframe before the 30-frame periodic interval; got {keyframes:?}"
    );
    // Every keyframe increments the group id.
    assert!(groups.last().copied().unwrap_or(0) >= 1);
}

#[tokio::test]
async fn frame_rate_pacing_and_divisor_enforce_object_rate_bounds() {
    // Paced 30 FPS synthetic source for 15 frames = 14 intervals * 33.33ms = ~466ms.
    let frames = 15u64;
    let fps = 30u32;
    let source = SyntheticVideoFrameSource::new(64, 64, fps, frames).paced();
    let cfg = Av1Config {
        width: 64,
        height: 64,
        fps,
        keyframe_interval: 15,
        encoder: EncoderKind::Rav1e,
        ..Default::default()
    };
    let mut av1 =
        Av1Source::from_video_source(cfg, Box::new(source), QueuePolicy::Lossless).unwrap();
    // Divisor 2 should encode every 2nd frame: 8 of 15 frames (indices 0,2,4,6,8,10,12,14).
    av1.control().set_frame_divisor(2);

    let started = Instant::now();
    let mut count = 0u64;
    while let Some(_obj) = av1.next_object().await.unwrap() {
        count += 1;
    }
    let elapsed = started.elapsed();
    let snap = av1.stats().snapshot();

    assert_eq!(snap.captured_frames, frames);
    assert_eq!(snap.encoded_frames, 8);
    assert_eq!(snap.skipped_frames, 7);
    assert_eq!(snap.published_objects, 8);
    assert_eq!(count, 8);
    // 14 intervals at 30 FPS is ~466ms; ensure it did not run unpaced (< 350ms).
    assert!(
        elapsed >= Duration::from_millis(350),
        "paced 30 FPS source finished too fast: {elapsed:?}"
    );
}

#[tokio::test]
async fn svt_av1_encodes_and_decodes_when_library_is_available() {
    if !SvtLibrary::available() {
        eprintln!("skipping SVT-AV1 round-trip test: libSvtAv1Enc.so.2 unavailable");
        return;
    }
    let cfg = Av1Config {
        width: 320,
        height: 180,
        fps: 15,
        frames: 6,
        pace: false,
        keyframe_interval: 5,
        encoder: EncoderKind::SvtAv1 {
            preset: 10,
            crf: 35,
            level_of_parallelism: 2,
            in_flight: 1,
        },
        ..Default::default()
    };
    let mut src = Av1Source::new(cfg).unwrap();
    let mut dec = Decoder::new().unwrap();
    let mut objects = 0u64;
    let mut decoded = 0u64;
    while let Some(obj) = src.next_object().await.unwrap() {
        objects += 1;
        for p in dec.decode(&obj.payload).unwrap() {
            assert_eq!((p.width, p.height), (320, 180));
            decoded += 1;
        }
    }
    assert_eq!(objects, 6);
    assert_eq!(decoded, 6);
}
