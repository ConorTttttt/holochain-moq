//! OPTIONAL validation against a real sound server. Not part of ordinary `cargo test` (it is
//! `#[ignore]`d); run it on a machine with PulseAudio or PipeWire while something plays:
//!
//! ```bash
//! MOQ_EXPECT_SOUND=1 cargo test -p holochain-moq-mic-alsa --test computer_sound -- --ignored --nocapture
//! ```
//!
//! Without `MOQ_EXPECT_SOUND` silence passes too. A failure to open or to capture always fails.

use holochain_moq_audio::{timestamp_us_for, AudioFrameSource};
use holochain_moq_mic_alsa::{ComputerSoundConfig, ComputerSoundSource};
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PulseAudio or PipeWire: run with --ignored"]
async fn the_sound_of_this_computer_is_recorded_without_gaps() {
    let mut source = ComputerSoundSource::open(ComputerSoundConfig {
        sample_rate: 48_000,
        channels: 2,
        frame_samples: 960,
        queue_frames: 16,
    })
    .expect("open the computer's sound");
    let mut peak = 0;
    let mut next = 0;
    for _ in 0..100 {
        let frame = tokio::time::timeout(Duration::from_secs(5), source.next_frame())
            .await
            .expect("a frame within 5 s")
            .expect("no capture error")
            .expect("computer sound has no end");
        frame.validate().unwrap();
        assert_eq!((frame.sample_rate, frame.channels), (48_000, 2));
        assert_eq!(frame.start_sample, next);
        assert_eq!(frame.timestamp_us, timestamp_us_for(next, 48_000));
        next = frame.next_start_sample();
        peak = peak.max(frame.samples.iter().map(|s| s.unsigned_abs()).max().unwrap());
    }
    println!("2 s recorded, peak {peak}, dropped {}", source.dropped_frames());
    if std::env::var_os("MOQ_EXPECT_SOUND").is_some() {
        assert!(peak > 1_000, "only silence was recorded (peak {peak})");
    }
}
