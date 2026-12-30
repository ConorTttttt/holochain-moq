/**
 * Bounded AudioWorklet PCM playout engine (`docs/sprint25/AUDIO-CONTRACT.md` §§15–17).
 *
 * Split into:
 * 1. `PcmPlayoutRing`: Pure, deterministic TypeScript class (tested directly in Node with
 *    128-frame render quanta — no browser required).
 * 2. `WORKLET_PROCESSOR_NAME` + `createWorkletModuleUrl()`: Self-contained AudioWorklet
 *    module script wrapping the exact same ring/credit/anchoring logic for real browsers
 *    without requiring `SharedArrayBuffer` or COOP/COEP headers.
 */

export const WORKLET_PROCESSOR_NAME = 'holochain-moq-opus-playout';

export const DEFAULT_PREBUFFER_MS = 50; // 40–60 ms target
export const DEFAULT_MAX_BUFFER_MS = 160; // 160 ms hard cap
/** The sound can be played this much later than it arrives, to wait for the picture. */
export const MAX_PREBUFFER_MS = 400;
export const SHORT_GAP_MAX_MS = 100; // <= 100 ms -> silence fill
export const PROLONGED_UNDERRUN_MS = 120; // > 120 ms -> flush & rebuffer near live
export const DEFAULT_WORKLET_CREDITS = 8; // <= 160 ms in-flight across MessagePort

/** The most PCM to buffer for a prebuffer: always the same margin above it. */
export function maxBufferMsFor(prebufferMs: number): number {
  return prebufferMs + DEFAULT_MAX_BUFFER_MS - DEFAULT_PREBUFFER_MS;
}

/** How many blocks may be in the worklet at once. */
export function workletCreditsFor(prebufferMs: number, blockMs: number): number {
  return Math.max(DEFAULT_WORKLET_CREDITS, Math.ceil(maxBufferMsFor(prebufferMs) / blockMs));
}

export interface PlayoutRingConfig {
  outputSampleRate: number;
  sourceSampleRate: number;
  channels: number;
  prebufferMs?: number;
  maxBufferMs?: number;
  shortGapMaxMs?: number;
  prolongedUnderrunMs?: number;
}

export interface PlayoutBlock {
  /** Authoritative source sample position (in `sourceSampleRate` units) of block start. */
  sourceStartSample: number;
  /** Number of source samples per channel represented by this block. */
  sourceSamplesPerChannel: number;
  /** Planar Float32 PCM already resampled to `outputSampleRate` (`channels` arrays). */
  channels: Float32Array[];
}

export interface PresentationAnchor {
  /** Authoritative source sample position at `contextFrameIndex`. */
  sourceSamplePos: number;
  /** Output AudioContext frame index at the exact render quantum boundary. */
  contextFrameIndex: number;
  /** Source sample rate (Hz) for converting `sourceSamplePos` to µs. */
  sourceSampleRate: number;
  /** Output sample rate (Hz) for converting `contextFrameIndex` to seconds. */
  outputSampleRate: number;
  /** Current buffered PCM duration in ms inside the worklet ring. */
  bufferFillMs: number;
  /** Whether the ring is currently playing audible samples (false while prebuffering). */
  playing: boolean;
}

export interface PlayoutRingStats {
  bufferedFrames: number;
  bufferFillMs: number;
  playing: boolean;
  underrunCount: number;
  rebufferCount: number;
  silenceFrames: number;
  silenceMs: number;
  overflowDroppedFrames: number;
  staleBlocksDropped: number;
  blocksConsumed: number;
}

interface QueuedSegment {
  sourceStartSample: number;
  sourceSamplesPerChannel: number;
  channels: Float32Array[];
  readOffset: number;
}

/**
 * Pure bounded PCM playout ring implementing exact contract rules:
 * - Prebuffer 40–60 ms (default 50 ms) before audible playout starts
 * - Hard 160 ms maximum buffered PCM (drop-oldest on overflow)
 * - Both move together when the sound has to wait for the picture (`setPrebuffer`)
 * - Stale/overlapping block discard (`blockEnd <= playoutCursor`)
 * - Short gap / underrun (`<= 100 ms`) filled with zero silence
 * - Large gap (`> 100 ms`) or prolonged underrun (`> 120 ms`) triggers flush + rebuffer
 * - Tracks exact `(sourceSamplePos, contextFrameIndex)` at the render quantum boundary
 */
