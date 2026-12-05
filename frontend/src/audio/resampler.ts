/**
 * Continuous-phase planar Float32 PCM resampler for:
 * 1. Source-to-output sample-rate conversion (e.g. 48 kHz Opus -> 44.1 kHz or 96 kHz AudioContext).
 * 2. Bounded device-clock drift correction (`±0.25%`, ratio clamped to `[0.9975, 1.0025]`).
 *
 * Uses linear interpolation with exact fractional phase continuity across consecutive blocks
 * so block boundaries never click or lose sub-sample phase.
 */

export const MIN_DRIFT_RATIO = 0.9975; // -0.25%
export const MAX_DRIFT_RATIO = 1.0025; // +0.25%

export function clampDriftRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return 1.0;
  return Math.max(MIN_DRIFT_RATIO, Math.min(MAX_DRIFT_RATIO, ratio));
}

export class PlanarPcmResampler {
  private readonly channels: number;
  private sourceRate: number;
  private outputRate: number;
  private driftRatio = 1.0;
  /** Fractional input sample index relative to the start of the next block. */
  private phase = 0;
  /** Last sample of the previous input block per channel (for phase < 0 interpolation). */
  private prevSamples: Float32Array;
  private hasPrev = false;

  constructor(sourceRate: number, outputRate: number, channels: number) {
    if (sourceRate <= 0 || outputRate <= 0 || channels < 1) {
      throw new RangeError(
        `Invalid resampler config: sourceRate=${sourceRate}, outputRate=${outputRate}, channels=${channels}`
      );
    }
    this.sourceRate = sourceRate;
    this.outputRate = outputRate;
    this.channels = channels;
    this.prevSamples = new Float32Array(channels);
  }

  /** Sets bounded clock-drift correction ratio (clamped to `[0.9975, 1.0025]`). */
  setDriftRatio(ratio: number): number {
    this.driftRatio = clampDriftRatio(ratio);
    return this.driftRatio;
  }

  getDriftRatio(): number {
    return this.driftRatio;
  }

  /** Effective step in input samples per output sample. */
  effectiveStep(): number {
    return (this.sourceRate / this.outputRate) * this.driftRatio;
  }

  reset(): void {
    this.phase = 0;
    this.prevSamples.fill(0);
    this.hasPrev = false;
  }

  /**
   * Resamples one planar input block (`channels` arrays of equal length `inFrames`).
   * Fast-paths zero-copy passthrough when `sourceRate === outputRate` and `driftRatio === 1.0`
   * and `phase === 0`.
   */
  process(inputChannels: Float32Array[]): Float32Array[] {
    if (inputChannels.length !== this.channels) {
      throw new RangeError(
        `Expected ${this.channels} planar channels, got ${inputChannels.length}`
      );
    }
    const inFrames = inputChannels[0]?.length ?? 0;
    if (inFrames === 0) {
      return Array.from({ length: this.channels }, () => new Float32Array(0));
    }

    const step = this.effectiveStep();
    if (step === 1.0 && this.phase === 0) {
      for (let c = 0; c < this.channels; c++) {
        this.prevSamples[c] = inputChannels[c][inFrames - 1];
      }
      this.hasPrev = true;
      return inputChannels.map((ch) => new Float32Array(ch));
    }

    // Count exact output frames producible with current phase < inFrames
    const outFrames = Math.max(0, Math.ceil((inFrames - this.phase) / step));
    const outputChannels = Array.from(
      { length: this.channels },
      () => new Float32Array(outFrames)
    );

    let pos = this.phase;
    for (let i = 0; i < outFrames; i++) {
      const idx0 = Math.floor(pos);
      const frac = pos - idx0;
      const idx1 = idx0 + 1;

      for (let c = 0; c < this.channels; c++) {
        const src = inputChannels[c];
        const s0 =
          idx0 < 0
            ? this.hasPrev
              ? this.prevSamples[c]
              : src[0]
            : src[Math.min(idx0, inFrames - 1)];
        const s1 =
          idx1 < 0
            ? this.hasPrev
              ? this.prevSamples[c]
              : src[0]
            : src[Math.min(idx1, inFrames - 1)];
        outputChannels[c][i] = s0 + (s1 - s0) * frac;
      }

      pos += step;
    }

    for (let c = 0; c < this.channels; c++) {
      this.prevSamples[c] = inputChannels[c][inFrames - 1];
    }
    this.hasPrev = true;
    // Advance phase relative to next block's index 0
    this.phase = pos - inFrames;

    return outputChannels;
  }
}
