/**
 * Browser Opus audio playback controller (`docs/sprint25/AUDIO-CONTRACT.md` §§1–20).
 *
 * Manages:
 * - Opt-in `/api/watch/audio` WebSocket with `moq-watch.v1` + `moq-watch-token.<token>`
 *   (token kept strictly in memory; never logged or placed in URLs)
 * - Feature detection (`AudioDecoder`, `AudioWorklet`, secure context, Opus config probe)
 * - Autoplay gesture recovery (`AudioContext.resume()` inside user gesture)
 * - Generation-fenced WebCodecs `AudioDecoder` with bounded submit queue (`<= 8` pkts / `<= 32 KiB`)
 * - Credit-bounded `MessagePort` `AudioWorklet` transport (`8` credits, transferable Float32Arrays)
 * - Continuous-phase PCM resampling & honest 3-mode A/V synchronisation (`AvSynchronizer`)
 * - Bounded exponential reconnect backoff (`[250, 500, 1000, 2000, 4000]` ms) on retryable closes
 * - Complete leak-free teardown on mute, watch stop, supersession, or unmount
 */

import type { BrowserAudioState, BrowserAudioTelemetry } from '../api/types';
import { AvSynchronizer, type VideoPresentationAction } from './avSync';
import { checkBrowserAudioCapabilities, type AudioCapabilityEnv } from './capabilities';
import { estimateAudibleAudioUs, type AudioClockSource, type AudioContextClockLike } from './playbackClock';
import { PlanarPcmResampler } from './resampler';
import {
  AUDIO_PACKET_MIN_LEN,
  parseAudioMessage,
  type AudioConfigMessage,
  type AudioPacketMessage,
} from './wire';
import {
  createWorkletModuleUrl,
  DEFAULT_PREBUFFER_MS,
  DEFAULT_WORKLET_CREDITS,
  MAX_PREBUFFER_MS,
  maxBufferMsFor,
  workletCreditsFor,
  WORKLET_PROCESSOR_NAME,
  type PresentationAnchor,
} from './workletProcessor';

export const AUDIO_RETRY_DELAYS_MS = [250, 500, 1000, 2000, 4000] as const;
export const MAX_CONSECUTIVE_DECODER_ERRORS = 3;
export const MAX_DECODE_QUEUE_PACKETS = 8;
export const MAX_DECODE_QUEUE_BYTES = 32_768;

/** Terminal close codes that MUST NOT trigger reconnect retries (§12, §20). */
export const TERMINAL_AUDIO_CLOSE_CODES = new Set<number>([
  1000, 1005, 1008, 4001, 4004, 4009, 4010, 4011,
]);

export interface AudioWebSocketLike {
  binaryType: string;
  readonly readyState: number;
  onopen: ((ev?: unknown) => void) | null;
  onmessage: ((ev: { data: unknown }) => void) | null;
  onerror: ((ev?: unknown) => void) | null;
  onclose: ((ev: { code?: number; reason?: string }) => void) | null;
  close(code?: number, reason?: string): void;
}

export interface AudioDataLike {
  readonly numberOfFrames: number;
  readonly numberOfChannels: number;
  readonly sampleRate: number;
  readonly timestamp: number;
  readonly format?: string | null;
  copyTo(destination: ArrayBufferView, options: { planeIndex: number; format?: string }): void;
  close(): void;
}

export interface AudioDecoderLike {
  readonly state: string;
  readonly decodeQueueSize: number;
  configure(config: AudioDecoderConfig): void;
  decode(chunk: unknown): void;
  close(): void;
}

export interface WorkletPortLike {
  onmessage: ((ev: { data: unknown }) => void) | null;
  postMessage(message: unknown, transfer?: Transferable[]): void;
  close?(): void;
}

export interface AudioWorkletNodeLike {
  readonly port: WorkletPortLike;
  connect(destination: unknown): void;
  disconnect(): void;
}

interface GainNodeLike {
  readonly gain: { value: number };
  connect(destination: unknown): void;
  disconnect(): void;
}

export interface AudioContextLike extends AudioContextClockLike {
  readonly destination: unknown;
  readonly audioWorklet: {
    addModule(url: string): Promise<void>;
  };
  resume(): Promise<void>;
  close(): Promise<void>;
  createGain(): GainNodeLike;
}

