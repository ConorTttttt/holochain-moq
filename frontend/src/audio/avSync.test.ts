import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { AvSynchronizer } from './avSync';
import { estimateAudibleAudioUs, MAX_FALLBACK_LATENCY_SEC } from './playbackClock';
import { MAX_DRIFT_RATIO, MIN_DRIFT_RATIO, PlanarPcmResampler } from './resampler';
import { PcmPlayoutRing } from './workletProcessor';

function makeBlock(startSample: number, spc: number, channels = 2, value = 0.5) {
  return {
    sourceStartSample: startSample,
    sourceSamplesPerChannel: spc,
    channels: Array.from({ length: channels }, () => new Float32Array(spc).fill(value)),
  };
}

describe('PlanarPcmResampler: rate conversion & bounded drift', () => {
  it('converts 48 kHz -> 44.1 kHz and 48 kHz -> 96 kHz with exact continuous phase', () => {
    const down = new PlanarPcmResampler(48000, 44100, 2);
    let totalDown = 0;
    for (let i = 0; i < 50; i++) {
      // 50 * 20 ms = 1.000 s of 48 kHz input -> ~44100 output samples
      const out = down.process([new Float32Array(960).fill(0.5), new Float32Array(960).fill(-0.5)]);
      totalDown += out[0].length;
    }
    assert.ok(Math.abs(totalDown - 44100) <= 2, `expected ~44100 samples, got ${totalDown}`);

    const up = new PlanarPcmResampler(48000, 96000, 1);
    let totalUp = 0;
    for (let i = 0; i < 50; i++) {
      const out = up.process([new Float32Array(960).fill(0.25)]);
      totalUp += out[0].length;
    }
    assert.ok(Math.abs(totalUp - 96000) <= 2, `expected ~96000 samples, got ${totalUp}`);
  });

  it('clamps drift ratio strictly within ±0.25%', () => {
    const r = new PlanarPcmResampler(48000, 48000, 1);
    assert.equal(r.setDriftRatio(1.05), MAX_DRIFT_RATIO);
    assert.equal(r.setDriftRatio(0.95), MIN_DRIFT_RATIO);
    assert.equal(r.setDriftRatio(1.001), 1.001);
  });
});

describe('PcmPlayoutRing: prebuffer, 160 ms cap, gaps, underrun, and stale blocks', () => {
  it('prebuffers 50 ms before emitting audible samples and enforces 160 ms overflow cap', () => {
    const ring = new PcmPlayoutRing({
      outputSampleRate: 48000,
      sourceSampleRate: 48000,
      channels: 2,
      prebufferMs: 50,
      maxBufferMs: 160,
    });
    const out = [new Float32Array(128), new Float32Array(128)];

    // 40 ms buffered (2 x 20 ms) -> still prebuffering, outputs silence
    ring.enqueue(makeBlock(0, 960));
    ring.enqueue(makeBlock(960, 960));
    ring.renderQuantum(out, 0);
    assert.equal(ring.getStats().playing, false);
    assert.equal(out[0][0], 0);

    // 60 ms buffered (3 x 20 ms) -> enters playing and emits audible PCM
    ring.enqueue(makeBlock(1920, 960));
    const { anchor } = ring.renderQuantum(out, 128);
    assert.equal(ring.getStats().playing, true);
    assert.equal(out[0][0], 0.5);
    assert.ok(anchor && anchor.contextFrameIndex === 128 && anchor.sourceSamplePos === 0);

    // Enqueue 10 more 20 ms blocks (200 ms burst) -> overflow drops oldest to stay <= 160 ms
    for (let i = 3; i < 13; i++) {
      ring.enqueue(makeBlock(i * 960, 960));
    }
    const stats = ring.getStats();
    assert.ok(stats.bufferFillMs <= 160, `bufferFillMs=${stats.bufferFillMs} exceeded 160 ms`);
    assert.ok(stats.overflowDroppedFrames > 0);
  });

  it('fills short gaps (<= 100 ms) with silence, rebuffers on large gaps (> 100 ms), and drops stale blocks', () => {
    const ring = new PcmPlayoutRing({
      outputSampleRate: 48000,
      sourceSampleRate: 48000,
      channels: 1,
    });

    ring.enqueue(makeBlock(0, 960, 1));
    // 40 ms gap (2 missing frames) -> silence inserted, no rebuffer
    const rShort = ring.enqueue(makeBlock(2880, 960, 1));
    assert.equal(rShort.accepted, true);
    assert.equal(rShort.triggeredRebuffer, false);
    assert.equal(ring.getStats().rebufferCount, 0);
    assert.ok(ring.getStats().silenceMs >= 39 && ring.getStats().silenceMs <= 41);

    // Overlapping/stale block behind tail -> rejected
    const rStale = ring.enqueue(makeBlock(1920, 960, 1));
    assert.equal(rStale.accepted, false);
    assert.equal(rStale.droppedStale, true);
    assert.equal(ring.getStats().staleBlocksDropped, 1);

    // 200 ms gap (> 100 ms) -> flush & rebuffer near live
    const rLarge = ring.enqueue(makeBlock(3840 + 9600, 960, 1));
    assert.equal(rLarge.accepted, true);
    assert.equal(rLarge.triggeredRebuffer, true);
    assert.equal(ring.getStats().rebufferCount, 1);
    assert.equal(ring.getStats().playing, false);
  });
});