export class PcmPlayoutRing {
  private readonly outputSampleRate: number;
  private readonly sourceSampleRate: number;
  private readonly channels: number;
  private prebufferFrames: number;
  private maxBufferFrames: number;
  private readonly shortGapMaxSourceSamples: number;
  private readonly prolongedUnderrunOutputFrames: number;

  private segments: QueuedSegment[] = [];
  private bufferedFrames = 0;
  private playing = false;
  /** Authoritative source sample cursor of the next sample to emit (null before first block). */
  private playoutSourceSample: number | null = null;
  /** Highest source end sample currently enqueued in `segments`. */
  private tailSourceSample: number | null = null;
  private consecutiveUnderrunFrames = 0;
  private lastAnchor: PresentationAnchor | null = null;

  private underrunCount = 0;
  private rebufferCount = 0;
  private silenceFrames = 0;
  private overflowDroppedFrames = 0;
  private staleBlocksDropped = 0;
  private blocksConsumed = 0;

  constructor(config: PlayoutRingConfig) {
    this.outputSampleRate = config.outputSampleRate;
    this.sourceSampleRate = config.sourceSampleRate;
    this.channels = config.channels;
    const prebufferMs = config.prebufferMs ?? DEFAULT_PREBUFFER_MS;
    const maxBufferMs = config.maxBufferMs ?? DEFAULT_MAX_BUFFER_MS;
    const shortGapMaxMs = config.shortGapMaxMs ?? SHORT_GAP_MAX_MS;
    const prolongedUnderrunMs = config.prolongedUnderrunMs ?? PROLONGED_UNDERRUN_MS;

    this.prebufferFrames = Math.max(128, Math.round((prebufferMs / 1000) * this.outputSampleRate));
    this.maxBufferFrames = Math.max(
      this.prebufferFrames,
      Math.round((maxBufferMs / 1000) * this.outputSampleRate)
    );
    this.shortGapMaxSourceSamples = Math.round((shortGapMaxMs / 1000) * this.sourceSampleRate);
    this.prolongedUnderrunOutputFrames = Math.round(
      (prolongedUnderrunMs / 1000) * this.outputSampleRate
    );
  }

  flush(): void {
    this.segments = [];
    this.bufferedFrames = 0;
    this.playing = false;
    this.playoutSourceSample = null;
    this.tailSourceSample = null;
    this.consecutiveUnderrunFrames = 0;
    this.lastAnchor = null;
  }

  /**
   * Play the sound later or earlier: pause until this much is buffered, or skip the oldest audio
   * down to it. Nothing else is lost.
   */
  setPrebuffer(prebufferMs: number): void {
    this.prebufferFrames = Math.round((prebufferMs / 1000) * this.outputSampleRate);
    this.maxBufferFrames = Math.round((maxBufferMsFor(prebufferMs) / 1000) * this.outputSampleRate);
    this.consecutiveUnderrunFrames = 0;
    if (this.bufferedFrames < this.prebufferFrames) {
      this.playing = false;
      this.lastAnchor = null;
    } else {
      this.trimToPrebuffer();
    }
  }

