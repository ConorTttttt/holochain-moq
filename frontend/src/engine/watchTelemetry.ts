/**
 * Browser-side watch rendering telemetry collector for `watchVideo.ts`.
 *
 * Uses a monotonic clock (`performance.now()`, injectable for tests) to measure:
 *  - Encoded chunks received over WebSocket
 *  - Decoder inputs submitted to WebCodecs `VideoDecoder`
 *  - Successfully decoded frames (`VideoDecoder.output`)
 *  - Frames drawn/submitted for rendering (`drawImage` on Canvas2D)
 *  - Effective video dimensions (`displayWidth` x `displayHeight`)
 *  - Decoder errors, keyframe waiting, old-epoch discards, and render backlog
 *  - First decoded frame, first rendered frame, and refresh recovery duration
 */

import type { BrowserTelemetryReport } from '../api/types';

interface TimingEntry {
  tsMs: number;
  recvMs: number;
  decodedMs: number | null;
  renderedMs: number | null;
}

const TIMING_RING_CAPACITY = 256;

export class WatchTelemetryCollector {
  private readonly now: () => number;
  private readonly isRefreshRecovery: boolean;
  private startedAtMs: number;
  private seq = 0;
  private epoch = 0;
  private chunksReceived = 0;
  private decoderInputs = 0;
  private framesDecoded = 0;
  private framesRendered = 0;
  private droppedBeforeRender = 0;
  private decoderErrors = 0;
  private waitingForKeyframe = true;
  private discardedWaitingForKeyframe = 0;
  private discardedOldEpoch = 0;
  private renderBacklog = 0;
  private width = 0;
  private height = 0;
  private firstDecodedAtMs: number | null = null;
  private lastDecodedAtMs: number | null = null;
  private firstRenderedAtMs: number | null = null;
  private lastRenderedAtMs: number | null = null;
  private ring: TimingEntry[] = [];

  constructor(options?: { now?: () => number; isRefreshRecovery?: boolean }) {
    this.now =
      options?.now ??
      (() => (typeof performance !== 'undefined' ? performance.now() : Date.now()));
    this.isRefreshRecovery = options?.isRefreshRecovery ?? false;
    this.startedAtMs = this.now();
  }

  private findEntry(tsMs: number): TimingEntry | undefined {
    for (let i = this.ring.length - 1; i >= 0; i--) {
      if (this.ring[i].tsMs === tsMs) return this.ring[i];
    }
    return undefined;
  }

  onEpochStarted(epoch: number): void {
    this.epoch = epoch;
    this.waitingForKeyframe = true;
  }

  onChunkReceived(tsMs: number, receivedAt = this.now()): void {
    this.chunksReceived++;
    if (this.ring.length >= TIMING_RING_CAPACITY) this.ring.shift();
    this.ring.push({ tsMs, recvMs: receivedAt, decodedMs: null, renderedMs: null });
  }

  onDiscardedOldEpoch(): void {
    this.discardedOldEpoch++;
  }

  onDiscardedWaitingForKeyframe(): void {
    this.discardedWaitingForKeyframe++;
    this.waitingForKeyframe = true;
  }

  onDecoderInput(isKey: boolean): void {
    this.decoderInputs++;
    if (isKey) this.waitingForKeyframe = false;
  }

  onWaitingForKeyframe(): void {
    this.waitingForKeyframe = true;
  }

  onDecoderError(): void {
    this.decoderErrors++;
    this.waitingForKeyframe = true;
  }

  onFrameDecoded(timestampUs: number, width: number, height: number): void {
    const t = this.now();
    this.framesDecoded++;
    if (width > 0 && height > 0) {
      this.width = width;
      this.height = height;
    }
    if (this.firstDecodedAtMs === null) this.firstDecodedAtMs = t;
    this.lastDecodedAtMs = t;
    this.renderBacklog++;
    const entry = this.findEntry(Math.round(timestampUs / 1000));
    if (entry && entry.decodedMs === null) entry.decodedMs = t;
  }

