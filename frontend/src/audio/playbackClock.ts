/**
 * Audio output presentation clock estimator (`docs/sprint25/AUDIO-CONTRACT.md` §17).
 *
 * Uses `AudioContext.getOutputTimestamp()` as primary source — never double-counting
 * `baseLatency`, `outputLatency`, or worklet ring fill because `contextTime` already
 * accounts for hardware output delay. Falls back to bounded `currentTime - clamp(latency, 0, 200ms)`
 * when `getOutputTimestamp()` is unsupported or returns `contextTime === 0`, and marks
 * `clockSource = 'unavailable'` when no monotonic output timing exists.
 */

import type { PresentationAnchor } from './workletProcessor';

export type AudioClockSource = 'output_timestamp' | 'fallback_estimated' | 'unavailable';

export const MAX_FALLBACK_LATENCY_SEC = 0.2; // 200 ms upper bound on fallback latency subtraction

export interface AudioContextClockLike {
  readonly state: AudioContextState;
  readonly sampleRate: number;
  readonly currentTime: number;
  readonly baseLatency?: number;
  readonly outputLatency?: number;
  getOutputTimestamp?: () => { contextTime?: number; performanceTime?: number };
}

export interface AudioClockReading {
  /** Estimated audible media position in microseconds on the source audio timeline, or null. */
  audibleMediaUs: number | null;
  clockSource: AudioClockSource;
}

/**
 * Computes the current audible position on the source audio timeline (in µs) from the
 * worklet's presentation-boundary anchor and the `AudioContext`'s output timing.
 */
export function estimateAudibleAudioUs(
  ctx: AudioContextClockLike | null,
  anchor: PresentationAnchor | null
): AudioClockReading {
  if (!ctx || ctx.state !== 'running' || !anchor || !anchor.playing) {
    return { audibleMediaUs: null, clockSource: 'unavailable' };
  }
  if (anchor.outputSampleRate <= 0 || anchor.sourceSampleRate <= 0) {
    return { audibleMediaUs: null, clockSource: 'unavailable' };
  }

  let outputContextTimeSec: number | null = null;
  let clockSource: AudioClockSource = 'unavailable';

  // Primary: Web Audio `getOutputTimestamp()` (hardware presentation instant; do NOT subtract latency again)
  if (typeof ctx.getOutputTimestamp === 'function') {
    try {
      const ts = ctx.getOutputTimestamp();
      if (
        ts &&
        typeof ts.contextTime === 'number' &&
        Number.isFinite(ts.contextTime) &&
        ts.contextTime > 0
      ) {
        outputContextTimeSec = ts.contextTime;
        clockSource = 'output_timestamp';
      }
    } catch {
      // Fall through to bounded fallback
    }
  }

  // Bounded fallback: currentTime minus clamped output/base latency
  if (outputContextTimeSec === null) {
    if (typeof ctx.currentTime === 'number' && Number.isFinite(ctx.currentTime) && ctx.currentTime > 0) {
      const rawLatency =
        (typeof ctx.baseLatency === 'number' && Number.isFinite(ctx.baseLatency) ? ctx.baseLatency : 0) +
        (typeof ctx.outputLatency === 'number' && Number.isFinite(ctx.outputLatency) ? ctx.outputLatency : 0);
      const boundedLatency = Math.max(0, Math.min(MAX_FALLBACK_LATENCY_SEC, rawLatency));
      outputContextTimeSec = Math.max(0, ctx.currentTime - boundedLatency);
      clockSource = 'fallback_estimated';
    } else {
      return { audibleMediaUs: null, clockSource: 'unavailable' };
    }
  }

  // Anchor context time = anchorContextFrame / outputSampleRate
  const anchorContextTimeSec = anchor.contextFrameIndex / anchor.outputSampleRate;
  const deltaOutputSec = outputContextTimeSec - anchorContextTimeSec;
  const anchorSourceUs = (anchor.sourceSamplePos * 1_000_000) / anchor.sourceSampleRate;
  const audibleMediaUs = Math.max(0, anchorSourceUs + deltaOutputSec * 1_000_000);

  return { audibleMediaUs, clockSource };
}