  /**
   * Enqueues one decoded+resampled PCM block.
   * Returns `{ accepted, droppedStale, triggeredRebuffer, overflowDroppedFrames }`.
   */
  enqueue(block: PlayoutBlock): {
    accepted: boolean;
    droppedStale: boolean;
    triggeredRebuffer: boolean;
    overflowDroppedFrames: number;
  } {
    const frameLen = block.channels[0]?.length ?? 0;
    if (frameLen === 0 || block.channels.length !== this.channels) {
      return {
        accepted: false,
        droppedStale: false,
        triggeredRebuffer: false,
        overflowDroppedFrames: 0,
      };
    }

    const blockEndSource = block.sourceStartSample + block.sourceSamplesPerChannel;

    // Discard overlapping or stale blocks whose end is at or behind the current playout cursor.
    if (this.playoutSourceSample !== null && blockEndSource <= this.playoutSourceSample) {
      this.staleBlocksDropped++;
      return {
        accepted: false,
        droppedStale: true,
        triggeredRebuffer: false,
        overflowDroppedFrames: 0,
      };
    }

    let triggeredRebuffer = false;

    // Detect gaps relative to the tail of queued audio
    if (this.tailSourceSample !== null) {
      const gapSource = block.sourceStartSample - this.tailSourceSample;
      if (gapSource < 0) {
        // Overlapping with already-queued tail: drop stale/duplicate block
        this.staleBlocksDropped++;
        return {
          accepted: false,
          droppedStale: true,
          triggeredRebuffer: false,
          overflowDroppedFrames: 0,
        };
      }
      if (gapSource > this.shortGapMaxSourceSamples) {
        // Large gap (> 100 ms): flush stale audio and rebuffer near live
        this.segments = [];
        this.bufferedFrames = 0;
        this.playing = false;
        this.playoutSourceSample = block.sourceStartSample;
        this.tailSourceSample = null;
        this.consecutiveUnderrunFrames = 0;
        this.rebufferCount++;
        triggeredRebuffer = true;
      } else if (gapSource > 0) {
        // Short gap (<= 100 ms): insert silence frames to keep timeline contiguous
        const gapOutFrames = Math.round((gapSource / this.sourceSampleRate) * this.outputSampleRate);
        if (gapOutFrames > 0) {
          const silenceChannels = Array.from(
            { length: this.channels },
            () => new Float32Array(gapOutFrames)
          );
          this.segments.push({
            sourceStartSample: this.tailSourceSample,
            sourceSamplesPerChannel: gapSource,
            channels: silenceChannels,
            readOffset: 0,
          });
          this.bufferedFrames += gapOutFrames;
          this.silenceFrames += gapOutFrames;
        }
      }
    }

    if (this.playoutSourceSample === null) {
      this.playoutSourceSample = block.sourceStartSample;
    }

    this.segments.push({
      sourceStartSample: block.sourceStartSample,
      sourceSamplesPerChannel: block.sourceSamplesPerChannel,
      channels: block.channels,
      readOffset: 0,
    });
    this.bufferedFrames += frameLen;
    this.tailSourceSample = blockEndSource;

    // Enforce hard 160 ms max PCM buffer (drop oldest samples on overflow)
    let droppedNow = 0;
    if (this.bufferedFrames > this.maxBufferFrames) {
      droppedNow = this.trimToPrebuffer();
    }

    if (!this.playing && this.bufferedFrames >= this.prebufferFrames) {
      this.playing = true;
      this.consecutiveUnderrunFrames = 0;
    }

    return {
      accepted: true,
      droppedStale: false,
      triggeredRebuffer,
      overflowDroppedFrames: droppedNow,
    };
  }

  /** Drops the oldest audio down to the prebuffer; returns the dropped frames. */
  private trimToPrebuffer(): number {
    let dropped = 0;
    let toDrop = this.bufferedFrames - this.prebufferFrames;
    while (toDrop > 0 && this.segments.length > 0) {
      const head = this.segments[0];
      const avail = head.channels[0].length - head.readOffset;
      const take = Math.min(avail, toDrop);
      this.bufferedFrames -= take;
      dropped += take;
      toDrop -= take;
      if (take === avail) {
        this.segments.shift();
        this.playoutSourceSample = head.sourceStartSample + head.sourceSamplesPerChannel;
      } else {
        head.readOffset += take;
        this.playoutSourceSample =
          head.sourceStartSample + head.sourceSamplesPerChannel * (head.readOffset / head.channels[0].length);
      }
    }
    this.overflowDroppedFrames += dropped;
    return dropped;
  }