  onFrameDroppedBeforeRender(): void {
    this.droppedBeforeRender++;
    this.renderBacklog = Math.max(0, this.renderBacklog - 1);
  }

  onFrameRendered(timestampUs: number, width: number, height: number): void {
    const t = this.now();
    this.framesRendered++;
    if (width > 0 && height > 0) {
      this.width = width;
      this.height = height;
    }
    if (this.firstRenderedAtMs === null) this.firstRenderedAtMs = t;
    this.lastRenderedAtMs = t;
    this.renderBacklog = Math.max(0, this.renderBacklog - 1);
    const entry = this.findEntry(Math.round(timestampUs / 1000));
    if (entry && entry.renderedMs === null) entry.renderedMs = t;
  }

  buildReport(wsGeneration: number | null = null): BrowserTelemetryReport {
    const rate = (n: number, first: number | null, last: number | null): number | null => {
      if (n <= 1 || first === null || last === null || last <= first) return null;
      return ((n - 1) * 1000) / (last - first);
    };
    const decodeDurations: number[] = [];
    const renderDelays: number[] = [];
    for (const e of this.ring) {
      if (e.decodedMs !== null) decodeDurations.push(e.decodedMs - e.recvMs);
      if (e.decodedMs !== null && e.renderedMs !== null) {
        renderDelays.push(e.renderedMs - e.decodedMs);
      }
    }
    const avg = (arr: number[]): number | null =>
      arr.length > 0 ? arr.reduce((a, b) => a + b, 0) / arr.length : null;

    const perf = globalThis.performance as unknown as {
      memory?: { usedJSHeapSize?: number; jsHeapSizeLimit?: number };
    };
    const jsHeapUsedMb =
      typeof perf?.memory?.usedJSHeapSize === 'number'
        ? perf.memory.usedJSHeapSize / 1048576
        : null;
    const jsHeapLimitMb =
      typeof perf?.memory?.jsHeapSizeLimit === 'number'
        ? perf.memory.jsHeapSizeLimit / 1048576
        : null;
    const hardwareConcurrency =
      typeof navigator !== 'undefined' && typeof navigator.hardwareConcurrency === 'number'
        ? navigator.hardwareConcurrency
        : null;

    const firstDecodedMs =
      this.firstDecodedAtMs !== null ? this.firstDecodedAtMs - this.startedAtMs : null;
    const firstRenderedMs =
      this.firstRenderedAtMs !== null ? this.firstRenderedAtMs - this.startedAtMs : null;

    return {
      seq: ++this.seq,
      ws_generation: wsGeneration,
      epoch: this.epoch,
      chunks_received: this.chunksReceived,
      decoder_inputs: this.decoderInputs,
      frames_decoded: this.framesDecoded,
      frames_rendered: this.framesRendered,
      dropped_before_render: this.droppedBeforeRender,
      decoder_errors: this.decoderErrors,
      waiting_for_keyframe: this.waitingForKeyframe,
      discarded_waiting_for_keyframe: this.discardedWaitingForKeyframe,
      discarded_old_epoch: this.discardedOldEpoch,
      render_backlog: this.renderBacklog,
      width: this.width,
      height: this.height,
      decode_fps: rate(this.framesDecoded, this.firstDecodedAtMs, this.lastDecodedAtMs),
      render_fps: rate(this.framesRendered, this.firstRenderedAtMs, this.lastRenderedAtMs),
      first_decoded_ms: firstDecodedMs,
      first_rendered_ms: firstRenderedMs,
      refresh_recovery_ms: this.isRefreshRecovery ? firstRenderedMs : null,
      avg_decode_ms: avg(decodeDurations),
      avg_render_delay_ms: avg(renderDelays),
      js_heap_used_mb: jsHeapUsedMb,
      js_heap_limit_mb: jsHeapLimitMb,
      hardware_concurrency: hardwareConcurrency,
    };
  }
}
