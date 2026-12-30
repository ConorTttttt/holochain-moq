use crate::{timestamp_us_for, AudioFrame, AudioFrameSource, AudioSourceError};
use async_trait::async_trait;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc, Mutex,
    },
};

/// How much of the second source is kept ready, in ms: its frames do not arrive evenly.
const TARGET_MS: usize = 60;
/// More than this is never kept; the oldest sound is skipped down to the target.
const MAX_MS: usize = 200;
/// The clocks are only corrected when the buffer is off by more than this.
const TOLERANCE: f64 = 0.005;
/// The strongest correction: half a percent, which is not heard.
const MAX_CORRECTION: f64 = 0.005;
/// Frames of the second source to take for one mixed frame at most, so that a source that is
/// always ready cannot keep the first one waiting.
const MAX_CATCH_UP: usize = 32;
/// Over how much of a frame the volume is lowered when the sum gets too loud, in ms.
const LIMITER_ATTACK_MS: usize = 5;
/// How much of the full volume comes back with each frame after that.
const LIMITER_RELEASE: f32 = 0.02;

/// Mute, volume and state of one source. A cheap, cloneable handle.
#[derive(Debug, Clone)]
pub struct SourceControl(Arc<Control>);

#[derive(Debug)]
struct Control {
    muted: AtomicBool,
    volume: AtomicU8,
    /// `Some` once the source is over, with the reason unless it just ended.
    ended: Mutex<Option<Option<String>>>,
}

impl Default for SourceControl {
    fn default() -> Self {
        Self(Arc::new(Control {
            muted: AtomicBool::new(false),
            volume: AtomicU8::new(100),
            ended: Mutex::new(None),
        }))
    }
}

impl SourceControl {
    /// Takes effect with the next frame. The source stays open.
    pub fn set_muted(&self, muted: bool) {
        self.0.muted.store(muted, Ordering::SeqCst);
    }

    pub fn is_muted(&self) -> bool {
        self.0.muted.load(Ordering::SeqCst)
    }

    /// In percent; more than 100 is 100. Takes effect with the next frame.
    pub fn set_volume(&self, percent: u8) {
        self.0.volume.store(percent.min(100), Ordering::SeqCst);
    }

    pub fn volume(&self) -> u8 {
        self.0.volume.load(Ordering::SeqCst)
    }

    /// `Some` once the source is over, with the reason unless it just ended.
    pub fn ended(&self) -> Option<Option<String>> {
        self.0.ended.lock().unwrap().clone()
    }

    /// Record the end of the source; the first one is kept.
    pub fn end(&self, error: Option<String>) {
        self.0.ended.lock().unwrap().get_or_insert(error);
    }

    fn gain(&self) -> f32 {
        if self.is_muted() {
            0.0
        } else {
            f32::from(self.volume()) / 100.0
        }
    }

    /// Mute or turn down `samples`.
    pub fn apply(&self, samples: &mut [i16]) {
        let gain = self.gain();
        if gain < 1.0 {
            for sample in samples {
                *sample = (f32::from(*sample) * gain) as i16;
            }
        }
    }
}

/// Two sources as one stereo source, each with its own [`SourceControl`].
///
/// The first source sets the pace and the positions. The second one has another clock, so it goes
/// through a short buffer (about 60 ms) and is played up to 0.5% faster or slower to keep that
/// buffer at its size. If it delivers nothing, the first one is heard alone.
///
/// If one source ends or fails, the other goes on alone; the positions continue. The mix is over
/// when both are, with the error of the last one. Both must have the same sample rate and frame
/// size, 1 or 2 channels, and a `next_frame` that loses nothing when it is dropped while waiting.
pub struct MixedAudioSource {
    sample_rate: u32,
    lead: Input,
    other: Input,
    /// Where the lead goes on if it lost nothing; `None` before its first frame.
    lead_next: Option<u64>,
    /// The same for the other source.
    other_next: Option<u64>,
    buffer: DriftBuffer,
    /// Where the mix goes on.
    next: Option<u64>,
    sequence: u64,
    limiter: Limiter,
}

struct Input {
    source: Option<Box<dyn AudioFrameSource>>,
    control: SourceControl,
}

impl Input {
    async fn next(&mut self) -> Result<Option<AudioFrame>, AudioSourceError> {
        match &mut self.source {
            Some(source) => source.next_frame().await,
            None => std::future::pending().await,
        }
    }

