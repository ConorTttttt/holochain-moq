/// <reference lib="webworker" />

import { WatchTelemetryCollector } from '../engine/watchTelemetry';
import {
  AV1_CODEC, DECODER_QUEUE_LIMIT, readVideoMessage,
  type VideoWorkerInput, type VideoWorkerOutput,
} from './watchVideoProtocol';

const scope = self as unknown as DedicatedWorkerGlobalScope;
const send = (message: VideoWorkerOutput) => scope.postMessage(message);
const MAX_DECODED_FRAME_AGE_MS = 250;
const MAX_AUDIO_HOLD_MS = 150;
const MAX_INPUTS_WITHOUT_OUTPUT = 32;
const MAX_STAGED_CHUNKS = 3;

let canvas: OffscreenCanvas;
let context: OffscreenCanvasRenderingContext2D;
let telemetry: WatchTelemetryCollector;
let decoder: VideoDecoder | undefined;
let config: VideoDecoderConfig;
let generation = 0;
let epoch = 0;
let rendered = false;
let decoderErrors = 0;
let pendingInputs = 0;
type MediaMessage = Extract<NonNullable<ReturnType<typeof readVideoMessage>>, { type: 'media' }>;
const staged: MediaMessage[] = [];

interface PendingFrame {
  frame: VideoFrame;
  decodedAt: number;
}

let latest: PendingFrame | undefined;
let candidate: PendingFrame | undefined;
let raf: number | undefined;
let holdTimer: ReturnType<typeof setTimeout> | undefined;
let offeredId: number | undefined;
let nextOffer = 0;
let holdDeadline: number | undefined;

function drop(pending: PendingFrame | undefined) {
  if (!pending) return;
  pending.frame.close();
  telemetry.onFrameDroppedBeforeRender();
}

function resetDecoder() {
  const previous = decoder;
  decoder = undefined;
  if (previous && previous.state !== 'closed') previous.close();
  pendingInputs = 0;
  staged.length = 0;
  if (raf !== undefined) scope.cancelAnimationFrame(raf);
  raf = undefined;
  clearTimeout(holdTimer);
  holdTimer = undefined;
  drop(latest);
  drop(candidate);
  latest = candidate = undefined;
  // Keep an outstanding offer's credit until the window replies, even across epochs.
  holdDeadline = undefined;
  telemetry.onWaitingForKeyframe();
}

function schedule() {
  if (offeredId !== undefined || holdTimer !== undefined || raf !== undefined || !(candidate || latest)) return;
  raf = scope.requestAnimationFrame(() => {
    raf = undefined;
    if (!candidate) {
      candidate = latest;
      latest = undefined;
    }
    if (!candidate) return;
    if (performance.now() - candidate.decodedAt > MAX_DECODED_FRAME_AGE_MS) {
      drop(candidate);
      candidate = undefined;
      holdDeadline = undefined;
      schedule();
      return;
    }
    offeredId = ++nextOffer;
    send({ type: 'offer', generation, id: offeredId, epoch, timestampMs: candidate.frame.timestamp / 1000 });
  });
}

function present(id: number, decision: Extract<VideoWorkerInput, { type: 'decision' }>['action']) {
  if (offeredId !== id) return;
  offeredId = undefined;
  const pending = candidate;
  if (!pending) {
    schedule();
    return;
  }
  const now = performance.now();
  const expired = now - pending.decodedAt > MAX_DECODED_FRAME_AGE_MS;
  if (!expired && decision.action === 'hold') {
    holdDeadline ??= now + MAX_AUDIO_HOLD_MS;
    const delay = Math.min(decision.holdMs, holdDeadline - now);
    if (delay > 0) {
      holdTimer = setTimeout(() => {
        holdTimer = undefined;
        schedule();
      }, delay);
      return;
    }
  }

  candidate = undefined;
  holdDeadline = undefined;
  if (expired || decision.action !== 'present') {
    drop(pending);
  } else {
    const { frame } = pending;
    try {
      const width = frame.displayWidth;
      const height = frame.displayHeight;
      if (canvas.width !== width) canvas.width = width;
      if (canvas.height !== height) canvas.height = height;
      context.drawImage(frame, 0, 0, width, height);
      const drawnAt = performance.timeOrigin + performance.now();
      telemetry.onFrameRendered(frame.timestamp, width, height);
      send({ type: 'rendered', generation, epoch, timestampMs: frame.timestamp / 1000, drawnAt });
      if (!rendered) {
        rendered = true;
        report();
      }
    } finally {
      frame.close();
    }
  }
  schedule();
}

function recover(failed: VideoDecoder) {
  if (decoder !== failed) return;
  telemetry.onDecoderError();
  resetDecoder();
  if (++decoderErrors >= 3) {
    send({ type: 'fatal', reason: 'Repeated decoder errors' });
  } else {
    send({ type: 'status', generation, status: 'Worker decoder recovering (waiting for keyframe)' });
  }
}

