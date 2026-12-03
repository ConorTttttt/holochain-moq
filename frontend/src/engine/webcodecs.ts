/**
 * Real browser video capture & WebCodecs VideoEncoder / VideoDecoder pipeline
 * for holochain-moq Live Pipeline:
 * - Capture sources: Webcam (getUserMedia), Screen Share (getDisplayMedia), Synthetic canvas fallback
 * - Codec preference: AV1 (av01.0.04M.08) -> VP9 (vp09.00.10.08) -> VP8 (vp8)
 * - Wraps each EncodedVideoChunk in the 26-byte MediaObject wire format (random_access = chunk.type === 'key')
 * - Dedicated per-subscriber VideoDecoder + <canvas> rendering with visible freeze on delta discard
 *   and live recovery when the publisher forces encoder.encode(frame, { keyFrame: true })
 */

import {
  LivePipelineEngine,
  MediaObject,
  VIDEO_RENDITIONS,
} from './simulation';
import {
  MEDIA_OBJECT_HEADER_BYTES,
  MediaObjectHeader,
  decodeMediaObjectHeader,
} from './wire';

export type CaptureSourceMode = 'synthetic' | 'webcam' | 'screen';

export const CODEC_PREFERENCE_ORDER = [
  'av01.0.04M.08',
  'vp09.00.10.08',
  'vp8',
] as const;

export type PreferredVideoCodec = (typeof CODEC_PREFERENCE_ORDER)[number];

export const CODEC_DISPLAY_NAMES: Record<string, string> = {
  'av01.0.04M.08': 'AV1 (av01.0.04M.08)',
  'vp09.00.10.08': 'VP9 (vp09.00.10.08)',
  vp8: 'VP8 (vp8)',
};

export interface NegotiatedCodecResult {
  codec: PreferredVideoCodec;
  config: VideoEncoderConfig;
}

export interface VideoEncoderSupportResult {
  supported?: boolean;
  config?: VideoEncoderConfig;
}

export type EncoderSupportChecker = (
  config: VideoEncoderConfig
) => Promise<VideoEncoderSupportResult>;

export interface UnpackedMediaObjectPacket {
  header: MediaObjectHeader;
  payload: Uint8Array;
}

/**
 * Normalizes capture dimensions to even integers within safe real-time bounds
 * so hardware and software AV1/VP9/VP8 encoders accept the configuration.
 */
export function normalizeEvenDimensions(
  width: number,
  height: number,
  maxWidth = 640,
  maxHeight = 360
): { width: number; height: number } {
  const safeW = Math.max(64, Math.floor(width || 320));
  const safeH = Math.max(64, Math.floor(height || 180));
  const scale = Math.min(1, maxWidth / safeW, maxHeight / safeH);
  const scaledW = Math.max(64, Math.floor((safeW * scale) / 2) * 2);
  const scaledH = Math.max(64, Math.floor((safeH * scale) / 2) * 2);
  return { width: scaledW, height: scaledH };
}

/**
 * Pure codec preference negotiation: tries AV1 -> VP9 -> VP8 in strict order.
 * Accepts an injectable `isConfigSupported` checker for deterministic Node unit tests.
 */
export async function negotiateVideoEncoderConfig(
  params: {
    width: number;
    height: number;
    bitrate: number;
    framerate: number;
  },
  isConfigSupported: EncoderSupportChecker
): Promise<NegotiatedCodecResult | null> {
  const { width, height } = normalizeEvenDimensions(params.width, params.height);
  for (const codec of CODEC_PREFERENCE_ORDER) {
    const candidate: VideoEncoderConfig = {
      codec,
      width,
      height,
      bitrate: Math.max(120_000, Math.round(params.bitrate)),
      framerate: Math.max(1, Math.round(params.framerate)),
      latencyMode: 'realtime',
    };
    try {
      const support = await isConfigSupported(candidate);
      if (support && support.supported) {
        return {
          codec,
          config: support.config ?? candidate,
        };
      }
    } catch {
      // Try next codec candidate
    }
  }
  return null;
}

/**
 * Concatenates a 26-byte MediaObject header and raw EncodedVideoChunk bytes into
 * a single wire-ready packet.
 */
export function packMediaObjectWirePacket(
  headerBytes: Uint8Array,
  encodedPayload: Uint8Array
): Uint8Array {
  if (headerBytes.byteLength !== MEDIA_OBJECT_HEADER_BYTES) {
    throw new RangeError(
      `Expected ${MEDIA_OBJECT_HEADER_BYTES}-byte MediaObject header, got ${headerBytes.byteLength}`
    );
  }
  const packet = new Uint8Array(
    MEDIA_OBJECT_HEADER_BYTES + encodedPayload.byteLength
  );
  packet.set(headerBytes, 0);
  packet.set(encodedPayload, MEDIA_OBJECT_HEADER_BYTES);
  return packet;
}

/**
 * Unpacks a wire-framed MediaObject packet back into its parsed 26-byte header
 * and raw encoded bitstream payload for subscriber decoding.
 */
export function unpackMediaObjectWirePacket(
  packet: Uint8Array
): UnpackedMediaObjectPacket {
  if (packet.byteLength < MEDIA_OBJECT_HEADER_BYTES) {
    throw new RangeError(
      `MediaObject wire packet requires at least ${MEDIA_OBJECT_HEADER_BYTES} bytes, got ${packet.byteLength}`
    );
  }
  const header = decodeMediaObjectHeader(
    packet.subarray(0, MEDIA_OBJECT_HEADER_BYTES)
  );
  const payload = packet.subarray(MEDIA_OBJECT_HEADER_BYTES);
  return { header, payload };
}

/**
 * Converts browser getUserMedia / getDisplayMedia DOMException errors into clear,
 * user-facing messages so permission denials never break the pipeline.
 */