    /// Release the source and keep the reason.
    fn end(&mut self, error: Option<&AudioSourceError>) {
        self.source = None;
        self.control.end(error.map(ToString::to_string));
    }
}

impl MixedAudioSource {
    /// `first` should be the source that is least likely to pause.
    pub fn new(
        first: (Box<dyn AudioFrameSource>, SourceControl),
        second: (Box<dyn AudioFrameSource>, SourceControl),
        sample_rate: u32,
    ) -> Self {
        let input = |(source, control)| Input {
            source: Some(source),
            control,
        };
        Self {
            sample_rate,
            lead: input(first),
            other: input(second),
            lead_next: None,
            other_next: None,
            buffer: DriftBuffer::new(sample_rate),
            next: None,
            sequence: 0,
            limiter: Limiter::new(sample_rate),
        }
    }

    fn check(&self, frame: &AudioFrame) -> Result<(), AudioSourceError> {
        frame.validate()?;
        if frame.sample_rate != self.sample_rate || !(1..=2).contains(&frame.channels) {
            return Err(AudioSourceError::UnsupportedFormat(format!(
                "{} Hz with {} channels cannot be mixed at {} Hz",
                frame.sample_rate, frame.channels, self.sample_rate
            )));
        }
        Ok(())
    }

    /// Keep a frame of the other source, with silence for what it lost before it.
    fn keep(&mut self, frame: &AudioFrame) {
        let lost = self
            .other_next
            .map_or(0, |next| frame.start_sample.saturating_sub(next));
        self.other_next = Some(frame.next_start_sample());
        self.buffer.push_silence(lost);
        self.buffer.push(stereo(frame));
    }

    /// A frame of the lead with the other source added.
    fn mix(&mut self, frame: &AudioFrame) -> AudioFrame {
        // What the lead lost is lost for both.
        let lost = self
            .lead_next
            .map_or(0, |next| frame.start_sample.saturating_sub(next));
        self.lead_next = Some(frame.next_start_sample());
        self.buffer.skip(lost);

        let mut other = vec![[0.0; 2]; frame.samples_per_channel()];
        self.buffer.read(&mut other);
        let (lead_gain, other_gain) = (self.lead.control.gain(), self.other.control.gain());
        let mut sum: Vec<[f32; 2]> = stereo(frame)
            .zip(other)
            .map(|(a, b)| [0, 1].map(|c| a[c] * lead_gain + b[c] * other_gain))
            .collect();
        self.limiter.apply(&mut sum);

        let start_sample = self.next.map_or(frame.start_sample, |next| next + lost);
        let mixed = AudioFrame {
            sample_rate: self.sample_rate,
            channels: 2,
            sequence: self.sequence,
            start_sample,
            timestamp_us: timestamp_us_for(start_sample, self.sample_rate),
            // `as` keeps the value in range.
            samples: sum.iter().flatten().map(|s| s.round() as i16).collect(),
        };
        self.sequence += 1;
        self.next = Some(mixed.next_start_sample());
        mixed
    }
}

#[async_trait]
impl AudioFrameSource for MixedAudioSource {
    async fn next_frame(&mut self) -> Result<Option<AudioFrame>, AudioSourceError> {
        let mut taken = 0;
        loop {
            let (from_lead, result) = tokio::select! {
                biased;
                result = self.other.next(), if taken < MAX_CATCH_UP => (false, result),
                result = self.lead.next() => (true, result),
            };
            let result = result.and_then(|frame| match frame {
                Some(frame) => self.check(&frame).map(|()| Some(frame)),
                None => Ok(None),
            });
            match (from_lead, result) {
                (true, Ok(Some(frame))) => return Ok(Some(self.mix(&frame))),
                (false, Ok(Some(frame))) => {
                    taken += 1;
                    self.keep(&frame);
                }
                (from_lead, over) => {
                    let input = if from_lead {
                        &mut self.lead
                    } else {
                        &mut self.other
                    };
                    input.end(over.as_ref().err());
                    if self.lead.source.is_none() && self.other.source.is_none() {
                        return over;
                    }
                    if from_lead {
                        // The other one sets the pace now. What it had ready is dropped: it would
                        // be heard late from here on.
                        std::mem::swap(&mut self.lead, &mut self.other);
                        self.lead_next = self.other_next.take();
                        self.buffer = DriftBuffer::new(self.sample_rate);
                    }
                }
            }
        }
    }
}

