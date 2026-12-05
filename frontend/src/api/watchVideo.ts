import { WatchTelemetryCollector } from '../engine/watchTelemetry';
import type { BrowserTelemetryReport } from './types';

const AV1_CODEC = 'av01.0.08M.08';
const RETRY_DELAYS_MS = [250, 500, 1000, 2000, 4000];
// Includes app-web's ended, unavailable and superseded close codes.
const TERMINAL_CLOSE_CODES = new Set([1000, 1005, 1008, 4001, 4004, 4009]);

interface WatchVideoOptions {
  url: string;
  token: string;
  ownsWatch: () => boolean;
  drawFrame: (frame: VideoFrame) => void;
  setStatus: (status: string) => void;
  onTelemetry?: (report: BrowserTelemetryReport) => void;
  isRefreshRecovery?: boolean;
}

export function playWatchVideo({
  url, token, ownsWatch, drawFrame, setStatus, onTelemetry, isRefreshRecovery,
}: WatchVideoOptions): () => void {
  if (typeof VideoDecoder === 'undefined' || typeof EncodedVideoChunk === 'undefined') {
    setStatus('WebCodecs VideoDecoder unavailable in this browser');
    return () => {};
  }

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

  function emitTelemetry() {
    if (!active || !ownsWatch() || !onTelemetry) return;
    onTelemetry(telemetry.buildReport(null));
  }

  if (onTelemetry) {
    telemetryTimer = setInterval(emitTelemetry, 1000);
  }

  function resetDecoder() {
    const previous = decoder;
    decoder = undefined;
    waitingForKey = true;
    if (previous && previous.state !== 'closed') previous.close();
  }

  function stop() {
    active = false;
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
    if (!isCurrent(connection) || !(data instanceof ArrayBuffer) || data.byteLength === 0) return;
    const view = new DataView(data);
    const opcode = view.getUint8(0);

    if (opcode === 2 && data.byteLength >= 5) {
      epoch = view.getUint32(1, false);
      telemetry.onEpochStarted(epoch);
      resetDecoder();
      return;
    }
    if (opcode !== 1 || data.byteLength <= 14) return;
    const frameEpoch = view.getUint32(2, false);
    const timestampMs = Number(view.getBigUint64(6, false));
    telemetry.onChunkReceived(timestampMs);
    if (frameEpoch !== epoch) {
      telemetry.onDiscardedOldEpoch();
      return;
    }

    const isKey = (view.getUint8(1) & 1) !== 0;
    if (waitingForKey && !isKey) {
      telemetry.onDiscardedWaitingForKeyframe();
      return;
    }
    if (!decoder) {
      const next = new VideoDecoder({
        output(frame) {
          try {
            if (!isCurrent(connection) || connection.readyState !== WebSocket.OPEN || decoder !== next) return;
            const w = frame.displayWidth || frame.codedWidth || 0;
            const h = frame.displayHeight || frame.codedHeight || 0;
            const tsUs = typeof frame.timestamp === 'number' ? frame.timestamp : 0;
            telemetry.onFrameDecoded(tsUs, w, h);
            drawFrame(frame);
            telemetry.onFrameRendered(tsUs, w, h);
            retryCount = 0;
            setStatus('Decoding live AV1');
            if (!emittedFirstFrame) {
              emittedFirstFrame = true;
              emitTelemetry();
            }
          } finally {
            frame.close();
          }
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
        data: new Uint8Array(data, 14),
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
    connection.onmessage = (event) => decode(connection, event.data);
    connection.onclose = ({ code }) => {
      if (!isCurrent(connection)) return;
      socket = undefined;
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

  connect();
  return stop;
}