export function classifyMediaPermissionError(
  err: unknown,
  source: CaptureSourceMode
): string {
  const label = source === 'screen' ? 'Screen Share' : 'Webcam';
  if (!err || typeof err !== 'object') {
    return `${label} capture could not start. Falling back to Synthetic source.`;
  }
  const name =
    'name' in err && typeof (err as { name?: unknown }).name === 'string'
      ? (err as { name: string }).name
      : '';
  const message =
    'message' in err && typeof (err as { message?: unknown }).message === 'string'
      ? (err as { message: string }).message
      : '';

  if (name === 'NotAllowedError' || name === 'PermissionDeniedError') {
    return `${label} permission was denied or dismissed. Reverted cleanly to Synthetic source.`;
  }
  if (name === 'NotFoundError' || name === 'DevicesNotFoundError') {
    return `No ${label.toLowerCase()} device was found on this system. Using Synthetic source instead.`;
  }
  if (name === 'NotReadableError' || name === 'TrackStartError') {
    return `${label} is already in use by another application or could not be read. Reverted to Synthetic source.`;
  }
  if (name === 'AbortError') {
    return `${label} selection was cancelled. Reverted cleanly to Synthetic source.`;
  }
  if (name === 'SecurityError' || name === 'TypeError') {
    return `${label} capture is unavailable in this browser context (${message || name}). Using Synthetic source.`;
  }
  return `${label} capture failed (${message || name || 'unknown error'}). Reverted to Synthetic source.`;
}

export interface WebCodecsRuntimeState {
  supported: boolean;
  sourceMode: CaptureSourceMode;
  activeCodec: string | null;
  codecLabel: string;
  captureWidth: number;
  captureHeight: number;
  encodedRealChunks: number;
  lastChunkBytes: number;
  lastChunkType: 'key' | 'delta' | null;
  hasActiveMediaTracks: boolean;
  activeTrackLabel: string | null;
  sourceError: string | null;
  sourceNotice: string | null;
  switchingSource: boolean;
  cameraEnabled: boolean;
  micEnabled: boolean;
  micMuted: boolean;
  micLabel: string | null;
  micLevel: number;
  micLevelProvenance: 'measured' | 'simulated' | 'unavailable';
  micError: string | null;
}

export interface SubscriberDecoderTelemetry {
  subscriberId: string;
  codec: string | null;
  decodedFrames: number;
  width: number;
  height: number;
  lastChunkBytes: number;
  lastChunkType: 'key' | 'delta' | null;
  hasFrame: boolean;
}

interface PendingEncodeIntent {
  timestampUs: number;
  captureSeq: number;
  timestampMs: number;
  isForcedKeyframe: boolean;
  width: number;
  height: number;
}

interface SubscriberDecoderSlot {
  subscriberId: string;
  decoder: VideoDecoder | null;
  configuredSignature: string | null;
  hasDecodedKey: boolean;
  backingCanvas: HTMLCanvasElement;
  targetCanvases: Set<HTMLCanvasElement>;
  telemetry: SubscriberDecoderTelemetry;
}

type MediaStreamTrackProcessorCtor = new (init: {
  track: MediaStreamTrack;
}) => {
  readable: ReadableStream<VideoFrame>;
};

export function isWebCodecsAvailable(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof VideoEncoder !== 'undefined' &&
    typeof VideoDecoder !== 'undefined' &&
    typeof EncodedVideoChunk !== 'undefined' &&
    typeof VideoFrame !== 'undefined'
  );
}

/**
 * Paints a high-contrast animated broadcast test pattern onto a canvas for the
 * Synthetic capture source so real WebCodecs encoding, motion, loss freezes,
 * and forced keyframe recoveries are visually unmistakable.
 */
function paintSyntheticTestCard(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  frameIdx: number,
  timeMs: number
): void {
  // Deep broadcast studio slate background
  ctx.fillStyle = '#0c1220';
  ctx.fillRect(0, 0, width, height);

  // Top SMPTE-inspired reference bars
  const bars = [
    '#e2e8f0',
    '#facc15',
    '#22d3ee',
    '#4ade80',
    '#e879f9',
    '#f87171',
    '#3b82f6',
  ];
  const barW = width / bars.length;
  for (let i = 0; i < bars.length; i++) {
    ctx.fillStyle = bars[i];
    ctx.fillRect(Math.floor(i * barW), 0, Math.ceil(barW), Math.floor(height * 0.2));
  }

  // Subtle diagonal grid
  ctx.strokeStyle = 'rgba(148, 163, 184, 0.16)';
  ctx.lineWidth = 1;
  const gridShift = (frameIdx * 6) % 24;
  for (let x = -height; x < width + height; x += 24) {
    ctx.beginPath();
    ctx.moveTo(x + gridShift, Math.floor(height * 0.2));
    ctx.lineTo(x + gridShift - height * 0.5, height);
    ctx.stroke();
  }

  // Smooth sweeping radar bar & orbiting pulse marker (makes freezes obvious)
  const sweepX = ((frameIdx * 11) % (width + 48)) - 24;
  const grad = ctx.createLinearGradient(sweepX - 24, 0, sweepX + 24, 0);
  grad.addColorStop(0, 'rgba(37, 99, 235, 0)');
  grad.addColorStop(0.5, 'rgba(56, 189, 248, 0.72)');
  grad.addColorStop(1, 'rgba(37, 99, 235, 0)');
  ctx.fillStyle = grad;
  ctx.fillRect(sweepX - 24, Math.floor(height * 0.22), 48, Math.floor(height * 0.56));

  // Orbiting bright indicator circle
  const angle = (frameIdx * 0.22) % (Math.PI * 2);
  const cx = width * 0.5 + Math.cos(angle) * (width * 0.28);
  const cy = height * 0.52 + Math.sin(angle) * (height * 0.18);
  ctx.beginPath();
  ctx.arc(cx, cy, 9, 0, Math.PI * 2);
  ctx.fillStyle = '#38bdf8';
  ctx.fill();
  ctx.lineWidth = 2;
  ctx.strokeStyle = '#ffffff';
  ctx.stroke();

  // Crisp bottom telemetry bar with live frame index & timestamp
  ctx.fillStyle = 'rgba(15, 23, 42, 0.92)';
  ctx.fillRect(0, height - 34, width, 34);
  ctx.fillStyle = '#f8fafc';
  ctx.font = 'bold 13px monospace';
  ctx.fillText(`SYNTH #${String(frameIdx).padStart(4, '0')}`, 10, height - 13);

  const secs = (timeMs / 1000).toFixed(1);
  ctx.fillStyle = '#38bdf8';
  ctx.font = '12px monospace';
  const timeText = `t=${secs}s`;
  const textWidth = ctx.measureText(timeText).width;
  ctx.fillText(timeText, width - textWidth - 10, height - 13);
}