/// The samples of a frame as left and right.
fn stereo(frame: &AudioFrame) -> impl Iterator<Item = [f32; 2]> + '_ {
    frame.samples.chunks_exact(frame.channels.into()).map(|s| {
        let left = f32::from(s[0]);
        [left, s.get(1).map_or(left, |right| f32::from(*right))]
    })
}

/// Samples of a source on their way to another clock.
struct DriftBuffer {
    rate: f64,
    target: usize,
    max: usize,
    /// The first one is before the current position: the interpolation needs it.
    samples: VecDeque<[f32; 2]>,
    /// Position between the second and the third sample, 0 or more and less than 1.
    phase: f64,
    /// The usual fill, in samples.
    average: f64,
    playing: bool,
}

impl DriftBuffer {
    fn new(sample_rate: u32) -> Self {
        let samples = |ms| sample_rate as usize * ms / 1000;
        Self {
            rate: sample_rate.into(),
            target: samples(TARGET_MS),
            max: samples(MAX_MS),
            samples: VecDeque::new(),
            phase: 0.0,
            average: 0.0,
            playing: false,
        }
    }

    fn push(&mut self, samples: impl Iterator<Item = [f32; 2]>) {
        self.samples.extend(samples);
        if self.samples.len() > self.max {
            self.trim();
        }
    }

    fn push_silence(&mut self, samples: u64) {
        let samples = samples.min(self.max as u64) as usize;
        self.push(std::iter::repeat([0.0; 2]).take(samples));
    }

    fn skip(&mut self, samples: u64) {
        let samples = samples.min(self.samples.len() as u64) as usize;
        self.samples.drain(..samples);
    }

    /// Skip the oldest samples down to the target.
    fn trim(&mut self) {
        self.samples
            .drain(..self.samples.len().saturating_sub(self.target));
        self.average = self.target as f64;
    }

    /// Fill `out` for the other clock. What is not there stays as it is.
    fn read(&mut self, out: &mut [[f32; 2]]) {
        if !self.playing {
            if self.samples.len() < self.target {
                return;
            }
            self.trim();
            self.phase = 0.0;
            self.playing = true;
        }
        self.average += (self.samples.len() as f64 - self.average) * 0.02;
        let error = (self.average - self.target as f64) / self.rate;
        let step = if error.abs() < TOLERANCE {
            1.0
        } else {
            1.0 + (error * 0.1).clamp(-MAX_CORRECTION, MAX_CORRECTION)
        };
        for slot in out {
            if self.samples.len() < 4 {
                self.playing = false; // ran dry: wait for the target again
                return;
            }
            let s = &self.samples;
            *slot = [0, 1].map(|c| cubic([s[0][c], s[1][c], s[2][c], s[3][c]], self.phase as f32));
            self.phase += step;
            while self.phase >= 1.0 {
                self.samples.pop_front();
                self.phase -= 1.0;
            }
        }
    }
}

