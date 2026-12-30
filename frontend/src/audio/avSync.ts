/**
 * Honest 3-mode Browser A/V Synchroniser (`docs/sprint25/AUDIO-CONTRACT.md` §18).
 *
 * Modes:
 * - `audio_master`: ONLY when `0x02` `AudioConfig` provides an explicit publisher alignment
 *   pair (`hasAvAlignment === true`), audio is actively playing, and the browser output clock
 *   is valid (`clockSource !== 'unavailable'`).
 *   - Alignment target: `±30 ms`
 *   - Hold early video in single latest-frame slot up to `150 ms`
 *   - Drop late video `> 45 ms` behind audio
 *   - Bounded device-clock drift resampling ratio within `±0.25%` (`[0.9975, 1.0025]`)
 *   - Request rebuffer/re-anchor if absolute error exceeds `150 ms`
 *   - If the sound stays out of reach of the picture, say how much later (or earlier) to play it
 * - `unaligned`: When `hasAvAlignment === false`. Audio plays on its own sample clock; video
 *   renders immediately via `LatestFrameSlot`; `skewMs` is honestly `null`.
 * - `video_only`: When audio is muted, suspended, unsupported, or clock unavailable.
 */

import { clampDriftRatio } from './resampler';
import { computeAlignedVideoOffsetUs } from './wire';
import type { AudioClockSource } from './playbackClock';

export type AvSyncMode = 'audio_master' | 'unaligned' | 'video_only';

export interface AvSyncPolicy {
  /** Target alignment deadband in µs (default 30 ms). */
  targetBandUs: number;
  /** Maximum hold duration for an early video frame in µs (default 150 ms). */
  maxEarlyHoldUs: number;
  /** Drop video frames more than this many µs behind audio (default 45 ms). */
  maxLateDropUs: number;
  /** Error threshold beyond which drift slewing gives way to rebuffer/re-anchor (default 150 ms). */
  rebufferThresholdUs: number;
  /** Proportional gain converting smoothed skew (µs) into resampling ratio offset. */
  driftProportionalGain: number;
}

export const DEFAULT_AV_SYNC_POLICY: AvSyncPolicy = {
  targetBandUs: 30_000,
  maxEarlyHoldUs: 150_000,
  maxLateDropUs: 45_000,
  rebufferThresholdUs: 150_000,
  driftProportionalGain: 1e-8, // 100 ms skew -> 0.001 (0.1%) slew, clamped to ±0.25%
};

/** Frames in a row that must be out of reach before the sound is moved: 1-2 s of usual video. */
const CORRECTION_FRAMES = 30;
/** Late frames may be skipped for at most this much video, so the picture never freezes. */
const MAX_SKIPPED_VIDEO_MS = 100;

export interface AvAlignmentConfig {
  epoch: number;
  hasAvAlignment: boolean;
  sampleRate: number;
  alignAudioStartSample: bigint;
  alignVideoTimestampMs: bigint;
}

export type VideoPresentationAction =
  | { action: 'present'; skewMs: number | null }
  | { action: 'hold'; holdMs: number; skewMs: number }
  | { action: 'drop_late'; skewMs: number };

export interface AvSyncSnapshot {
  syncMode: AvSyncMode;
  avSkewMs: number | null;
  resamplerRatio: number;
  videoHeld: number;
  videoDroppedLate: number;
  reanchorRecommended: boolean;
  /** Play the sound this much later (negative: earlier) to be in time with the picture. */
  audioDelayChangeMs: number | null;
}

export class AvSynchronizer {
  private readonly policy: AvSyncPolicy;
  private epoch: number | null = null;
  private hasAlignment = false;
  private videoOffsetUs = 0;

  private audioActive = false;
  private clockSource: AudioClockSource = 'unavailable';
  private lastAudibleAudioUs: number | null = null;

  private smoothedSkewUs = 0;
  private lastSkewMs: number | null = null;
  private resamplerRatio = 1.0;
  private videoHeld = 0;
  private videoDroppedLate = 0;
  private reanchorRecommended = false;
  private lastShownVideoMs: number | null = null;
  /** Frames in a row with the picture late (positive) or too early to hold (negative). */
  private outOfReach = 0;
  /** The skew closest to zero during those frames. */
  private outOfReachUs = 0;

  constructor(policy: Partial<AvSyncPolicy> = {}) {
    this.policy = { ...DEFAULT_AV_SYNC_POLICY, ...policy };
  }

  /** Applies a new `0x02` `AudioConfig` alignment descriptor (re-anchoring on epoch change). */
  configure(cfg: AvAlignmentConfig): void {
    this.epoch = cfg.epoch;
    this.hasAlignment = cfg.hasAvAlignment;
    this.videoOffsetUs = cfg.hasAvAlignment
      ? Number(
          computeAlignedVideoOffsetUs(
            cfg.alignAudioStartSample,
            cfg.sampleRate,
            cfg.alignVideoTimestampMs
          )
        )
      : 0;
    this.lastShownVideoMs = null;
    this.onDiscontinuity();
  }