describe('estimateAudibleAudioUs: primary outputTimestamp without double-counting & bounded fallback', () => {
  it('uses getOutputTimestamp().contextTime directly without subtracting latency twice', () => {
    const anchor = {
      sourceSamplePos: 48000, // 1.000 s
      contextFrameIndex: 48000, // 1.000 s on context
      sourceSampleRate: 48000,
      outputSampleRate: 48000,
      bufferFillMs: 50,
      playing: true,
    };
    const reading = estimateAudibleAudioUs(
      {
        state: 'running',
        sampleRate: 48000,
        currentTime: 1.08,
        baseLatency: 0.02,
        outputLatency: 0.04,
        getOutputTimestamp: () => ({ contextTime: 1.02, performanceTime: 500 }),
      },
      anchor
    );
    assert.equal(reading.clockSource, 'output_timestamp');
    // 1_000_000 + (1.02 - 1.00) * 1_000_000 = 1_020_000 us (no latency double subtraction)
    assert.ok(Math.abs((reading.audibleMediaUs ?? 0) - 1_020_000) < 1);
  });

  it('bounds fallback latency subtraction at 200 ms and returns unavailable when suspended', () => {
    const anchor = {
      sourceSamplePos: 48000,
      contextFrameIndex: 48000,
      sourceSampleRate: 48000,
      outputSampleRate: 48000,
      bufferFillMs: 50,
      playing: true,
    };
    const fallback = estimateAudibleAudioUs(
      {
        state: 'running',
        sampleRate: 48000,
        currentTime: 1.5,
        baseLatency: 0.5, // absurdly large -> clamped to MAX_FALLBACK_LATENCY_SEC (0.2s)
        outputLatency: 0.5,
        getOutputTimestamp: () => ({ contextTime: 0, performanceTime: 0 }),
      },
      anchor
    );
    assert.equal(fallback.clockSource, 'fallback_estimated');
    const expectedUs = 1_000_000 + (1.5 - MAX_FALLBACK_LATENCY_SEC - 1.0) * 1_000_000;
    assert.ok(Math.abs((fallback.audibleMediaUs ?? 0) - expectedUs) < 1);

    const suspended = estimateAudibleAudioUs(
      { state: 'suspended', sampleRate: 48000, currentTime: 1.5 },
      anchor
    );
    assert.equal(suspended.clockSource, 'unavailable');
    assert.equal(suspended.audibleMediaUs, null);
  });
});