/// Catmull-Rom interpolation between the two middle points; exactly the second one at 0.
fn cubic([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

/// Turns the sum down while it is too loud for 16 bits, instead of cutting off its peaks.
struct Limiter {
    gain: f32,
    attack: usize,
}

impl Limiter {
    fn new(sample_rate: u32) -> Self {
        Self {
            gain: 1.0,
            attack: (sample_rate as usize * LIMITER_ATTACK_MS / 1000).max(1),
        }
    }

    fn apply(&mut self, samples: &mut [[f32; 2]]) {
        let peak = samples.iter().flatten().fold(0.0f32, |m, s| m.max(s.abs()));
        let limit = f32::from(i16::MAX);
        let allowed = if peak > limit { limit / peak } else { 1.0 };
        let (from, to) = (self.gain, allowed.min(self.gain + LIMITER_RELEASE));
        self.gain = to;
        if from >= 1.0 && to >= 1.0 {
            return;
        }
        for (i, sample) in samples.iter_mut().enumerate() {
            let gain = from + (to - from) * (i as f32 / self.attack as f32).min(1.0);
            *sample = sample.map(|s| s * gain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    const RATE: u32 = 48_000;
    const FRAME: usize = 960;
    /// Frames until the other source is heard: the target, and one that is mixed meanwhile.
    const SETTLED: u64 = 5;

    /// A source that delivers what the test sends, and is over when the test drops the sender.
    struct Fed(mpsc::UnboundedReceiver<Result<AudioFrame, AudioSourceError>>);

    #[async_trait]
    impl AudioFrameSource for Fed {
        async fn next_frame(&mut self) -> Result<Option<AudioFrame>, AudioSourceError> {
            self.0.recv().await.transpose()
        }
    }

    type Feed = mpsc::UnboundedSender<Result<AudioFrame, AudioSourceError>>;

    fn frame(index: u64, channels: u16, sample: impl Fn(u64) -> i16) -> AudioFrame {
        let start_sample = index * FRAME as u64;
        AudioFrame {
            sample_rate: RATE,
            channels,
            sequence: index,
            start_sample,
            timestamp_us: timestamp_us_for(start_sample, RATE),
            samples: (0..FRAME as u64)
                .flat_map(|i| vec![sample(start_sample + i); channels.into()])
                .collect(),
        }
    }

    struct Rig {
        mix: MixedAudioSource,
        lead: Option<Feed>,
        other: Option<Feed>,
        controls: [SourceControl; 2],
    }

    /// A mono lead and a stereo other source.
    fn rig() -> Rig {
        let (lead, lead_source) = mpsc::unbounded_channel();
        let (other, other_source) = mpsc::unbounded_channel();
        let controls = [SourceControl::default(), SourceControl::default()];
        Rig {
            mix: MixedAudioSource::new(
                (Box::new(Fed(lead_source)), controls[0].clone()),
                (Box::new(Fed(other_source)), controls[1].clone()),
                RATE,
            ),
            lead: Some(lead),
            other: Some(other),
            controls,
        }
    }

    impl Rig {
        fn send_lead(&self, index: u64, value: i16) {
            let frame = frame(index, 1, |_| value);
            self.lead.as_ref().unwrap().send(Ok(frame)).unwrap();
        }

        fn send_other(&self, index: u64, value: i16) {
            let frame = frame(index, 2, |_| value);
            self.other.as_ref().unwrap().send(Ok(frame)).unwrap();
        }

        async fn next(&mut self) -> AudioFrame {
            let frame = self.mix.next_frame().await.unwrap().unwrap();
            frame.validate().unwrap();
            assert_eq!((frame.channels, frame.samples_per_channel()), (2, FRAME));
            frame
        }

        /// Constant values from both, for the frames `from..to`; the last mixed frame.
        async fn both(&mut self, from: u64, to: u64, lead: i16, other: i16) -> AudioFrame {
            let mut last = None;
            for i in from..to {
                self.send_other(i, other);
                self.send_lead(i, lead);
                let frame = self.next().await;
                assert_eq!(frame.start_sample, i * FRAME as u64);
                last = Some(frame);
            }
            last.unwrap()
        }
    }

    fn all(frame: &AudioFrame, value: i16) -> bool {
        frame.samples.iter().all(|s| *s == value)
    }

    #[tokio::test]
    async fn both_sources_are_added_and_controlled_separately() {
        let mut rig = rig();
        let mixed = rig.both(0, SETTLED, 1_000, 200).await;
        assert!(all(&mixed, 1_200), "{:?}", &mixed.samples[..4]);

        rig.controls[0].set_muted(true);
        assert!(all(&rig.both(5, 6, 1_000, 200).await, 200));
        rig.controls[0].set_muted(false);
        rig.controls[1].set_volume(50);
        assert!(all(&rig.both(6, 7, 1_000, 200).await, 1_100));
        rig.controls[1].set_muted(true);
        assert!(all(&rig.both(7, 8, 1_000, 200).await, 1_000));
    }

    #[tokio::test]
    async fn the_lead_is_heard_alone_while_the_other_delivers_nothing() {
        let mut rig = rig();
        for i in 0..3 {
            rig.send_lead(i, 1_000);
            assert!(all(&rig.next().await, 1_000));
        }
    }

    #[tokio::test]
    async fn either_source_goes_on_alone_with_continuous_positions() {
        // The other one fails.
        let mut rig = rig();
        rig.both(0, SETTLED, 1_000, 200).await;
        let lost = AudioSourceError::DeviceDisconnected("unplugged".into());
        rig.other.take().unwrap().send(Err(lost)).unwrap();
        let mut last = None;
        for i in SETTLED..SETTLED + 6 {
            rig.send_lead(i, 1_000);
            last = Some(rig.next().await);
        }
        assert!(all(last.as_ref().unwrap(), 1_000));
        assert!(rig.controls[1].ended().unwrap().unwrap().contains("unplugged"));
        assert_eq!(rig.controls[0].ended(), None);

        // The lead ends.
        let mut rig = self::rig();
        let last = rig.both(0, SETTLED, 1_000, 200).await;
        rig.lead = None;
        let other = rig.other.clone().unwrap();
        let (alone, ()) = tokio::join!(rig.next(), async {
            let next = frame(SETTLED, 2, |_| 200);
            other.send(Ok(next)).unwrap();
        });
        assert!(all(&alone, 200));
        assert_eq!(alone.start_sample, last.next_start_sample());
        assert_eq!(rig.controls[0].ended(), Some(None));

        // Then the other one too, and the mix is over with its error.
        let lost = AudioSourceError::DeviceDisconnected("unplugged".into());
        rig.other.take().unwrap().send(Err(lost)).unwrap();
        let end = rig.mix.next_frame().await;
        assert!(matches!(end, Err(AudioSourceError::DeviceDisconnected(_))));
    }

    #[tokio::test]
    async fn a_gap_in_the_lead_stays_a_gap() {
        let mut rig = rig();
        rig.both(0, 4, 1_000, 200).await;
        rig.send_lead(6, 1_000);
        assert_eq!(rig.next().await.start_sample, 6 * FRAME as u64);
    }

    #[tokio::test]
    async fn a_loud_sum_is_turned_down_and_not_cut_off() {
        let mut rig = rig();
        // Two tones at the loudest: their sum has twice the range.
        let tone = |hz: f64| {
            move |i: u64| {
                let angle = i as f64 * hz * std::f64::consts::TAU / f64::from(RATE);
                (angle.sin() * 32_000.0) as i16
            }
        };
        let mut last = None;
        for i in 0..20 {
            let (a, b) = (frame(i, 1, tone(300.0)), frame(i, 2, tone(500.0)));
            rig.other.as_ref().unwrap().send(Ok(b)).unwrap();
            rig.lead.as_ref().unwrap().send(Ok(a)).unwrap();
            last = Some(rig.next().await);
        }
        let last = last.unwrap();
        let loudest = last.samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((30_000..=32_767).contains(&loudest), "{loudest}");
        // A cut-off peak would be many samples in a row at the limit.
        let left: Vec<i16> = last.samples.iter().step_by(2).copied().collect();
        assert!(!left.windows(4).any(|w| w.iter().all(|s| s.unsigned_abs() >= 32_766)));
    }

    /// One source has a clock that is 0.1% fast. Without a correction the buffer would run over or
    /// dry within a few minutes, with an audible jump each time.
    #[test]
    fn different_clocks_do_not_lead_to_jumps() {
        for clock in [1.001, 0.999] {
            let mut buffer = DriftBuffer::new(RATE);
            let (mut sent, mut due) = (0u64, 0.0);
            // The value rises by one per sample, so every jump and every pause shows. It starts
            // again before it gets too large for an exact `f32`; that place is not checked.
            let value = |i: u64| [(i % 65_536) as f32; 2];
            let checked = 8.0..65_528.0;
            let mut heard: Option<f32> = None;
            for frame in 0..50 * 60 * 5 {
                due += FRAME as f64 * clock;
                while (sent + FRAME as u64) as f64 <= due {
                    buffer.push((sent..sent + FRAME as u64).map(value));
                    sent += FRAME as u64;
                }
                let mut out = [[f32::NAN; 2]; FRAME];
                buffer.read(&mut out);
                if frame < 10 {
                    continue; // still filling
                }
                for [left, _] in out {
                    assert!(!left.is_nan(), "{clock}: a pause in frame {frame}");
                    if let Some(before) = heard {
                        let step = left - before;
                        assert!(
                            !checked.contains(&left)
                                || !checked.contains(&before)
                                || (0.9..1.1).contains(&step),
                            "{clock}: {step} in frame {frame}"
                        );
                    }
                    heard = Some(left);
                }
            }
            let fill = buffer.samples.len() as f64 / f64::from(RATE);
            assert!((0.005..0.12).contains(&fill), "{clock}: {fill}");
        }
    }
}