  /** Updates the current audio playout clock state (called periodically or per audio quantum). */
  updateAudioClock(params: {
    active: boolean;
    clockSource: AudioClockSource;
    audibleMediaUs: number | null;
  }): void {
    this.audioActive = params.active;
    this.clockSource = params.clockSource;
    this.lastAudibleAudioUs = params.audibleMediaUs;
    if (!params.active || params.clockSource === 'unavailable' || params.audibleMediaUs === null) {
      this.lastSkewMs = null;
      this.resamplerRatio = 1.0;
      this.reanchorRecommended = false;
      this.outOfReach = 0;
    }
  }

  /** Resets drift/skew state on audio rebuffer or discontinuity while preserving alignment config. */
  onDiscontinuity(): void {
    this.smoothedSkewUs = 0;
    this.lastSkewMs = null;
    this.resamplerRatio = 1.0;
    this.reanchorRecommended = false;
    this.outOfReach = 0;
  }

  /** Returns the current honest sync mode. */
  getSyncMode(): AvSyncMode {
    if (!this.audioActive || this.clockSource === 'unavailable' || this.lastAudibleAudioUs === null) {
      return 'video_only';
    }
    return this.hasAlignment ? 'audio_master' : 'unaligned';
  }

  /**
   * Decides whether a decoded video frame (`videoTimestampMs`, `videoEpoch`) should be
   * presented now, held in the 1-frame slot, or dropped as too late.
   */
  evaluateVideoFrame(videoTimestampMs: number, videoEpoch: number): VideoPresentationAction {
    const mode = this.getSyncMode();
    if (mode !== 'audio_master' || this.epoch === null || videoEpoch !== this.epoch) {
      this.lastSkewMs = null;
      this.resamplerRatio = 1.0;
      return { action: 'present', skewMs: null };
    }

    const audioUs = this.lastAudibleAudioUs!;
    const videoMediaUs = videoTimestampMs * 1000 + this.videoOffsetUs;
    // skew = audio - video (positive => audio ahead / video late; negative => video early)
    const skewUs = audioUs - videoMediaUs;
    const skewMs = skewUs / 1000;
    this.lastSkewMs = skewMs;

    // Exponentially smoothed skew for sustained device-clock drift correction
    this.smoothedSkewUs = this.smoothedSkewUs * 0.85 + skewUs * 0.15;

    if (Math.abs(this.smoothedSkewUs) > this.policy.rebufferThresholdUs) {
      this.reanchorRecommended = true;
      this.resamplerRatio = 1.0;
    } else if (Math.abs(this.smoothedSkewUs) > this.policy.targetBandUs) {
      this.reanchorRecommended = false;
      // If audio is ahead (skew > 0), slightly slow audio consumption (< 1.0) or vice versa
      const delta = -this.smoothedSkewUs * this.policy.driftProportionalGain;
      this.resamplerRatio = clampDriftRatio(1.0 + delta);
    } else {
      this.reanchorRecommended = false;
      this.resamplerRatio = 1.0;
    }

    this.trackReach(skewUs);

    // Video late by > 45 ms -> drop in favour of current frames
    if (
      skewUs > this.policy.maxLateDropUs &&
      this.lastShownVideoMs !== null &&
      videoTimestampMs - this.lastShownVideoMs < MAX_SKIPPED_VIDEO_MS
    ) {
      this.videoDroppedLate++;
      return { action: 'drop_late', skewMs };
    }

    this.lastShownVideoMs = videoTimestampMs;

    // Video early by > 30 ms -> hold in single-frame slot (capped at 150 ms)
    if (skewUs < -this.policy.targetBandUs) {
      const earlyUs = -skewUs;
      const holdMs = Math.min(earlyUs, this.policy.maxEarlyHoldUs) / 1000;
      this.videoHeld++;
      return { action: 'hold', holdMs, skewMs };
    }

    return { action: 'present', skewMs };
  }

  private trackReach(skewUs: number): void {
    const side = skewUs > this.policy.maxLateDropUs ? 1 : skewUs < -this.policy.maxEarlyHoldUs ? -1 : 0;
    if (side === 0 || Math.sign(this.outOfReach) !== side) {
      this.outOfReach = side;
      this.outOfReachUs = skewUs;
      return;
    }
    this.outOfReach += side;
    if (Math.abs(skewUs) < Math.abs(this.outOfReachUs)) this.outOfReachUs = skewUs;
  }

  snapshot(): AvSyncSnapshot {
    return {
      syncMode: this.getSyncMode(),
      avSkewMs: this.lastSkewMs,
      resamplerRatio: this.resamplerRatio,
      videoHeld: this.videoHeld,
      videoDroppedLate: this.videoDroppedLate,
      reanchorRecommended: this.reanchorRecommended,
      audioDelayChangeMs:
        Math.abs(this.outOfReach) >= CORRECTION_FRAMES ? this.outOfReachUs / 1000 : null,
    };
  }
}