  /**
   * Renders one quantum (typically 128 frames) into `outputs` (`channels` Float32Arrays)
   * at `contextFrameIndex` and returns the updated `PresentationAnchor` (if playing)
   * plus the number of completed input segments (credits to return to main thread).
   */
  renderQuantum(
    outputs: Float32Array[],
    contextFrameIndex: number
  ): { anchor: PresentationAnchor | null; returnedCredits: number } {
    const quantumFrames = outputs[0]?.length ?? 128;
    for (let c = 0; c < outputs.length; c++) {
      outputs[c].fill(0);
    }

    if (!this.playing) {
      return { anchor: this.lastAnchor, returnedCredits: 0 };
    }

    let written = 0;
    let returnedCredits = 0;
    let quantumStartSource: number | null = null;

    while (written < quantumFrames && this.segments.length > 0) {
      const head = this.segments[0];
      const segLen = head.channels[0].length;
      const avail = segLen - head.readOffset;
      const take = Math.min(avail, quantumFrames - written);

      if (quantumStartSource === null) {
        quantumStartSource =
          head.sourceStartSample + (head.sourceSamplesPerChannel * head.readOffset) / segLen;
      }

      for (let c = 0; c < Math.min(this.channels, outputs.length); c++) {
        outputs[c].set(head.channels[c].subarray(head.readOffset, head.readOffset + take), written);
      }

      head.readOffset += take;
      written += take;
      this.bufferedFrames -= take;

      if (head.readOffset >= segLen) {
        this.segments.shift();
        this.playoutSourceSample = head.sourceStartSample + head.sourceSamplesPerChannel;
        this.blocksConsumed++;
        returnedCredits++;
      } else {
        this.playoutSourceSample =
          head.sourceStartSample + (head.sourceSamplesPerChannel * head.readOffset) / segLen;
      }
    }

    if (written < quantumFrames) {
      // Underrun: remaining samples in this quantum stay 0.0 (silence)
      const missing = quantumFrames - written;
      this.silenceFrames += missing;
      if (this.consecutiveUnderrunFrames === 0) {
        this.underrunCount++;
      }
      this.consecutiveUnderrunFrames += missing;

      if (this.consecutiveUnderrunFrames > this.prolongedUnderrunOutputFrames) {
        // Prolonged underrun (> 120 ms): re-enter prebuffering near live
        this.playing = false;
        this.rebufferCount++;
        this.consecutiveUnderrunFrames = 0;
      }
    } else {
      this.consecutiveUnderrunFrames = 0;
    }

    if (quantumStartSource !== null) {
      this.lastAnchor = {
        sourceSamplePos: quantumStartSource,
        contextFrameIndex,
        sourceSampleRate: this.sourceSampleRate,
        outputSampleRate: this.outputSampleRate,
        bufferFillMs: (this.bufferedFrames / this.outputSampleRate) * 1000,
        playing: this.playing,
      };
    }

    return { anchor: this.lastAnchor, returnedCredits };
  }

  getAnchor(): PresentationAnchor | null {
    return this.lastAnchor;
  }

  getStats(): PlayoutRingStats {
    return {
      bufferedFrames: this.bufferedFrames,
      bufferFillMs: (this.bufferedFrames / this.outputSampleRate) * 1000,
      playing: this.playing,
      underrunCount: this.underrunCount,
      rebufferCount: this.rebufferCount,
      silenceFrames: this.silenceFrames,
      silenceMs: (this.silenceFrames / this.outputSampleRate) * 1000,
      overflowDroppedFrames: this.overflowDroppedFrames,
      staleBlocksDropped: this.staleBlocksDropped,
      blocksConsumed: this.blocksConsumed,
    };
  }
}

/**
 * Self-contained JS source for `audioContext.audioWorklet.addModule(blobUrl)`.
 * Mirrors `PcmPlayoutRing` inside the real browser AudioWorkletGlobalScope with
 * credit-based MessagePort backpressure and periodic presentation-boundary anchor posts.
 */