export interface WatchAudioControllerOptions {
  url: string;
  token: string;
  ownsWatch: () => boolean;
  onStateChange?: (state: BrowserAudioState, telemetry: BrowserAudioTelemetry) => void;
  // Injectable factories for deterministic Node tests
  env?: AudioCapabilityEnv;
  createWebSocket?: (url: string, protocols: string[]) => AudioWebSocketLike;
  createAudioDecoder?: (init: {
    output: (data: AudioDataLike) => void;
    error: (err: unknown) => void;
  }) => AudioDecoderLike;
  createEncodedAudioChunk?: (init: {
    type: 'key';
    timestamp: number;
    data: Uint8Array;
  }) => unknown;
  createAudioContext?: () => AudioContextLike;
  createWorkletNode?: (
    ctx: AudioContextLike,
    name: string,
    options: { numberOfInputs: number; numberOfOutputs: number; outputChannelCount: number[]; processorOptions: Record<string, unknown> }
  ) => AudioWorkletNodeLike;
  createWorkletUrl?: () => string;
  revokeWorkletUrl?: (url: string) => void;
  setTimer?: (fn: () => void, ms: number) => unknown;
  clearTimer?: (handle: unknown) => void;
}

/**
 * Extracts planar Float32Array channels from a WebCodecs `AudioData` object.
 * Handles planar (`f32-planar`) directly and de-interleaves `f32` fallback cleanly.
 */
function extractPlanarFloat32(data: AudioDataLike): Float32Array[] {
  const frames = data.numberOfFrames;
  const channels = data.numberOfChannels;
  if (frames <= 0 || channels <= 0) return [];

  const isInterleavedF32 = data.format === 'f32';
  if (isInterleavedF32) {
    const interleaved = new Float32Array(frames * channels);
    data.copyTo(interleaved, { planeIndex: 0, format: 'f32' });
    const planar = Array.from({ length: channels }, () => new Float32Array(frames));
    for (let i = 0; i < frames; i++) {
      for (let c = 0; c < channels; c++) {
        planar[c][i] = interleaved[i * channels + c];
      }
    }
    return planar;
  }

  const planar: Float32Array[] = [];
  for (let c = 0; c < channels; c++) {
    const buf = new Float32Array(frames);
    data.copyTo(buf, { planeIndex: c, format: 'f32-planar' });
    planar.push(buf);
  }
  return planar;
}

export class WatchAudioController {
  private readonly opts: WatchAudioControllerOptions;
  private readonly setTimerFn: (fn: () => void, ms: number) => unknown;
  private readonly clearTimerFn: (handle: unknown) => void;
  private readonly sync = new AvSynchronizer();

  private disposed = false;
  private unmuted = false;
  private unmuteAttempt = 0;
  private state: BrowserAudioState = 'muted';

  // Connection & fencing state
  private socket: AudioWebSocketLike | null = null;
  private socketGeneration = 0;
  private retryCount = 0;
  private retryTimer: unknown = null;

  // Decoder & worklet state
  private decoder: AudioDecoderLike | null = null;
  private decoderGeneration = 0;
  private consecutiveDecoderErrors = 0;
  private pendingDecodeBytes = 0;

  private audioContext: AudioContextLike | null = null;
  private workletNode: AudioWorkletNodeLike | null = null;
  private outputGain: GainNodeLike | null = null;
  private volume = 1;
  private workletModuleLoad: Promise<void> | null = null;
  private workletBlobUrl: string | null = null;
  private workletCredits = DEFAULT_WORKLET_CREDITS;
  /** How long the sound waits before it is played. Kept across reconnects: the video path is the same. */
  private prebufferMs = DEFAULT_PREBUFFER_MS;
  private resampler: PlanarPcmResampler | null = null;
  private lastAnchor: PresentationAnchor | null = null;

  // Stream metadata & ordering state
  private activeConfig: AudioConfigMessage | null = null;
  private lastSequence: bigint | null = null;
  private lastEndSample: bigint | null = null;
  private pendingDecodeMeta: Array<{ startSample: bigint; samplesPerChannel: number; bytes: number }> = [];