/**
 * Browser runtime controller bridging real capture sources (Webcam / Screen / Synthetic),
 * real WebCodecs VideoEncoder, LivePipelineEngine (26-byte MediaObject framing + loss/recovery),
 * and per-subscriber real VideoDecoders + <canvas> outputs.
 */
export class WebCodecsMediaController {
  private engine: LivePipelineEngine;
  private onStateChange: () => void;

  private supported = isWebCodecsAvailable();
  private sourceMode: CaptureSourceMode = 'synthetic';
  private activeCodec: string | null = null;
  private activeEncoderConfig: VideoEncoderConfig | null = null;
  private captureWidth = 320;
  private captureHeight = 180;
  private encodedRealChunks = 0;
  private lastChunkBytes = 0;
  private lastChunkType: 'key' | 'delta' | null = null;
  private sourceError: string | null = null;
  private sourceNotice: string | null = null;
  private switchingSource = false;

  private mediaStream: MediaStream | null = null;
  private activeTrackLabel: string | null = null;
  private trackReader: ReadableStreamDefaultReader<VideoFrame> | null = null;
  private trackReaderAbort = false;
  private captureVideoEl: HTMLVideoElement | null = null;
  private syntheticCanvas: HTMLCanvasElement | null = null;
  private syntheticFrameCounter = 0;
  private previewTargets = new Set<HTMLCanvasElement>();

  // Microphone input + Web Audio AnalyserNode level metering
  private cameraEnabled = true;
  private micStream: MediaStream | null = null;
  private micMuted = false;
  private micLabel: string | null = null;
  private micError: string | null = null;
  private micRequestSeq = 0;
  private audioContext: AudioContext | null = null;
  private audioAnalyser: AnalyserNode | null = null;
  private audioSamples: Uint8Array<ArrayBuffer> | null = null;
  private micLevel = 0;

  private encoder: VideoEncoder | null = null;
  private encoderReady = false;
  private encoderEpoch = 0;
  private hasEncodedOnCurrentEncoder = false;
  private latestDecoderConfig: VideoDecoderConfig | null = null;
  private pendingIntents: PendingEncodeIntent[] = [];
  private overloadCounter = 0;

  private timerId: number | null = null;
  private lastClockTickAt = 0;
  private lastTrackEncodeAt = 0;
  private disposed = false;

  private subscriberSlots = new Map<string, SubscriberDecoderSlot>();

  constructor(engine: LivePipelineEngine, onStateChange: () => void) {
    this.engine = engine;
    this.onStateChange = onStateChange;

    if (typeof document !== 'undefined') {
      const canvas = document.createElement('canvas');
      canvas.width = this.captureWidth;
      canvas.height = this.captureHeight;
      this.syntheticCanvas = canvas;
    }

    this.engine.setSubscriberDeliveryListener((subscriberId, obj) => {
      this.deliverToSubscriberDecoder(subscriberId, obj);
    });

    this.engine.setSubscriberLifecycleListener((event, subscriberId) => {
      if (event === 'reset') {
        this.resetAllSubscriberDecoders();
        this.hasEncodedOnCurrentEncoder = false;
        this.pendingIntents = [];
      } else if (event === 'dropped' && subscriberId) {
        this.destroySubscriberDecoder(subscriberId);
      } else if (event === 'reconnecting' && subscriberId) {
        this.resetSubscriberDecoderKeyState(subscriberId);
      }
    });
  }

  async start(): Promise<void> {
    if (this.disposed) return;
    if (this.supported) {
      await this.configureEncoder(this.captureWidth, this.captureHeight);
    }
    this.startLoop();
    this.onStateChange();
  }

  dispose(): void {
    this.disposed = true;
    this.stopLoop();
    this.stopMediaTracks({ keepSourceMode: true });
    this.closeEncoder();
    this.resetAllSubscriberDecoders();
    this.engine.setSubscriberDeliveryListener(null);
    this.engine.setSubscriberLifecycleListener(null);
    this.previewTargets.clear();
  }

  getState(): WebCodecsRuntimeState {
    const tracks = this.mediaStream?.getTracks() ?? [];
    const hasActiveTracks = tracks.some((t) => t.readyState === 'live');
    const micTracks = this.micStream?.getAudioTracks() ?? [];
    const micLive = micTracks.some((t) => t.readyState === 'live');

    let micLevelProvenance: 'measured' | 'simulated' | 'unavailable' = 'unavailable';
    let currentMicLevel = 0;
    if (micLive) {
      micLevelProvenance = 'measured';
      currentMicLevel = this.micMuted ? 0 : this.micLevel;
    } else if (this.engine.config.audioEnabled && this.engine.status === 'Running') {
      micLevelProvenance = 'simulated';
      currentMicLevel = this.micMuted
        ? 0
        : Math.round(28 + Math.abs(Math.sin(this.engine.nowMs / 320)) * 36);
    }

    return {
      supported: this.supported,
      sourceMode: this.sourceMode,
      activeCodec: this.activeCodec,
      codecLabel: this.activeCodec
        ? CODEC_DISPLAY_NAMES[this.activeCodec] ?? this.activeCodec
        : this.supported
        ? 'Negotiating...'
        : 'Fallback (No WebCodecs)',
      captureWidth: this.captureWidth,
      captureHeight: this.captureHeight,
      encodedRealChunks: this.encodedRealChunks,
      lastChunkBytes: this.lastChunkBytes,
      lastChunkType: this.lastChunkType,
      hasActiveMediaTracks: hasActiveTracks || micLive,
      activeTrackLabel: hasActiveTracks ? this.activeTrackLabel : null,
      sourceError: this.sourceError,
      sourceNotice: this.sourceNotice,
      switchingSource: this.switchingSource,
      cameraEnabled: this.cameraEnabled,
      micEnabled: micLive,
      micMuted: this.micMuted,
      micLabel: micLive ? this.micLabel : null,
      micLevel: currentMicLevel,
      micLevelProvenance,
      micError: this.micError,
    };
  }