describe('AvSynchronizer: deterministic simulated-clock A/V sync across drift, jitter, and reconnects', () => {
  it('enforces ±30 ms band, holds early video <= 200 ms, drops late video > 45 ms', () => {
    const sync = new AvSynchronizer();
    // Alignment: audio sample 96000 (2000 ms) == video 1500 ms -> videoOffset = +500 ms
    sync.configure({
      epoch: 1,
      hasAvAlignment: true,
      sampleRate: 48000,
      alignAudioStartSample: 96000n,
      alignVideoTimestampMs: 1500n,
    });
    sync.updateAudioClock({ active: true, clockSource: 'output_timestamp', audibleMediaUs: 2_000_000 });
    assert.equal(sync.getSyncMode(), 'audio_master');

    // In-band (+10 ms): present
    const d1 = sync.evaluateVideoFrame(1490, 1);
    assert.equal(d1.action, 'present');

    // Early by 80 ms (video_media = 2080 ms): hold 80 ms
    const d2 = sync.evaluateVideoFrame(1580, 1);
    assert.equal(d2.action, 'hold');
    if (d2.action === 'hold') assert.equal(d2.holdMs, 80);

    // Very early by 250 ms: hold capped at 200 ms
    const d3 = sync.evaluateVideoFrame(1750, 1);
    assert.equal(d3.action, 'hold');
    if (d3.action === 'hold') assert.equal(d3.holdMs, 200);

    // Late by 60 ms (video_media = 1940 ms): drop_late
    const d4 = sync.evaluateVideoFrame(1440, 1);
    assert.equal(d4.action, 'drop_late');
    assert.equal(sync.snapshot().videoDroppedLate, 1);
  });

  it('applies bounded ±0.25% drift slewing under sustained drift and re-aligns after epoch reconnect', () => {
    const sync = new AvSynchronizer();
    sync.configure({
      epoch: 1,
      hasAvAlignment: true,
      sampleRate: 48000,
      alignAudioStartSample: 0n,
      alignVideoTimestampMs: 0n,
    });

    // Simulate 30 frames where audio runs +40 ms ahead of video (sustained drift)
    for (let i = 0; i < 30; i++) {
      const videoMs = i * 33;
      const audioUs = videoMs * 1000 + 40_000;
      sync.updateAudioClock({ active: true, clockSource: 'output_timestamp', audibleMediaUs: audioUs });
      sync.evaluateVideoFrame(videoMs, 1);
    }
    const snap = sync.snapshot();
    assert.ok(
      snap.resamplerRatio >= MIN_DRIFT_RATIO && snap.resamplerRatio <= MAX_DRIFT_RATIO,
      `ratio ${snap.resamplerRatio} out of ±0.25% bounds`
    );
    assert.ok(snap.resamplerRatio < 1.0, 'expected downward drift correction when audio is ahead');

    // Severe error (> 150 ms) triggers reanchorRecommended
    for (let i = 0; i < 40; i++) {
      sync.updateAudioClock({
        active: true,
        clockSource: 'output_timestamp',
        audibleMediaUs: 5_000_000 + 300_000,
      });
      sync.evaluateVideoFrame(5000, 1);
    }
    assert.equal(sync.snapshot().reanchorRecommended, true);

    // Epoch 2 reconnect re-anchors cleanly
    sync.configure({
      epoch: 2,
      hasAvAlignment: true,
      sampleRate: 48000,
      alignAudioStartSample: 48000n,
      alignVideoTimestampMs: 1000n,
    });
    sync.updateAudioClock({ active: true, clockSource: 'output_timestamp', audibleMediaUs: 1_000_000 });
    const afterReconnect = sync.evaluateVideoFrame(1000, 2);
    assert.equal(afterReconnect.action, 'present');
    assert.equal(sync.snapshot().reanchorRecommended, false);
  });

  /** `frames` pictures at 15 fps, each evaluated while the sound is `skewMs` ahead of it. */
  function run(sync: AvSynchronizer, frames: number, skewMs: number, from = 0) {
    return Array.from({ length: frames }, (_, i) => {
      const videoMs = from + i * 67;
      sync.updateAudioClock({
        active: true,
        clockSource: 'output_timestamp',
        audibleMediaUs: Math.max(0, videoMs + skewMs) * 1000,
      });
      return sync.evaluateVideoFrame(videoMs, 1).action;
    });
  }
  function aligned() {
    const sync = new AvSynchronizer();
    sync.configure({
      epoch: 1,
      hasAvAlignment: true,
      sampleRate: 48000,
      alignAudioStartSample: 0n,
      alignVideoTimestampMs: 0n,
    });
    return sync;
  }

  it('asks to move the sound only when the picture stays out of reach', () => {
    const late = aligned();
    run(late, 20, 120);
    run(late, 1, 0, 2000); // one good frame: it was only a hiccup
    run(late, 20, 120, 3000);
    assert.equal(late.snapshot().audioDelayChangeMs, null);
    run(late, 10, 90, 5000);
    assert.equal(late.snapshot().audioDelayChangeMs, 90, 'the smallest change that was enough');
    late.onDiscontinuity();
    assert.equal(late.snapshot().audioDelayChangeMs, null);

    const early = aligned();
    run(early, 30, -240, 1000);
    assert.equal(early.snapshot().audioDelayChangeMs, -240);

    const holdable = aligned();
    run(holdable, 60, -100, 1000);
    assert.equal(holdable.snapshot().audioDelayChangeMs, null);
  });

  it('never freezes the picture, however late it is', () => {
    const actions = run(aligned(), 40, 500);
    for (let i = 1; i < actions.length; i++) {
      assert.ok(actions[i - 1] === 'present' || actions[i] === 'present', `frames ${i - 1}, ${i}`);
    }
  });

  it('reports honest unaligned mode (avSkewMs === null) when hasAvAlignment is false, and video_only when inactive', () => {
    const sync = new AvSynchronizer();
    sync.configure({
      epoch: 0,
      hasAvAlignment: false,
      sampleRate: 48000,
      alignAudioStartSample: 0n,
      alignVideoTimestampMs: 0n,
    });
    sync.updateAudioClock({ active: true, clockSource: 'output_timestamp', audibleMediaUs: 500_000 });
    assert.equal(sync.getSyncMode(), 'unaligned');
    const decision = sync.evaluateVideoFrame(12345, 0);
    assert.equal(decision.action, 'present');
    assert.equal(decision.skewMs, null);
    assert.equal(sync.snapshot().avSkewMs, null);

    sync.updateAudioClock({ active: false, clockSource: 'unavailable', audibleMediaUs: null });
    assert.equal(sync.getSyncMode(), 'video_only');
  });
});