export const WORKLET_PROCESSOR_SOURCE = `
class HolochainMoqOpusPlayoutProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const opts = (options && options.processorOptions) || {};
    this.sourceSampleRate = opts.sourceSampleRate || 48000;
    this.channels = opts.channels || 2;
    this.prebufferFrames = Math.max(128, Math.round(((opts.prebufferMs || 50) / 1000) * sampleRate));
    this.maxBufferFrames = Math.max(this.prebufferFrames, Math.round(((opts.maxBufferMs || 160) / 1000) * sampleRate));
    this.shortGapMaxSource = Math.round(((opts.shortGapMaxMs || 100) / 1000) * this.sourceSampleRate);
    this.prolongedUnderrunFrames = Math.round(((opts.prolongedUnderrunMs || 120) / 1000) * sampleRate);
    this.segments = [];
    this.bufferedFrames = 0;
    this.playing = false;
    this.playoutSourceSample = null;
    this.tailSourceSample = null;
    this.consecutiveUnderrunFrames = 0;
    this.underrunCount = 0;
    this.rebufferCount = 0;
    this.silenceFrames = 0;
    this.overflowDroppedFrames = 0;
    this.staleBlocksDropped = 0;
    this.quantumCount = 0;

    this.port.onmessage = (ev) => {
      const msg = ev.data;
      if (!msg || typeof msg !== 'object') return;
      if (msg.type === 'flush') {
        this.segments = [];
        this.bufferedFrames = 0;
        this.playing = false;
        this.playoutSourceSample = null;
        this.tailSourceSample = null;
        this.consecutiveUnderrunFrames = 0;
        this.postStopped();
        return;
      }
      if (msg.type === 'prebuffer') {
        this.prebufferFrames = Math.round((msg.prebufferMs / 1000) * sampleRate);
        this.maxBufferFrames = Math.round((msg.maxBufferMs / 1000) * sampleRate);
        this.consecutiveUnderrunFrames = 0;
        if (this.bufferedFrames < this.prebufferFrames) {
          this.playing = false;
          this.postStopped();
        } else {
          this.trimToPrebuffer();
        }
        return;
      }
      if (msg.type === 'pcm' && Array.isArray(msg.channels) && msg.channels.length === this.channels) {
        const frameLen = msg.channels[0].length;
        const blockEnd = msg.sourceStartSample + msg.sourceSamplesPerChannel;
        if (frameLen === 0 || (this.playoutSourceSample !== null && blockEnd <= this.playoutSourceSample)) {
          this.staleBlocksDropped++;
          this.port.postMessage({ type: 'credit', count: 1 });
          return;
        }
        if (this.tailSourceSample !== null) {
          const gap = msg.sourceStartSample - this.tailSourceSample;
          if (gap < 0) {
            this.staleBlocksDropped++;
            this.port.postMessage({ type: 'credit', count: 1 });
            return;
          }
          if (gap > this.shortGapMaxSource) {
            const flushed = this.segments.length;
            this.segments = [];
            this.bufferedFrames = 0;
            this.playing = false;
            this.playoutSourceSample = msg.sourceStartSample;
            this.tailSourceSample = null;
            this.consecutiveUnderrunFrames = 0;
            this.rebufferCount++;
            if (flushed > 0) this.port.postMessage({ type: 'credit', count: flushed });
          } else if (gap > 0) {
            const gapOut = Math.round((gap / this.sourceSampleRate) * sampleRate);
            if (gapOut > 0) {
              const sil = Array.from({ length: this.channels }, () => new Float32Array(gapOut));
              this.segments.push({ sourceStartSample: this.tailSourceSample, sourceSamplesPerChannel: gap, channels: sil, readOffset: 0, synthetic: true });
              this.bufferedFrames += gapOut;
              this.silenceFrames += gapOut;
            }
          }
        }
        if (this.playoutSourceSample === null) this.playoutSourceSample = msg.sourceStartSample;
        this.segments.push({ sourceStartSample: msg.sourceStartSample, sourceSamplesPerChannel: msg.sourceSamplesPerChannel, channels: msg.channels, readOffset: 0, synthetic: false });
        this.bufferedFrames += frameLen;
        this.tailSourceSample = blockEnd;

        if (this.bufferedFrames > this.maxBufferFrames) {
          this.trimToPrebuffer();
        }
        if (!this.playing && this.bufferedFrames >= this.prebufferFrames) {
          this.playing = true;
          this.consecutiveUnderrunFrames = 0;
        }
      }
    };
  }

  trimToPrebuffer() {
    let toDrop = this.bufferedFrames - this.prebufferFrames;
    let credits = 0;
    while (toDrop > 0 && this.segments.length > 0) {
      const head = this.segments[0];
      const avail = head.channels[0].length - head.readOffset;
      const take = Math.min(avail, toDrop);
      this.bufferedFrames -= take;
      this.overflowDroppedFrames += take;
      toDrop -= take;
      if (take === avail) {
        this.segments.shift();
        this.playoutSourceSample = head.sourceStartSample + head.sourceSamplesPerChannel;
        if (!head.synthetic) credits++;
      } else {
        head.readOffset += take;
        this.playoutSourceSample = head.sourceStartSample + head.sourceSamplesPerChannel * (head.readOffset / head.channels[0].length);
      }
    }
    if (credits > 0) this.port.postMessage({ type: 'credit', count: credits });
  }

  // Nothing is audible any more: the last anchor must not be extrapolated.
  postStopped() {
    this.port.postMessage({
      type: 'anchor',
      sourceSamplePos: this.playoutSourceSample || 0,
      contextFrameIndex: currentFrame,
      sourceSampleRate: this.sourceSampleRate,
      outputSampleRate: sampleRate,
      bufferFillMs: (this.bufferedFrames / sampleRate) * 1000,
      playing: false,
      underrunCount: this.underrunCount,
      rebufferCount: this.rebufferCount,
      silenceMs: (this.silenceFrames / sampleRate) * 1000,
      staleBlocksDropped: this.staleBlocksDropped,
    });
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    if (!out || out.length === 0) return true;
    const quantumFrames = out[0].length;
    for (let c = 0; c < out.length; c++) out[c].fill(0);

    if (!this.playing) return true;

    let written = 0;
    let credits = 0;
    let startSource = null;

    while (written < quantumFrames && this.segments.length > 0) {
      const head = this.segments[0];
      const segLen = head.channels[0].length;
      const avail = segLen - head.readOffset;
      const take = Math.min(avail, quantumFrames - written);
      if (startSource === null) {
        startSource = head.sourceStartSample + (head.sourceSamplesPerChannel * head.readOffset) / segLen;
      }
      for (let c = 0; c < Math.min(this.channels, out.length); c++) {
        out[c].set(head.channels[c].subarray(head.readOffset, head.readOffset + take), written);
      }
      head.readOffset += take;
      written += take;
      this.bufferedFrames -= take;
      if (head.readOffset >= segLen) {
        this.segments.shift();
        this.playoutSourceSample = head.sourceStartSample + head.sourceSamplesPerChannel;
        if (!head.synthetic) credits++;
      } else {
        this.playoutSourceSample = head.sourceStartSample + (head.sourceSamplesPerChannel * head.readOffset) / segLen;
      }
    }

    if (written < quantumFrames) {
      const missing = quantumFrames - written;
      this.silenceFrames += missing;
      if (this.consecutiveUnderrunFrames === 0) this.underrunCount++;
      this.consecutiveUnderrunFrames += missing;
      if (this.consecutiveUnderrunFrames > this.prolongedUnderrunFrames) {
        this.playing = false;
        this.rebufferCount++;
        this.consecutiveUnderrunFrames = 0;
        this.postStopped();
      }
    } else {
      this.consecutiveUnderrunFrames = 0;
    }

    if (credits > 0) {
      this.port.postMessage({ type: 'credit', count: credits });
    }

    this.quantumCount++;
    if (startSource !== null && (this.quantumCount % 4 === 0 || credits > 0)) {
      this.port.postMessage({
        type: 'anchor',
        sourceSamplePos: startSource,
        contextFrameIndex: currentFrame,
        sourceSampleRate: this.sourceSampleRate,
        outputSampleRate: sampleRate,
        bufferFillMs: (this.bufferedFrames / sampleRate) * 1000,
        playing: this.playing,
        underrunCount: this.underrunCount,
        rebufferCount: this.rebufferCount,
        silenceMs: (this.silenceFrames / sampleRate) * 1000,
        staleBlocksDropped: this.staleBlocksDropped,
      });
    }
    return true;
  }
}
registerProcessor('${WORKLET_PROCESSOR_NAME}', HolochainMoqOpusPlayoutProcessor);
`;

export function createWorkletModuleUrl(): string {
  const blob = new Blob([WORKLET_PROCESSOR_SOURCE], { type: 'application/javascript' });
  return URL.createObjectURL(blob);
}
