import type { VideoPresentationAction } from '../audio/avSync';
import { WatchTelemetryCollector } from '../engine/watchTelemetry';
import type { BrowserTelemetryReport } from './types';
import { FramePacer } from './framePacer';
import { AV1_CODEC, readVideoMessage } from './watchVideoProtocol';
import { openWatchVideoWorker, type ExperimentalWatchVideo } from './watchVideoWorker';

const RETRY_DELAYS_MS = [250, 500, 1000, 2000, 4000];
// Includes app-web's ended, unavailable and superseded close codes.
const TERMINAL_CLOSE_CODES = new Set([1000, 1005, 1008, 4001, 4004, 4009]);

interface WatchVideoOptions {
  url: string;
  token: string;
  ownsWatch: () => boolean;
  drawFrame: (frame: VideoFrame) => void;
  /** When to show a decoded frame relative to the sound. Omitted: always at once. */
  evaluateVideoFrame?: (timestampMs: number, epoch: number) => VideoPresentationAction;
  setStatus: (status: string) => void;
  onTelemetry?: (report: BrowserTelemetryReport) => void;
  isRefreshRecovery?: boolean;
  experimentalWorker?: ExperimentalWatchVideo;
}

/** Timestamp in µs, width and height, as the telemetry takes them. */
function frameFacts(frame: VideoFrame): [number, number, number] {
  return [
    typeof frame.timestamp === 'number' ? frame.timestamp : 0,
    frame.displayWidth || frame.codedWidth || 0,
    frame.displayHeight || frame.codedHeight || 0,
  ];
}