  async toggleMicrophone(enable: boolean): Promise<void> {
    if (this.disposed) return;
    const reqSeq = ++this.micRequestSeq;
    this.micError = null;
    if (!enable) {
      this.stopMicrophoneTracks();
      this.onStateChange();
      return;
    }
    if (
      typeof navigator === 'undefined' ||
      !navigator.mediaDevices ||
      typeof navigator.mediaDevices.getUserMedia !== 'function'
    ) {
      this.micError = 'Microphone capture is unavailable in this browser context.';
      this.onStateChange();
      return;
    }
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true },
        video: false,
      });
      if (this.disposed || reqSeq !== this.micRequestSeq) {
        stream.getTracks().forEach((t) => t.stop());
        return;
      }
      this.stopMicrophoneTracks();
      // Preserve reqSeq after stopping prior tracks
      this.micRequestSeq = reqSeq;
      const audioTrack = stream.getAudioTracks()[0];
      if (!audioTrack) {
        stream.getTracks().forEach((t) => t.stop());
        throw new Error('No microphone audio track returned.');
      }
      audioTrack.enabled = !this.micMuted;
      this.micStream = stream;
      this.micLabel = audioTrack.label || 'System Microphone';
      audioTrack.onended = () => {
        if (this.micStream === stream) {
          this.stopMicrophoneTracks();
          this.onStateChange();
        }
      };

      const AudioCtx =
        window.AudioContext ||
        (window as unknown as { webkitAudioContext?: typeof AudioContext })
          .webkitAudioContext;
      if (typeof AudioCtx === 'function') {
        const ctx = new AudioCtx();
        const src = ctx.createMediaStreamSource(stream);
        const analyser = ctx.createAnalyser();
        analyser.fftSize = 256;
        src.connect(analyser);
        this.audioContext = ctx;
        this.audioAnalyser = analyser;
        this.audioSamples = new Uint8Array(new ArrayBuffer(analyser.frequencyBinCount));
      }
      this.onStateChange();
    } catch (err) {
      const name =
        err && typeof err === 'object' && 'name' in err
          ? String((err as { name: unknown }).name)
          : '';
      this.micError =
        name === 'NotAllowedError' || name === 'PermissionDeniedError'
          ? 'Microphone permission was denied. Using simulated Opus audio meter.'
          : 'Could not open microphone device. Using simulated Opus audio meter.';
      this.stopMicrophoneTracks();
      this.onStateChange();
    }
  }

  setMicMuted(muted: boolean): void {
    this.micMuted = muted;
    if (this.micStream) {
      for (const track of this.micStream.getAudioTracks()) {
        track.enabled = !muted;
      }
    }
    if (muted) {
      this.micLevel = 0;
    }
    this.onStateChange();
  }

  setCameraEnabled(enabled: boolean): void {
    this.cameraEnabled = enabled;
    if (this.mediaStream) {
      for (const track of this.mediaStream.getVideoTracks()) {
        track.enabled = enabled;
      }
    }
    this.onStateChange();
  }

  private stopMicrophoneTracks(): void {
    this.micRequestSeq++;
    if (this.micStream) {
      for (const track of this.micStream.getTracks()) {
        track.onended = null;
        try {
          track.stop();
        } catch {
          // Ignore
        }
      }
      this.micStream = null;
    }
    if (this.audioContext) {
      void this.audioContext.close().catch(() => {});
      this.audioContext = null;
    }
    this.audioAnalyser = null;
    this.audioSamples = null;
    this.micLabel = null;
    this.micLevel = 0;
  }

  private sampleMicrophoneLevel(): void {
    if (!this.audioAnalyser || !this.audioSamples || this.micMuted) {
      this.micLevel = 0;
      return;
    }
    this.audioAnalyser.getByteTimeDomainData(this.audioSamples);
    let sumSq = 0;
    for (let i = 0; i < this.audioSamples.length; i++) {
      const v = (this.audioSamples[i] - 128) / 128;
      sumSq += v * v;
    }
    const rms = Math.sqrt(sumSq / this.audioSamples.length);
    this.micLevel = Math.min(100, Math.round(rms * 240));
  }

  getActiveMediaStream(): MediaStream | null {
    return this.mediaStream;
  }

  clearMessages(): void {
    this.sourceError = null;
    this.sourceNotice = null;
    this.onStateChange();
  }

  registerPreviewCanvas(canvas: HTMLCanvasElement): () => void {
    this.previewTargets.add(canvas);
    if (this.syntheticCanvas) {
      this.blitCanvas(this.syntheticCanvas, canvas);
    }
    return () => {
      this.previewTargets.delete(canvas);
    };
  }

  registerSubscriberCanvas(
    subscriberId: string,
    canvas: HTMLCanvasElement
  ): () => void {
    const slot = this.getOrCreateSubscriberSlot(subscriberId);
    slot.targetCanvases.add(canvas);
    if (slot.telemetry.hasFrame) {
      this.blitCanvas(slot.backingCanvas, canvas);
    }
    return () => {
      slot.targetCanvases.delete(canvas);
    };
  }

  getSubscriberTelemetry(subscriberId: string): SubscriberDecoderTelemetry | null {
    const slot = this.subscriberSlots.get(subscriberId);
    return slot ? { ...slot.telemetry } : null;
  }

  /**
   * Switches between Synthetic, Webcam (getUserMedia), and Screen Share (getDisplayMedia).
   * Cleanly stops prior MediaStreamTracks and handles permission denials without throwing.
   */
  async setCaptureSource(nextMode: CaptureSourceMode): Promise<void> {
    if (this.disposed) return;
    if (nextMode === this.sourceMode && (nextMode === 'synthetic' || this.mediaStream)) {
      this.sourceError = null;
      this.onStateChange();
      return;
    }

    this.switchingSource = true;
    this.sourceError = null;
    this.sourceNotice = null;
    this.onStateChange();

    // Always tear down previous live tracks before requesting new source
    this.stopMediaTracks({ keepSourceMode: true });

    if (nextMode === 'synthetic') {
      this.sourceMode = 'synthetic';
      this.captureWidth = 320;
      this.captureHeight = 180;
      this.switchingSource = false;
      if (this.supported) {
        await this.configureEncoder(this.captureWidth, this.captureHeight);
      }
      this.onStateChange();
      return;
    }

    if (
      typeof navigator === 'undefined' ||
      !navigator.mediaDevices ||
      (nextMode === 'webcam' &&
        typeof navigator.mediaDevices.getUserMedia !== 'function') ||
      (nextMode === 'screen' &&
        typeof navigator.mediaDevices.getDisplayMedia !== 'function')
    ) {
      this.sourceMode = 'synthetic';
      this.switchingSource = false;
      this.sourceError = classifyMediaPermissionError(
        { name: 'SecurityError', message: 'navigator.mediaDevices unavailable' },
        nextMode
      );
      this.onStateChange();
      return;
    }

    try {
      const fps = Math.max(8, this.engine.config.fps);
      const stream =
        nextMode === 'webcam'
          ? await navigator.mediaDevices.getUserMedia({
              video: {
                width: { ideal: 640 },
                height: { ideal: 360 },
                frameRate: { ideal: fps, max: 30 },
              },
              audio: false,
            })
          : await navigator.mediaDevices.getDisplayMedia({
              video: {
                width: { ideal: 640 },
                height: { ideal: 360 },
                frameRate: { ideal: fps, max: 30 },
              },
              audio: false,
            });

      if (this.disposed) {
        stream.getTracks().forEach((t) => t.stop());
        return;
      }

      const videoTrack = stream.getVideoTracks()[0];
      if (!videoTrack) {
        stream.getTracks().forEach((t) => t.stop());
        throw new Error('No video track was returned by the capture device.');
      }

      const settings = videoTrack.getSettings?.() ?? {};
      const dims = normalizeEvenDimensions(
        settings.width || 640,
        settings.height || 360,
        640,
        360
      );

      this.mediaStream = stream;
      this.sourceMode = nextMode;
      this.captureWidth = dims.width;
      this.captureHeight = dims.height;
      this.activeTrackLabel =
        videoTrack.label || (nextMode === 'screen' ? 'Screen Share' : 'Webcam');

      videoTrack.onended = () => {
        if (this.mediaStream === stream) {
          this.stopMediaTracks({ keepSourceMode: false });
          this.sourceNotice = `${
            nextMode === 'screen' ? 'Screen sharing' : 'Webcam capture'
          } stopped. Reverted cleanly to Synthetic source.`;
          void this.configureEncoder(320, 180).finally(() => {
            this.onStateChange();
          });
        }
      };

      if (this.supported) {
        await this.configureEncoder(this.captureWidth, this.captureHeight);
      }

      this.startTrackCapturePipeline(stream, videoTrack);
      this.switchingSource = false;
      this.onStateChange();
    } catch (err) {
      this.sourceMode = 'synthetic';
      this.captureWidth = 320;
      this.captureHeight = 180;
      this.switchingSource = false;
      this.sourceError = classifyMediaPermissionError(err, nextMode);
      if (this.supported) {
        await this.configureEncoder(320, 180);
      }
      this.onStateChange();
    }
  }

  /**
   * Stops every active MediaStreamTrack immediately (called on End Stream,
   * Graceful Finish, Abort Publication, source switch, or unmount).
   */
  stopMediaTracks(options?: { keepSourceMode?: boolean; notice?: string }): void {
    this.trackReaderAbort = true;
    if (this.trackReader) {
      void this.trackReader.cancel().catch(() => {});
      this.trackReader = null;
    }

    if (this.mediaStream) {
      for (const track of this.mediaStream.getTracks()) {
        track.onended = null;
        try {
          track.stop();
        } catch {
          // Ignore already-stopped track errors
        }
      }
      this.mediaStream = null;
    }

    if (this.captureVideoEl) {
      try {
        this.captureVideoEl.pause();
        this.captureVideoEl.srcObject = null;
      } catch {
        // Ignore cleanup errors
      }
      this.captureVideoEl = null;
    }

    this.activeTrackLabel = null;
    this.stopMicrophoneTracks();
    this.cameraEnabled = true;
    if (!options?.keepSourceMode) {
      this.sourceMode = 'synthetic';
      this.captureWidth = 320;
      this.captureHeight = 180;
    }
    if (options?.notice) {
      this.sourceNotice = options.notice;
    }
    this.onStateChange();
  }

  /**
   * Executes a single frame capture + real WebCodecs encode step (used by the
   * Workbench "Step" button when paused).
   */
  stepSingleFrame(): void {
    if (!this.supported || !this.encoderReady) {
      this.engine.step();
      this.onStateChange();
      return;
    }
    const framePeriodMs = Math.round(1000 / Math.max(1, this.engine.config.fps));
    const prevStatus = this.engine.status;
    if (prevStatus === 'Paused') {
      this.engine.status = 'Running';
    }
    this.engine.advanceMediaClock(framePeriodMs);
    this.captureAndEncodeOneFrame(true);
    if (prevStatus === 'Paused') {
      this.engine.status = 'Paused';
    }
    this.onStateChange();
  }

  /**
   * Syncs WebCodecs encoder pacing / bitrate when FPS or ABR changes.
   */
  notifyConfigUpdated(): void {
    if (this.disposed) return;
    if (this.timerId !== null) {
      this.startLoop();
    }
    if (this.supported && this.encoder && this.encoder.state === 'configured' && this.activeEncoderConfig) {
      const targetKbps = VIDEO_RENDITIONS[this.engine.snapshot().activeRendition].targetBitrateKbps;
      const desiredBitrate = Math.max(150_000, targetKbps * 1000);
      const desiredFps = Math.max(1, Math.round(this.engine.config.fps));
      if (
        this.activeEncoderConfig.bitrate !== desiredBitrate ||
        this.activeEncoderConfig.framerate !== desiredFps
      ) {
        const nextCfg: VideoEncoderConfig = {
          ...this.activeEncoderConfig,
          bitrate: desiredBitrate,
          framerate: desiredFps,
        };
        try {
          this.encoder.configure(nextCfg);
          this.activeEncoderConfig = nextCfg;
        } catch {
          // Non-fatal if codec doesn't allow live reconfigure
        }
      }
    }
  }

  private async configureEncoder(width: number, height: number): Promise<void> {
    if (!this.supported) return;
    const epoch = ++this.encoderEpoch;
    this.closeEncoder();

    const dims = normalizeEvenDimensions(width, height, 640, 360);
    const targetKbps =
      VIDEO_RENDITIONS[this.engine.snapshot().activeRendition].targetBitrateKbps;
    const negotiated = await negotiateVideoEncoderConfig(
      {
        width: dims.width,
        height: dims.height,
        bitrate: targetKbps * 1000,
        framerate: this.engine.config.fps,
      },
      (cfg) => VideoEncoder.isConfigSupported(cfg)
    );

    if (this.disposed || epoch !== this.encoderEpoch) return;

    if (!negotiated) {
      this.supported = false;
      this.activeCodec = null;
      this.encoderReady = false;
      this.onStateChange();
      return;
    }

    try {
      const encoder = new VideoEncoder({
        output: (chunk, metadata) => {
          if (this.disposed || epoch !== this.encoderEpoch) return;
          this.handleEncodedChunkOutput(chunk, metadata);
        },
        error: () => {
          if (this.disposed || epoch !== this.encoderEpoch) return;
          this.encoderReady = false;
        },
      });
      encoder.configure(negotiated.config);
      this.encoder = encoder;
      this.activeCodec = negotiated.codec;
      this.activeEncoderConfig = negotiated.config;
      this.captureWidth = dims.width;
      this.captureHeight = dims.height;
      this.encoderReady = true;
      this.hasEncodedOnCurrentEncoder = false;
      this.latestDecoderConfig = null;
      this.pendingIntents = [];
      this.onStateChange();
    } catch {
      this.supported = false;
      this.activeCodec = null;
      this.encoderReady = false;
      this.onStateChange();
    }
  }

  private closeEncoder(): void {
    this.encoderReady = false;
    if (this.encoder) {
      try {
        if (this.encoder.state !== 'closed') {
          this.encoder.close();
        }
      } catch {
        // Ignore close errors
      }
      this.encoder = null;
    }
  }

  private startLoop(): void {
    this.stopLoop();
    const intervalMs = Math.max(
      40,
      Math.round(1000 / Math.max(1, this.engine.config.fps))
    );
    this.lastClockTickAt = performance.now();

    this.timerId = window.setInterval(() => {
      if (this.disposed) return;
      if (this.engine.status !== 'Running') return;

      const now = performance.now();
      const deltaMs = Math.min(250, Math.max(16, now - this.lastClockTickAt));
      this.lastClockTickAt = now;

      if (!this.supported) {
        this.engine.step();
        this.onStateChange();
        return;
      }

      this.sampleMicrophoneLevel();
      this.engine.advanceMediaClock(deltaMs);

      if (this.sourceMode === 'synthetic') {
        this.captureAndEncodeOneFrame(false);
      } else if (!this.trackReader && this.captureVideoEl) {
        this.captureAndEncodeOneFrame(false);
      }

      this.onStateChange();
    }, intervalMs);
  }

  private stopLoop(): void {
    if (this.timerId !== null) {
      window.clearInterval(this.timerId);
      this.timerId = null;
    }
  }

  private startTrackCapturePipeline(
    stream: MediaStream,
    track: MediaStreamTrack
  ): void {
    // Prefer MediaStreamTrackProcessor when available (Chromium WebCodecs)
    const ProcessorCtor = (
      window as unknown as {
        MediaStreamTrackProcessor?: MediaStreamTrackProcessorCtor;
      }
    ).MediaStreamTrackProcessor;

    if (typeof ProcessorCtor === 'function') {
      this.trackReaderAbort = false;
      try {
        const processor = new ProcessorCtor({ track });
        const reader = processor.readable.getReader();
        this.trackReader = reader;

        const pump = async () => {
          try {
            while (!this.trackReaderAbort && !this.disposed) {
              const { value: frame, done } = await reader.read();
              if (done || !frame) break;

              if (this.engine.status !== 'Running' || !this.encoderReady) {
                frame.close();
                continue;
              }

              const now = performance.now();
              const minPeriodMs = 1000 / Math.max(1, this.engine.config.fps);
              if (now - this.lastTrackEncodeAt < minPeriodMs * 0.8) {
                frame.close();
                continue;
              }
              this.lastTrackEncodeAt = now;
              this.encodeRawVideoFrame(frame);
            }
          } catch {
            // Reader cancelled or track stopped cleanly
          }
        };
        void pump();
        return;
      } catch {
        this.trackReader = null;
      }
    }

    // Fallback: hidden <video> + requestVideoFrameCallback / timer VideoFrame capture
    if (typeof document !== 'undefined') {
      const video = document.createElement('video');
      video.muted = true;
      video.playsInline = true;
      video.autoplay = true;
      video.srcObject = stream;
      this.captureVideoEl = video;
      void video.play().catch(() => {});

      const rvfc = (
        video as HTMLVideoElement & {
          requestVideoFrameCallback?: (cb: () => void) => number;
        }
      ).requestVideoFrameCallback;

      if (typeof rvfc === 'function') {
        const onVideoFrame = () => {
          if (this.disposed || this.captureVideoEl !== video) return;
          if (
            this.engine.status === 'Running' &&
            this.encoderReady &&
            video.readyState >= 2
          ) {
            const now = performance.now();
            const minPeriodMs = 1000 / Math.max(1, this.engine.config.fps);
            if (now - this.lastTrackEncodeAt >= minPeriodMs * 0.8) {
              this.lastTrackEncodeAt = now;
              try {
                const vf = new VideoFrame(video, {
                  timestamp: Math.round(this.engine.nowMs * 1000),
                });
                this.encodeRawVideoFrame(vf);
              } catch {
                // Ignore transient unready video frame
              }
            }
          }
          rvfc.call(video, onVideoFrame);
        };
        rvfc.call(video, onVideoFrame);
      }
    }
  }

  private captureAndEncodeOneFrame(bypassOverload: boolean): void {
    if (!this.encoderReady || !this.encoder) return;

    let frame: VideoFrame | null = null;
    try {
      if (this.sourceMode === 'synthetic') {
        if (!this.syntheticCanvas) return;
        const ctx = this.syntheticCanvas.getContext('2d');
        if (!ctx) return;
        paintSyntheticTestCard(
          ctx,
          this.syntheticCanvas.width,
          this.syntheticCanvas.height,
          this.syntheticFrameCounter++,
          this.engine.nowMs
        );
        for (const target of this.previewTargets) {
          this.blitCanvas(this.syntheticCanvas, target);
        }
        frame = new VideoFrame(this.syntheticCanvas, {
          timestamp: Math.round(this.engine.nowMs * 1000),
        });
      } else if (this.captureVideoEl && this.captureVideoEl.readyState >= 2) {
        frame = new VideoFrame(this.captureVideoEl, {
          timestamp: Math.round(this.engine.nowMs * 1000),
        });
      }
    } catch {
      frame?.close();
      return;
    }

    if (frame) {
      this.encodeRawVideoFrame(frame, bypassOverload);
    }
  }

  private encodeRawVideoFrame(
    frame: VideoFrame,
    bypassOverload = false
  ): void {
    if (!this.encoder || !this.encoderReady || this.encoder.state !== 'configured') {
      frame.close();
      return;
    }

    // Mirror bounded raw frame queue / simulated encoder overload
    // Allow normal AV1 lookahead depth (~4-6 frames) without false drops unless overloaded
    this.overloadCounter += 1;
    const simulatedDrop =
      !bypassOverload &&
      this.engine.config.encoderOverload &&
      this.overloadCounter % 3 !== 0;
    const backpressureLimit = Math.max(8, this.engine.config.rawQueueCapacity * 2);

    if (simulatedDrop || this.encoder.encodeQueueSize >= backpressureLimit) {
      frame.close();
      this.engine.recordDroppedRawFrame();
      return;
    }

    try {
      // Handle dynamic source resolution changes (e.g. window resize during screen share)
      const frameDims = normalizeEvenDimensions(
        frame.displayWidth || frame.codedWidth || this.captureWidth,
        frame.displayHeight || frame.codedHeight || this.captureHeight,
        640,
        360
      );
      if (
        frameDims.width !== this.captureWidth ||
        frameDims.height !== this.captureHeight
      ) {
        this.captureWidth = frameDims.width;
        this.captureHeight = frameDims.height;
        frame.close();
        void this.configureEncoder(frameDims.width, frameDims.height);
        return;
      }

      const decision = this.engine.prepareRealFrameForEncode({
        forceInitialKey: !this.hasEncodedOnCurrentEncoder,
      });
      const keyFrame = decision.shouldForceKeyframe || decision.isPeriodic;
      const timestampUs = Math.max(0, Math.round(frame.timestamp));

      this.pendingIntents.push({
        timestampUs,
        captureSeq: decision.captureSeq,
        timestampMs: decision.timestampMs,
        isForcedKeyframe: decision.shouldForceKeyframe,
        width: this.captureWidth,
        height: this.captureHeight,
      });
      if (this.pendingIntents.length > 32) {
        this.pendingIntents.shift();
      }

      this.hasEncodedOnCurrentEncoder = true;
      this.encoder.encode(frame, { keyFrame });
    } catch {
      // Ignore transient encoder errors
    } finally {
      frame.close();
    }
  }

  private handleEncodedChunkOutput(
    chunk: EncodedVideoChunk,
    metadata?: EncodedVideoChunkMetadata
  ): void {
    const data = new Uint8Array(chunk.byteLength);
    chunk.copyTo(data);

    if (metadata?.decoderConfig) {
      this.latestDecoderConfig = metadata.decoderConfig;
    }

    let intentIdx = this.pendingIntents.findIndex(
      (item) => item.timestampUs === chunk.timestamp
    );
    if (intentIdx < 0 && this.pendingIntents.length > 0) {
      intentIdx = 0;
    }
    const intent =
      intentIdx >= 0 ? this.pendingIntents.splice(intentIdx, 1)[0] : null;

    const codec = this.activeCodec ?? 'vp8';
    const width = intent?.width ?? this.captureWidth;
    const height = intent?.height ?? this.captureHeight;
    const captureSeq = intent?.captureSeq ?? this.encodedRealChunks;
    const timestampMs = intent?.timestampMs ?? Math.round(this.engine.nowMs);
    const isForcedKeyframe =
      chunk.type === 'key' && Boolean(intent?.isForcedKeyframe);

    this.encodedRealChunks += 1;
    this.lastChunkBytes = data.byteLength;
    this.lastChunkType = chunk.type;

    const decoderConfig: VideoDecoderConfig = metadata?.decoderConfig ??
      this.latestDecoderConfig ?? {
        codec,
        codedWidth: width,
        codedHeight: height,
      };

    this.engine.ingestRealEncodedChunk({
      data,
      type: chunk.type,
      timestampUs: chunk.timestamp,
      durationUs: chunk.duration ?? undefined,
      codec,
      width,
      height,
      captureSeq,
      timestampMs,
      isForcedKeyframe,
      decoderConfig,
    });

    this.onStateChange();
  }

  // --- Per-Subscriber Dedicated VideoDecoder + Canvas Management ---

  private getOrCreateSubscriberSlot(subscriberId: string): SubscriberDecoderSlot {
    let slot = this.subscriberSlots.get(subscriberId);
    if (slot) return slot;

    const backingCanvas =
      typeof document !== 'undefined'
        ? document.createElement('canvas')
        : ({} as HTMLCanvasElement);
    if (typeof document !== 'undefined') {
      backingCanvas.width = this.captureWidth;
      backingCanvas.height = this.captureHeight;
    }

    slot = {
      subscriberId,
      decoder: null,
      configuredSignature: null,
      hasDecodedKey: false,
      backingCanvas,
      targetCanvases: new Set(),
      telemetry: {
        subscriberId,
        codec: null,
        decodedFrames: 0,
        width: this.captureWidth,
        height: this.captureHeight,
        lastChunkBytes: 0,
        lastChunkType: null,
        hasFrame: false,
      },
    };
    this.subscriberSlots.set(subscriberId, slot);
    return slot;
  }

  private deliverToSubscriberDecoder(
    subscriberId: string,
    obj: MediaObject
  ): void {
    if (!this.supported || !obj.wirePacket || !obj.codec) {
      return;
    }

    const slot = this.getOrCreateSubscriberSlot(subscriberId);

    // Unpack the 26-byte MediaObject wire format before decoding
    let unpacked: UnpackedMediaObjectPacket;
    try {
      unpacked = unpackMediaObjectWirePacket(obj.wirePacket);
    } catch {
      return;
    }

    const chunkType: 'key' | 'delta' = unpacked.header.randomAccess
      ? 'key'
      : 'delta';

    const decConfig: VideoDecoderConfig = obj.decoderConfig ?? {
      codec: obj.codec,
      codedWidth: obj.codedWidth ?? this.captureWidth,
      codedHeight: obj.codedHeight ?? this.captureHeight,
    };

    const descBytes =
      decConfig.description instanceof ArrayBuffer
        ? decConfig.description.byteLength
        : ArrayBuffer.isView(decConfig.description)
        ? decConfig.description.byteLength
        : 0;
    const signature = `${decConfig.codec}:${decConfig.codedWidth ?? 0}x${
      decConfig.codedHeight ?? 0
    }:${descBytes}`;

    const needsConfigure =
      !slot.decoder ||
      slot.decoder.state === 'closed' ||
      slot.decoder.state === 'unconfigured' ||
      slot.configuredSignature !== signature;

    if (needsConfigure) {
      // Wait for a random-access keyframe before configuring a fresh or changed VideoDecoder
      if (chunkType !== 'key') {
        return;
      }
      this.recreateSlotDecoder(slot, decConfig, signature);
    }

    if (!slot.decoder || slot.decoder.state !== 'configured') {
      return;
    }

    if (!slot.hasDecodedKey && chunkType !== 'key') {
      return;
    }

    try {
      const encodedChunk = new EncodedVideoChunk({
        type: chunkType,
        timestamp: obj.chunkTimestampUs ?? obj.timestampMs * 1000,
        duration: obj.chunkDurationUs,
        data: unpacked.payload,
      });
      if (chunkType === 'key') {
        slot.hasDecodedKey = true;
      }
      slot.telemetry.codec = decConfig.codec;
      slot.telemetry.lastChunkBytes = unpacked.payload.byteLength;
      slot.telemetry.lastChunkType = chunkType;
      slot.decoder.decode(encodedChunk);
    } catch {
      // Force clean keyframe resync on any WebCodecs decode error
      slot.hasDecodedKey = false;
    }
  }

  private recreateSlotDecoder(
    slot: SubscriberDecoderSlot,
    config: VideoDecoderConfig,
    signature: string
  ): void {
    if (slot.decoder) {
      try {
        if (slot.decoder.state !== 'closed') {
          slot.decoder.close();
        }
      } catch {
        // Ignore close errors
      }
    }

    try {
      const decoder = new VideoDecoder({
        output: (frame) => {
          try {
            const w = frame.displayWidth || frame.codedWidth || 320;
            const h = frame.displayHeight || frame.codedHeight || 180;
            if (
              slot.backingCanvas.width !== w ||
              slot.backingCanvas.height !== h
            ) {
              slot.backingCanvas.width = w;
              slot.backingCanvas.height = h;
            }
            const ctx = slot.backingCanvas.getContext('2d');
            if (ctx) {
              ctx.drawImage(frame, 0, 0, w, h);
            }
            slot.telemetry.decodedFrames += 1;
            slot.telemetry.width = w;
            slot.telemetry.height = h;
            slot.telemetry.hasFrame = true;

            for (const target of slot.targetCanvases) {
              this.blitCanvas(slot.backingCanvas, target);
            }
          } finally {
            frame.close();
          }
        },
        error: () => {
          slot.hasDecodedKey = false;
          slot.configuredSignature = null;
        },
      });
      decoder.configure(config);
      slot.decoder = decoder;
      slot.configuredSignature = signature;
      slot.hasDecodedKey = false;
    } catch {
      slot.decoder = null;
      slot.configuredSignature = null;
    }
  }

  private resetSubscriberDecoderKeyState(subscriberId: string): void {
    const slot = this.subscriberSlots.get(subscriberId);
    if (!slot) return;
    slot.hasDecodedKey = false;
  }

  private destroySubscriberDecoder(subscriberId: string): void {
    const slot = this.subscriberSlots.get(subscriberId);
    if (!slot) return;
    if (slot.decoder) {
      try {
        if (slot.decoder.state !== 'closed') {
          slot.decoder.close();
        }
      } catch {
        // Ignore
      }
    }
    slot.decoder = null;
    slot.configuredSignature = null;
    slot.hasDecodedKey = false;
  }

  private resetAllSubscriberDecoders(): void {
    for (const slot of this.subscriberSlots.values()) {
      if (slot.decoder) {
        try {
          if (slot.decoder.state !== 'closed') {
            slot.decoder.close();
          }
        } catch {
          // Ignore
        }
      }
      slot.decoder = null;
      slot.configuredSignature = null;
      slot.hasDecodedKey = false;
      slot.telemetry.decodedFrames = 0;
      slot.telemetry.hasFrame = false;
    }
  }

  private blitCanvas(
    source: HTMLCanvasElement,
    target: HTMLCanvasElement
  ): void {
    const ctx = target.getContext('2d');
    if (!ctx || !source.width || !source.height) return;
    ctx.drawImage(source, 0, 0, target.width, target.height);
  }
}