  // Telemetry counters
  private packetsReceived = 0;
  private packetsDecoded = 0;
  private packetsDroppedInvalid = 0;
  private packetsDroppedOldEpoch = 0;
  private packetsDroppedOutOfOrder = 0;
  private packetsDroppedOverflow = 0;
  private decoderErrors = 0;
  private decoderResets = 0;
  private underrunCount = 0;
  private rebufferCount = 0;
  private silenceMs = 0;
  private bufferFillMs = 0;
  private lastClockSource: AudioClockSource = 'unavailable';

  constructor(options: WatchAudioControllerOptions) {
    this.opts = options;
    this.setTimerFn = options.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
    this.clearTimerFn = options.clearTimer ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));
  }

  getState(): BrowserAudioState {
    return this.state;
  }

  isMuted(): boolean {
    return !this.unmuted;
  }

  setVolume(volume: number): number {
    if (Number.isFinite(volume)) {
      this.volume = Math.max(0, Math.min(1, volume));
      if (this.outputGain && this.unmuted && this.activeConfig) {
        this.outputGain.gain.value = this.volume;
      }
    }
    return this.volume;
  }

  /**
   * Evaluates whether a decoded video frame should be presented, held, or dropped
   * according to the honest 3-mode A/V synchroniser (§18).
   */
  evaluateVideoFrame(videoTimestampMs: number, videoEpoch: number): VideoPresentationAction {
    const reading = estimateAudibleAudioUs(this.audioContext, this.lastAnchor);
    this.lastClockSource = reading.clockSource;
    this.sync.updateAudioClock({
      active: this.state === 'playing',
      clockSource: reading.clockSource,
      audibleMediaUs: reading.audibleMediaUs,
    });
    const decision = this.sync.evaluateVideoFrame(videoTimestampMs, videoEpoch);
    const snap = this.sync.snapshot();
    if (this.resampler) {
      this.resampler.setDriftRatio(snap.resamplerRatio);
    }
    if (snap.audioDelayChangeMs !== null) {
      this.moveSound(snap.audioDelayChangeMs);
      this.sync.onDiscontinuity();
    }
    return decision;
  }

  private maxCredits(): number {
    return workletCreditsFor(this.prebufferMs, (this.activeConfig?.frameDurationUs ?? 20_000) / 1000);
  }

  /** Play the sound `changeMs` later (negative: earlier), as far as the buffer allows. */
  private moveSound(changeMs: number): void {
    if (!this.workletNode) return;
    const wanted = Math.round(this.bufferFillMs + changeMs);
    const prebufferMs = Math.max(DEFAULT_PREBUFFER_MS, Math.min(MAX_PREBUFFER_MS, wanted));
    // At a limit, moving it would be heard and not help.
    if (changeMs > 0 && this.prebufferMs === MAX_PREBUFFER_MS) return;
    if (Math.abs(prebufferMs - this.bufferFillMs) < Math.min(20, Math.abs(changeMs))) return;
    const before = this.maxCredits();
    this.prebufferMs = prebufferMs;
    this.workletCredits += this.maxCredits() - before;
    this.lastAnchor = null;
    this.workletNode.port.postMessage({
      type: 'prebuffer',
      prebufferMs,
      maxBufferMs: maxBufferMsFor(prebufferMs),
    });
  }

  /**
   * User-gesture opt-in unmute (§8, §13). MUST be invoked inside a user click/gesture
   * so `AudioContext.resume()` satisfies browser autoplay policy.
   */
  async unmute(): Promise<void> {
    if (this.disposed || !this.opts.ownsWatch()) return;

    const attempt = ++this.unmuteAttempt;
    this.unmuted = true;
    this.retryCount = 0;

    // 1. Synchronously create & resume AudioContext inside the user gesture before any await
    const ctx = this.ensureAudioContext();
    if (!ctx) {
      this.setState('worklet_unavailable');
      this.unmuted = false;
      return;
    }

    const isCurrentAttempt = () =>
      attempt === this.unmuteAttempt && this.audioContext === ctx &&
      !this.disposed && this.unmuted && this.opts.ownsWatch();
    let resumePromise: Promise<boolean>;
    try {
      resumePromise = ctx.resume().then(() => true, () => false);
    } catch {
      this.setState('autoplay_suspended');
      this.unmuted = false;
      return;
    }

    // 2. Feature detection probe
    const caps = await checkBrowserAudioCapabilities({}, this.opts.env);
    if (!isCurrentAttempt()) return;

    if (!caps.supported) {
      this.unmuted = false;
      this.setState(
        caps.reason === 'insecure_context'
          ? 'insecure_context'
          : caps.reason === 'worklet_unavailable'
          ? 'worklet_unavailable'
          : 'codec_unsupported'
      );
      return;
    }

    const resumed = await resumePromise;
    if (!isCurrentAttempt()) return;
    if (!resumed || ctx.state !== 'running') {
      this.unmuted = false;
      this.setState('autoplay_suspended');
      return;
    }

    this.connectSocket();
  }

  /** Mutes audio immediately: closes WS, resets decoder, flushes worklet (keeps watch alive). */
  mute(): void {
    this.unmuteAttempt++;
    this.unmuted = false;
    if (this.outputGain) this.outputGain.gain.value = 0;
    this.clearRetryTimer();
    this.closeSocket(1000, 'muted');
    this.resetDecoderAndBuffers();
    this.activeConfig = null;
    this.setState('muted');
  }

  /** Full teardown when owning watch ends or component unmounts (§14). */
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.unmuted = false;
    this.clearRetryTimer();
    this.closeSocket(1000, 'watch_stopped');
    this.resetDecoderAndBuffers();
    this.teardownWorkletAndContext();
    this.activeConfig = null;
  }

  getTelemetry(): BrowserAudioTelemetry {
    const reading = estimateAudibleAudioUs(this.audioContext, this.lastAnchor);
    this.lastClockSource = reading.clockSource;
    this.sync.updateAudioClock({
      active: this.state === 'playing',
      clockSource: reading.clockSource,
      audibleMediaUs: reading.audibleMediaUs,
    });
    const syncSnap = this.sync.snapshot();

    return {
      state: this.state,
      audio_generation: this.activeConfig ? Number(this.activeConfig.audioGeneration) : null,
      epoch: this.activeConfig?.epoch ?? 0,
      sample_rate: this.activeConfig?.sampleRate ?? null,
      channels: this.activeConfig?.channels ?? null,
      output_sample_rate: this.audioContext?.sampleRate ?? null,
      clock_source: this.lastClockSource,
      sync_mode: syncSnap.syncMode,
      packets_received: this.packetsReceived,
      packets_decoded: this.packetsDecoded,
      packets_dropped_invalid: this.packetsDroppedInvalid,
      packets_dropped_old_epoch: this.packetsDroppedOldEpoch,
      packets_dropped_out_of_order: this.packetsDroppedOutOfOrder,
      packets_dropped_overflow: this.packetsDroppedOverflow,
      decoder_errors: this.decoderErrors,
      decoder_resets: this.decoderResets,
      underrun_count: this.underrunCount,
      rebuffer_count: this.rebufferCount,
      silence_ms: Math.round(this.silenceMs * 100) / 100,
      buffer_fill_ms: Math.round(this.bufferFillMs * 100) / 100,
      resampler_ratio: syncSnap.resamplerRatio,
      av_skew_ms: syncSnap.avSkewMs !== null ? Math.round(syncSnap.avSkewMs * 100) / 100 : null,
      av_video_held: syncSnap.videoHeld,
      av_video_dropped_late: syncSnap.videoDroppedLate,
    };
  }

  private setState(next: BrowserAudioState): void {
    this.state = next;
    this.opts.onStateChange?.(next, this.getTelemetry());
  }

  private clearRetryTimer(): void {
    if (this.retryTimer !== null) {
      this.clearTimerFn(this.retryTimer);
      this.retryTimer = null;
    }
  }

  private ensureAudioContext(): AudioContextLike | null {
    if (this.audioContext) return this.audioContext;
    try {
      if (this.opts.createAudioContext) {
        this.audioContext = this.opts.createAudioContext();
      } else if (typeof AudioContext === 'function') {
        this.audioContext = new AudioContext() as unknown as AudioContextLike;
      } else {
        return null;
      }
      return this.audioContext;
    } catch {
      return null;
    }
  }

  private async ensureWorkletNode(config: AudioConfigMessage): Promise<AudioWorkletNodeLike | null> {
    const ctx = this.ensureAudioContext();
    if (!ctx) return null;

    if (!this.workletModuleLoad) {
      try {
        const url = this.opts.createWorkletUrl
          ? this.opts.createWorkletUrl()
          : createWorkletModuleUrl();
        this.workletBlobUrl = url;
        this.workletModuleLoad = ctx.audioWorklet.addModule(url);
      } catch {
        this.releaseWorkletModule();
        return null;
      }
    }
    const moduleLoad = this.workletModuleLoad;
    try {
      await moduleLoad;
    } catch {
      if (this.workletModuleLoad === moduleLoad) this.releaseWorkletModule();
      return null;
    }

    if (this.audioContext !== ctx || !this.unmuted || this.activeConfig !== config) return null;

    // Recreate the output graph for the selected channel count.
    if (this.workletNode) {
      this.disconnectWorkletNode();
    }

    try {
      const nodeOptions = {
        numberOfInputs: 0,
        numberOfOutputs: 1,
        outputChannelCount: [config.channels],
        processorOptions: {
          sourceSampleRate: config.sampleRate,
          channels: config.channels,
          prebufferMs: this.prebufferMs,
          maxBufferMs: maxBufferMsFor(this.prebufferMs),
        },
      };
      const node = this.opts.createWorkletNode
        ? this.opts.createWorkletNode(ctx, WORKLET_PROCESSOR_NAME, nodeOptions)
        : (new AudioWorkletNode(
            ctx as unknown as AudioContext,
            WORKLET_PROCESSOR_NAME,
            nodeOptions
          ) as unknown as AudioWorkletNodeLike);

      this.workletNode = node;
      this.outputGain = ctx.createGain();
      this.outputGain.gain.value = this.volume;
      this.outputGain.connect(ctx.destination);
      node.port.onmessage = (ev) => this.handleWorkletMessage(ev.data);
      node.connect(this.outputGain);
      this.workletCredits = this.maxCredits();
      return node;
    } catch {
      this.disconnectWorkletNode();
      return null;
    }
  }

  private handleWorkletMessage(raw: unknown): void {
    if (this.disposed || !raw || typeof raw !== 'object') return;
    const msg = raw as Record<string, unknown>;
    if (msg.type === 'credit' && typeof msg.count === 'number') {
      this.workletCredits = Math.min(this.maxCredits(), this.workletCredits + msg.count);
      return;
    }
    if (msg.type === 'anchor') {
      this.lastAnchor = {
        sourceSamplePos: Number(msg.sourceSamplePos ?? 0),
        contextFrameIndex: Number(msg.contextFrameIndex ?? 0),
        sourceSampleRate: Number(msg.sourceSampleRate ?? this.activeConfig?.sampleRate ?? 48000),
        outputSampleRate: Number(msg.outputSampleRate ?? this.audioContext?.sampleRate ?? 48000),
        bufferFillMs: Number(msg.bufferFillMs ?? 0),
        playing: Boolean(msg.playing),
      };
      this.bufferFillMs = this.lastAnchor.bufferFillMs;
      if (typeof msg.underrunCount === 'number') this.underrunCount = msg.underrunCount;
      if (typeof msg.rebufferCount === 'number') this.rebufferCount = msg.rebufferCount;
      if (typeof msg.silenceMs === 'number') this.silenceMs = msg.silenceMs;
      if (this.lastAnchor.playing && this.state === 'buffering') {
        this.setState('playing');
      } else if (!this.lastAnchor.playing && this.state === 'playing') {
        this.setState('buffering');
      }
    }
  }

  private flushWorklet(): void {
    if (this.workletNode) {
      try {
        this.workletNode.port.postMessage({ type: 'flush' });
      } catch {
        // Ignore closed port
      }
    }
    this.workletCredits = this.maxCredits();
    this.lastAnchor = null;
    this.bufferFillMs = 0;
  }

  private disconnectWorkletNode(): void {
    if (this.workletNode) {
      this.flushWorklet();
      this.workletNode.port.onmessage = null;
      try {
        this.workletNode.port.close?.();
      } catch {
        // Ignore
      }
      try {
        this.workletNode.disconnect();
      } catch {
        // Ignore
      }
      this.workletNode = null;
    }
    if (this.outputGain) {
      try {
        this.outputGain.disconnect();
      } catch {
        // Ignore
      }
      this.outputGain = null;
    }
  }

  private teardownWorkletAndContext(): void {
    this.disconnectWorkletNode();
    this.releaseWorkletModule();
    if (this.audioContext) {
      const ctx = this.audioContext;
      this.audioContext = null;
      void ctx.close().catch(() => {});
    }
  }

  private releaseWorkletModule(): void {
    if (this.workletBlobUrl) {
      try {
        if (this.opts.revokeWorkletUrl) this.opts.revokeWorkletUrl(this.workletBlobUrl);
        else if (typeof URL !== 'undefined' && typeof URL.revokeObjectURL === 'function') {
          URL.revokeObjectURL(this.workletBlobUrl);
        }
      } catch {
        // Ignore
      }
      this.workletBlobUrl = null;
    }
    this.workletModuleLoad = null;
  }

  private connectSocket(): void {
    if (this.disposed || !this.unmuted || !this.opts.ownsWatch()) return;

    this.clearRetryTimer();
    this.closeSocket();
    this.resetDecoderAndBuffers();
    this.activeConfig = null;

    const gen = ++this.socketGeneration;
    this.setState('connecting');

    let ws: AudioWebSocketLike;
    try {
      const protocols = ['moq-watch.v1', `moq-watch-token.${this.opts.token}`];
      ws = this.opts.createWebSocket
        ? this.opts.createWebSocket(this.opts.url, protocols)
        : (new WebSocket(this.opts.url, protocols) as unknown as AudioWebSocketLike);
      ws.binaryType = 'arraybuffer';
    } catch {
      this.setState('temporarily_unavailable');
      return;
    }

    this.socket = ws;
    ws.onmessage = (ev) => {
      if (this.disposed || gen !== this.socketGeneration || ws !== this.socket) return;
      if (!this.opts.ownsWatch()) {
        this.mute();
        return;
      }
      this.handleSocketMessage(ev.data);
    };
    ws.onerror = () => {
      // Close event decides reconnect vs terminal state
    };
    ws.onclose = (ev) => {
      if (this.disposed || gen !== this.socketGeneration || ws !== this.socket) return;
      this.socket = null;
      this.handleSocketClose(ev?.code ?? 1006);
    };
  }

  private closeSocket(code?: number, reason?: string): void {
    const ws = this.socket;
    this.socket = null;
    this.socketGeneration++;
    if (ws) {
      ws.onopen = null;
      ws.onmessage = null;
      ws.onerror = null;
      ws.onclose = null;
      try {
        if (code !== undefined) ws.close(code, reason);
        else ws.close();
      } catch {
        // Already closed
      }
    }
  }

  private handleSocketClose(code: number): void {
    this.resetDecoderAndBuffers();
    this.activeConfig = null;

    if (!this.unmuted) {
      this.setState('muted');
      return;
    }

    if (code === 4010) {
      this.unmuted = false;
      this.setState('no_audio_track');
      return;
    }
    if (code === 4011) {
      this.unmuted = false;
      this.setState('missing_metadata');
      return;
    }
    if (code === 4009) {
      this.unmuted = false;
      this.setState('superseded');
      return;
    }
    if (code === 1000 || code === 1005 || code === 4001 || code === 4004) {
      this.unmuted = false;
      this.setState('watch_ended');
      return;
    }
    if (code === 1008) {
      this.unmuted = false;
      this.setState('invalid_credentials');
      return;
    }

    // Retryable close (4012, 1006, abnormal drop)
    if (!this.opts.ownsWatch() || TERMINAL_AUDIO_CLOSE_CODES.has(code)) {
      this.unmuted = false;
      this.setState('temporarily_unavailable');
      return;
    }

    const delay = AUDIO_RETRY_DELAYS_MS[this.retryCount];
    if (delay === undefined) {
      this.unmuted = false;
      this.setState('temporarily_unavailable');
      return;
    }

    this.retryCount++;
    this.setState('connecting');
    this.retryTimer = this.setTimerFn(() => {
      this.retryTimer = null;
      if (!this.disposed && this.unmuted && this.opts.ownsWatch()) {
        this.connectSocket();
      }
    }, delay);
  }

  private handleSocketMessage(data: unknown): void {
    if (!(data instanceof ArrayBuffer) && !(data instanceof Uint8Array)) {
      this.packetsDroppedInvalid++;
      return;
    }
    const parsed = parseAudioMessage(data, this.activeConfig?.sampleRate ?? null);
    if (!parsed.ok) {
      this.packetsDroppedInvalid++;
      return;
    }

    if (parsed.message.type === 'config') {
      void this.applyAudioConfig(parsed.message);
      return;
    }

    this.handleAudioPacket(parsed.message);
  }

  private async applyAudioConfig(config: AudioConfigMessage): Promise<void> {
    const gen = this.socketGeneration;
    const previous = this.activeConfig;
    const alignment = {
      epoch: config.epoch,
      hasAvAlignment: config.hasAvAlignment,
      sampleRate: config.sampleRate,
      alignAudioStartSample: config.alignAudioStartSample,
      alignVideoTimestampMs: config.alignVideoTimestampMs,
    };
    if (
      previous && this.decoder &&
      config.epoch === previous.epoch &&
      config.audioGeneration === previous.audioGeneration &&
      config.sampleRate === previous.sampleRate &&
      config.channels === previous.channels &&
      config.frameDurationUs === previous.frameDurationUs
    ) {
      // Only the relation to the video is new, usually a second after the sound started.
      this.activeConfig = config;
      this.sync.configure(alignment);
      return;
    }

    // Reset decoder & buffers on every new config / epoch change
    this.resetDecoderAndBuffers();
    this.activeConfig = config;
    this.lastSequence = null;
    this.lastEndSample = null;
    this.consecutiveDecoderErrors = 0;

    this.sync.configure(alignment);

    // Probe codec support for this exact (sampleRate, channels)
    const caps = await checkBrowserAudioCapabilities(
      { sampleRate: config.sampleRate, numberOfChannels: config.channels },
      this.opts.env
    );
    if (this.disposed || gen !== this.socketGeneration || !this.unmuted || this.activeConfig !== config) return;
    if (!caps.supported) {
      this.unmuted = false;
      this.closeSocket(1000, 'codec_unsupported');
      this.setState('codec_unsupported');
      return;
    }

    const worklet = await this.ensureWorkletNode(config);
    if (this.disposed || gen !== this.socketGeneration || !this.unmuted || this.activeConfig !== config) return;
    if (!worklet) {
      this.unmuted = false;
      this.closeSocket(1000, 'worklet_unavailable');
      this.setState('worklet_unavailable');
      return;
    }

    const outRate = this.audioContext?.sampleRate ?? config.sampleRate;
    this.resampler = new PlanarPcmResampler(config.sampleRate, outRate, config.channels);

    if (!this.openDecoder(config)) {
      this.unmuted = false;
      this.closeSocket(1000, 'decoder_error');
      this.setState('decoder_error');
      return;
    }

    this.setState('buffering');
  }

  private openDecoder(config: AudioConfigMessage): boolean {
    const decGen = ++this.decoderGeneration;
    try {
      const init = {
        output: (audioData: AudioDataLike) => {
          try {
            if (this.disposed || decGen !== this.decoderGeneration || !this.unmuted) {
              return;
            }
            this.handleDecodedAudioData(audioData);
          } finally {
            try {
              audioData.close();
            } catch {
              // Already closed
            }
          }
        },
        error: () => {
          if (this.disposed || decGen !== this.decoderGeneration || !this.unmuted) return;
          this.handleDecoderFailure();
        },
      };

      const dec = this.opts.createAudioDecoder
        ? this.opts.createAudioDecoder(init)
        : (new AudioDecoder(init as unknown as AudioDecoderInit) as unknown as AudioDecoderLike);

      // Raw Opus packets: omit `description` per W3C WebCodecs Opus registration
      dec.configure({
        codec: 'opus',
        sampleRate: config.sampleRate,
        numberOfChannels: config.channels,
      });

      this.decoder = dec;
      return true;
    } catch {
      this.decoder = null;
      return false;
    }
  }

  private resetDecoderAndBuffers(): void {
    this.decoderGeneration++;
    this.decoderResets++;
    const prev = this.decoder;
    this.decoder = null;
    this.pendingDecodeMeta = [];
    this.pendingDecodeBytes = 0;
    if (prev && prev.state !== 'closed') {
      try {
        prev.close();
      } catch {
        // Already closed
      }
    }
    this.resampler?.reset();
    this.flushWorklet();
    this.sync.onDiscontinuity();
  }

  private handleDecoderFailure(): void {
    this.decoderErrors++;
    this.consecutiveDecoderErrors++;
    this.resetDecoderAndBuffers();

    if (
      this.consecutiveDecoderErrors >= MAX_CONSECUTIVE_DECODER_ERRORS ||
      !this.activeConfig
    ) {
      this.unmuted = false;
      this.closeSocket(1000, 'decoder_error');
      this.setState('decoder_error');
      return;
    }

    if (!this.openDecoder(this.activeConfig)) {
      this.unmuted = false;
      this.closeSocket(1000, 'decoder_error');
      this.setState('decoder_error');
      return;
    }
    this.setState('buffering');
  }

  private handleAudioPacket(pkt: AudioPacketMessage): void {
    this.packetsReceived++;

    // Must have received a valid 0x02 AudioConfig first
    if (!this.activeConfig || !this.decoder) {
      this.packetsDroppedOldEpoch++;
      return;
    }
    if (pkt.epoch !== this.activeConfig.epoch) {
      this.packetsDroppedOldEpoch++;
      return;
    }

    // Monotonic sequence & non-overlapping sample position check (§7)
    if (this.lastSequence !== null && pkt.sequence <= this.lastSequence) {
      this.packetsDroppedOutOfOrder++;
      return;
    }
    if (this.lastEndSample !== null && pkt.startSample < this.lastEndSample) {
      this.packetsDroppedOutOfOrder++;
      return;
    }

    // Enforce bounded WebCodecs submit queue (§15–16)
    const inFlightPackets = Math.max(this.decoder.decodeQueueSize, this.pendingDecodeMeta.length);
    if (
      inFlightPackets >= MAX_DECODE_QUEUE_PACKETS ||
      this.pendingDecodeBytes + pkt.opusPacket.byteLength > MAX_DECODE_QUEUE_BYTES
    ) {
      this.packetsDroppedOverflow++;
      return;
    }

    this.lastSequence = pkt.sequence;
    this.lastEndSample = pkt.startSample + BigInt(pkt.samplesPerChannel);

    const chunkInit = {
      type: 'key' as const,
      timestamp: Number(pkt.timestampUs),
      data: pkt.opusPacket,
    };

    try {
      const chunk = this.opts.createEncodedAudioChunk
        ? this.opts.createEncodedAudioChunk(chunkInit)
        : new EncodedAudioChunk(chunkInit);
      this.pendingDecodeMeta.push({
        startSample: pkt.startSample,
        samplesPerChannel: pkt.samplesPerChannel,
        bytes: pkt.opusPacket.byteLength,
      });
      this.pendingDecodeBytes += pkt.opusPacket.byteLength;
      this.decoder.decode(chunk);
    } catch {
      this.handleDecoderFailure();
    }
  }

  private handleDecodedAudioData(audioData: AudioDataLike): void {
    const meta = this.pendingDecodeMeta.shift();
    if (meta) {
      this.pendingDecodeBytes = Math.max(0, this.pendingDecodeBytes - meta.bytes);
    }

    this.packetsDecoded++;
    this.consecutiveDecoderErrors = 0;
    this.retryCount = 0;

    if (!this.workletNode || !this.activeConfig || !this.resampler) return;

    // Credit-based MessagePort backpressure (§15–16)
    if (this.workletCredits <= 0) {
      this.packetsDroppedOverflow++;
      return;
    }

    const planar = extractPlanarFloat32(audioData);
    if (planar.length !== this.activeConfig.channels) {
      this.packetsDroppedInvalid++;
      return;
    }

    const resampled = this.resampler.process(planar);
    const sourceStartSample = meta
      ? Number(meta.startSample)
      : Math.round((audioData.timestamp * this.activeConfig.sampleRate) / 1_000_000);
    const sourceSamplesPerChannel = meta ? meta.samplesPerChannel : audioData.numberOfFrames;

    this.workletCredits--;
    const transfers = resampled.map((ch) => ch.buffer);
    this.workletNode.port.postMessage(
      {
        type: 'pcm',
        sourceStartSample,
        sourceSamplesPerChannel,
        channels: resampled,
      },
      transfers
    );
  }
}

export { AUDIO_PACKET_MIN_LEN };