function decode(data: ArrayBuffer, arrival: number) {
  const message = readVideoMessage(data);
  if (!message) return;
  if (message.type === 'epoch') {
    resetDecoder();
    epoch = message.epoch;
    telemetry.onEpochStarted(epoch);
    return;
  }

  const { timestampMs, isKey } = message;
  const receipt = arrival - performance.timeOrigin;
  telemetry.onChunkReceived(timestampMs, receipt);
  if (message.epoch !== epoch) {
    telemetry.onDiscardedOldEpoch();
    return;
  }

  if (decoder && staged.length) drain(decoder);

  // Absorb a short delivery burst before dropping a reference and resetting the GOP.
  if (decoder && (staged.length >= MAX_STAGED_CHUNKS || pendingInputs >= MAX_INPUTS_WITHOUT_OUTPUT)) {
    resetDecoder();
    send({ type: 'status', generation, status: 'Worker decoder overloaded (waiting for keyframe)' });
  }
  if (!decoder && !isKey) {
    telemetry.onDiscardedWaitingForKeyframe();
    return;
  }

  if (!decoder) {
    const next = new VideoDecoder({
      output(frame) {
        if (next !== decoder) {
          frame.close();
          return;
        }
        pendingInputs = Math.max(0, pendingInputs - 1);
        decoderErrors = 0;
        telemetry.onFrameDecoded(frame.timestamp, frame.displayWidth, frame.displayHeight);
        drop(latest);
        latest = { frame, decodedAt: performance.now() };
        schedule();
        drain(next);
      },
      error() { recover(next); },
    });
    decoder = next;
    next.addEventListener('dequeue', () => drain(next));
    next.configure(config);
  }
  staged.push(message);
  drain(decoder);
}

function drain(current: VideoDecoder) {
  try {
    while (decoder === current && current.decodeQueueSize < DECODER_QUEUE_LIMIT &&
           pendingInputs < MAX_INPUTS_WITHOUT_OUTPUT && staged.length) {
      const { isKey, timestampMs, payload } = staged.shift()!;
      current.decode(new EncodedVideoChunk({
        type: isKey ? 'key' : 'delta', timestamp: timestampMs * 1000, data: payload,
      }));
      pendingInputs++;
      telemetry.onDecoderInput(isKey);
    }
  } catch {
    recover(current);
  }
}

function report() {
  send({ type: 'telemetry', generation, report: telemetry.buildReport() });
}

async function init(message: Extract<VideoWorkerInput, { type: 'init' }>) {
  canvas = message.canvas;
  const ctx = canvas.getContext('2d', { alpha: false });
  if (!ctx || typeof scope.requestAnimationFrame !== 'function' ||
      typeof VideoDecoder !== 'function' || typeof EncodedVideoChunk !== 'function') {
    throw new Error('Worker WebCodecs or OffscreenCanvas unavailable');
  }
  context = ctx;
  canvas.addEventListener('contextlost', () => send({ type: 'fatal', reason: 'OffscreenCanvas context lost' }));

  config = { codec: AV1_CODEC, optimizeForLatency: true };
  let hardwarePreferenceSupported: boolean | null = null;
  if (typeof VideoDecoder.isConfigSupported === 'function') {
    if (!(await VideoDecoder.isConfigSupported(config)).supported) {
      config = { codec: AV1_CODEC };
      if (!(await VideoDecoder.isConfigSupported(config)).supported) throw new Error('Worker AV1 unavailable');
    }
    try {
      const hardware = await VideoDecoder.isConfigSupported({ ...config, hardwareAcceleration: 'prefer-hardware' });
      if (!hardware.supported) hardwarePreferenceSupported = false;
      else if (hardware.config?.hardwareAcceleration === 'prefer-hardware') hardwarePreferenceSupported = true;
    } catch {
      // Support for the hardware preference is optional.
    }
  }

  telemetry = new WatchTelemetryCollector({ isRefreshRecovery: message.isRefreshRecovery });
  setInterval(report, 1000);
  send({ type: 'ready', capabilities: { hardwarePreferenceSupported, webGpuExposed: 'gpu' in scope.navigator } });
}

scope.onmessage = ({ data }: MessageEvent<VideoWorkerInput>) => {
  try {
    switch (data.type) {
      case 'dispose':
        if (telemetry) resetDecoder();
        send({ type: 'disposed' });
        scope.close();
        break;
      case 'init':
        void init(data).catch((error) => send({ type: 'fatal', reason: String(error) }));
        break;
      case 'reset':
        generation = data.generation;
        resetDecoder();
        if (data.newSocket) {
          epoch = 0;
          telemetry.onEpochStarted(epoch);
        }
        break;
      case 'packet':
        try {
          if (data.generation === generation) decode(data.data, data.receivedAt);
        } finally {
          send({ type: 'consumed' });
        }
        break;
      case 'decision':
        present(data.id, data.action);
        break;
    }
  } catch (error) {
    send({ type: 'fatal', reason: String(error) });
  }
};