export function playWatchVideo({
  url, token, ownsWatch, drawFrame, evaluateVideoFrame, setStatus, onTelemetry, isRefreshRecovery, experimentalWorker,
}: WatchVideoOptions): () => void {
  let active = true;
  let socket: WebSocket | undefined;
  let decoder: VideoDecoder | undefined;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let telemetryTimer: ReturnType<typeof setInterval> | undefined;
  let retryCount = 0;
  let epoch = 0;
  let waitingForKey = true;
  let emittedFirstFrame = false;
  const telemetry = new WatchTelemetryCollector({ isRefreshRecovery });

  let worker: ReturnType<typeof openWatchVideoWorker>;
  let connected = false;
  let telemetrySeq = 0;

  const pacer = new FramePacer<VideoFrame>((frame) => {
    if (!active || !ownsWatch()) return;
    drawFrame(frame);
    telemetry.onFrameRendered(...frameFacts(frame));
    if (!emittedFirstFrame) {
      emittedFirstFrame = true;
      emitTelemetry();
    }
  }, () => telemetry.onFrameDroppedBeforeRender());

  function report(report: BrowserTelemetryReport) {
    if (active && ownsWatch()) onTelemetry?.({ ...report, seq: ++telemetrySeq });
  }

  function emitTelemetry() {
    if (onTelemetry) report(telemetry.buildReport(null));
  }

  function startMainThread() {
    if (typeof VideoDecoder === 'undefined' || typeof EncodedVideoChunk === 'undefined') {
      stop();
      setStatus('WebCodecs VideoDecoder unavailable in this browser');
      return;
    }
    if (onTelemetry) telemetryTimer = setInterval(emitTelemetry, 1000);
    if (!connected) connect();
    else if (socket?.readyState === WebSocket.OPEN) {
      telemetry.onEpochStarted(epoch);
      setStatus('Waiting for keyframe...');
    }
  }

  function resetDecoder() {
    const previous = decoder;
    decoder = undefined;
    waitingForKey = true;
    pacer.clear();
    if (previous && previous.state !== 'closed') previous.close();
  }

  function stop() {
    active = false;
    worker?.stop();
    worker = undefined;
    clearTimeout(retryTimer);
    if (telemetryTimer !== undefined) {
      clearInterval(telemetryTimer);
      telemetryTimer = undefined;
    }
    const previous = socket;
    socket = undefined;
    previous?.close();
    resetDecoder();
  }

  function isCurrent(connection: WebSocket) {
    return active && socket === connection && ownsWatch();
  }

  function decode(connection: WebSocket, data: unknown) {
    const message = readVideoMessage(data);
    if (!message) return;
    if (message.type === 'epoch') {
      epoch = message.epoch;
      telemetry.onEpochStarted(epoch);
      resetDecoder();
      return;
    }
    const { epoch: frameEpoch, timestampMs, isKey, payload } = message;
    telemetry.onChunkReceived(timestampMs);
    if (frameEpoch !== epoch) {
      telemetry.onDiscardedOldEpoch();
      return;
    }

    if (waitingForKey && !isKey) {
      telemetry.onDiscardedWaitingForKeyframe();
      return;
    }
    if (!decoder) {
      const next = new VideoDecoder({
        output(frame) {
          if (!isCurrent(connection) || connection.readyState !== WebSocket.OPEN || decoder !== next) {
            frame.close();
            return;
          }
          const facts = frameFacts(frame);
          telemetry.onFrameDecoded(...facts);
          retryCount = 0;
          setStatus('Decoding live AV1');
          const decision = evaluateVideoFrame?.(facts[0] / 1000, epoch);
          // A late frame is only skipped for one that is already waiting to be decoded.
          if (decision?.action === 'drop_late' && next.decodeQueueSize > 0) {
            frame.close();
            telemetry.onFrameDroppedBeforeRender();
            return;
          }
          pacer.push(frame, decision?.action === 'hold' ? decision.holdMs : 0);
        },
        error() {
          if (!isCurrent(connection) || decoder !== next) return;
          telemetry.onDecoderError();
          resetDecoder();
          setStatus('Decoder recovering (waiting for keyframe)');
        },
      });
      decoder = next;
      try {
        next.configure({ codec: AV1_CODEC, optimizeForLatency: true });
      } catch {
        try {
          next.configure({ codec: AV1_CODEC });
        } catch {
          stop();
          setStatus('AV1 decoder configuration unavailable in this browser');
          return;
        }
      }
    }

    try {
      decoder.decode(new EncodedVideoChunk({
        type: isKey ? 'key' : 'delta',
        timestamp: timestampMs * 1000,
        data: payload,
      }));
      telemetry.onDecoderInput(isKey);
      waitingForKey = false;
    } catch {
      telemetry.onDecoderError();
      resetDecoder();
      setStatus('Decoder recovering (waiting for keyframe)');
    }
  }

  function connect() {
    if (!active || !ownsWatch()) return;

    epoch = 0;
    connected = true;
    setStatus(retryCount ? 'Reconnecting video socket...' : 'Connecting video socket...');
    let connection: WebSocket;
    try {
      connection = new WebSocket(url, ['moq-watch.v1', `moq-watch-token.${token}`]);
    } catch {
      setStatus('Video socket could not be opened');
      return;
    }
    socket = connection;
    connection.binaryType = 'arraybuffer';
    connection.onopen = () => {
      if (isCurrent(connection)) setStatus('Waiting for keyframe...');
    };
    connection.onmessage = (event) => {
      if (!isCurrent(connection)) return;
      if (worker) {
        // Keep the wire epoch for an in-place fallback on this same authenticated socket.
        const data = event.data;
        if (data instanceof ArrayBuffer && data.byteLength >= 5) {
          const view = new DataView(data);
          if (view.getUint8(0) === 2) epoch = view.getUint32(1, false);
        }
        worker.push(data);
      } else decode(connection, event.data);
    };
    connection.onclose = ({ code }) => {
      if (!isCurrent(connection)) return;
      socket = undefined;
      worker?.reset();
      resetDecoder();

      const delay = RETRY_DELAYS_MS[retryCount];
      if (TERMINAL_CLOSE_CODES.has(code) || delay === undefined) {
        setStatus(`Video socket closed (${code})`);
        return;
      }
      retryCount++;
      setStatus('Reconnecting video socket...');
      retryTimer = setTimeout(connect, delay);
    };
  }

  if (experimentalWorker) {
    worker = openWatchVideoWorker(experimentalWorker, {
      isRefreshRecovery,
      isCurrent: () => Boolean(active && ownsWatch() && socket?.readyState === WebSocket.OPEN),
      onReady: connect,
      onFailure() {
        worker = undefined;
        startMainThread();
      },
      onStatus: setStatus,
      onFrame() {
        retryCount = 0;
        setStatus('Decoding live AV1 (worker)');
      },
      onTelemetry: report,
    });
  }
  if (!worker) startMainThread();
  return stop;
}
