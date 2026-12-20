import type { VideoPresentationAction } from '../audio/avSync';
import type { BrowserTelemetryReport } from './types';
import {
  WORKER_INPUT_LIMIT,
  type VideoWorkerCapabilities, type VideoWorkerInput, type VideoWorkerOutput,
} from './watchVideoProtocol';

export interface ExperimentalWatchVideo {
  canvas: HTMLCanvasElement;
  evaluateVideoFrame: (timestampMs: number, epoch: number) => VideoPresentationAction;
  onPresented?: (timestampMs: number, epoch: number, drawnAt: number) => void;
  onFallback?: (reason: string) => void;
  onCapabilities?: (capabilities: VideoWorkerCapabilities) => void;
}

export function openWatchVideoWorker(options: ExperimentalWatchVideo, callbacks: {
  isCurrent: () => boolean;
  isRefreshRecovery?: boolean;
  onReady: () => void;
  onFailure: () => void;
  onStatus: (status: string) => void;
  onFrame: () => void;
  onTelemetry: (report: BrowserTelemetryReport) => void;
}) {
  const { canvas } = options;
  function unavailable(reason: string) {
    options.onFallback?.(reason);
    return undefined;
  }
  if (typeof Worker !== 'function' || !canvas.parentElement ||
      typeof canvas.transferControlToOffscreen !== 'function') return unavailable('Worker or OffscreenCanvas unavailable');

  // A transferred element cannot regain its main-thread context. Give each worker its own
  // surface so cleanup, fallback, and React's effect replay can reuse the original canvas.
  const wasHidden = canvas.hidden;
  const surface = canvas.cloneNode(false) as HTMLCanvasElement;
  surface.removeAttribute('id');
  surface.hidden = true;
  let worker: Worker;
  try {
    worker = new Worker(new URL('./watchVideo.worker.ts', import.meta.url), { type: 'module' });
  } catch (error) {
    return unavailable(String(error));
  }
  const post = (message: VideoWorkerInput, transfer: Transferable[] = []) => worker.postMessage(message, transfer);
  let stopped = false;
  let ready = false;
  let generation = 0;
  let outstanding = 0;
  let saturated = false;
  let pendingEpoch: ArrayBuffer | undefined;
  let dropped = 0;
  const startup = setTimeout(() => fail('Worker initialization timed out'), 2000);

  function stop() {
    if (stopped) return;
    stopped = true;
    clearTimeout(startup);
    pendingEpoch = undefined;
    surface.remove();
    canvas.hidden = wasHidden;
    worker.onerror = worker.onmessageerror = null;
    // Reclaim native resources explicitly when responsive. A blocked worker has a hard deadline.
    const deadline = setTimeout(() => worker.terminate(), 100);
    worker.onmessage = ({ data }: MessageEvent<VideoWorkerOutput>) => {
      if (data.type === 'disposed') {
        clearTimeout(deadline);
        worker.terminate();
      }
    };
    try {
      post({ type: 'dispose' });
    } catch {
      clearTimeout(deadline);
      worker.terminate();
    }
  }

  function fail(reason: string) {
    if (stopped) return;
    stop();
    options.onFallback?.(reason);
    callbacks.onFailure();
  }

  function reset(newSocket = true) {
    if (!ready || stopped) return;
    if (newSocket) {
      pendingEpoch = undefined;
      saturated = false;
    }
    post({ type: 'reset', generation: ++generation, newSocket });
  }

  function send(data: ArrayBuffer) {
    outstanding++;
    post({ type: 'packet', generation, data, receivedAt: performance.timeOrigin + performance.now() }, [data]);
  }

  function push(data: unknown) {
    if (stopped || !(data instanceof ArrayBuffer) || data.byteLength === 0) return;
    if (outstanding < WORKER_INPUT_LIMIT) {
      saturated = false;
      send(data);
    } else {
      const opcode = new Uint8Array(data, 0, 1)[0];
      if (opcode === 2 && data.byteLength >= 5) pendingEpoch = data;
      else if (opcode === 1 && data.byteLength > 14) dropped++;
      if (!saturated) {
        saturated = true;
        reset(false);
      }
    }
  }

  worker.onerror = (event) => {
    event.preventDefault();
    fail(event.message || 'Video worker failed to load');
  };
  worker.onmessageerror = () => fail('Video worker message could not be read');
  worker.onmessage = ({ data }: MessageEvent<VideoWorkerOutput>) => {
    if (stopped) return;
    if (data.type === 'consumed') {
      outstanding--;
      if (pendingEpoch) {
        const epoch = pendingEpoch;
        pendingEpoch = undefined;
        send(epoch);
      }
      return;
    }
    if (data.type === 'fatal') {
      fail(data.reason);
      return;
    }
    if (data.type === 'ready') {
      ready = true;
      clearTimeout(startup);
      options.onCapabilities?.(data.capabilities);
      callbacks.onReady();
      return;
    }
    if (data.type === 'disposed') return;
    const current = data.generation === generation && callbacks.isCurrent();
    if (data.type === 'offer') {
      const action = current
        ? options.evaluateVideoFrame(data.timestampMs, data.epoch)
        : { action: 'drop_late' as const, skewMs: 0 };
      post({ type: 'decision', id: data.id, action });
    } else if (current && data.type === 'status') {
      callbacks.onStatus(data.status);
    } else if (current && data.type === 'rendered') {
      surface.hidden = false;
      canvas.hidden = true;
      callbacks.onFrame();
      options.onPresented?.(data.timestampMs, data.epoch, data.drawnAt);
    } else if (current && data.type === 'telemetry') {
      callbacks.onTelemetry({ ...data.report, chunks_received: data.report.chunks_received + dropped });
    }
  };

  try {
    canvas.before(surface);
    const offscreen = surface.transferControlToOffscreen();
    post({ type: 'init', canvas: offscreen, isRefreshRecovery: callbacks.isRefreshRecovery }, [offscreen]);
  } catch (error) {
    stop();
    return unavailable(String(error));
  }
  return { push, reset, stop };
}
