import type { VideoPresentationAction } from '../audio/avSync';
import type { BrowserTelemetryReport } from './types';

export const AV1_CODEC = 'av01.0.08M.08';
export const WORKER_INPUT_LIMIT = 6;
export const DECODER_QUEUE_LIMIT = 3;

export function readVideoMessage(data: unknown) {
  if (!(data instanceof ArrayBuffer) || data.byteLength === 0) return null;
  const view = new DataView(data);
  const opcode = view.getUint8(0);
  if (opcode === 2 && data.byteLength >= 5) {
    return { type: 'epoch' as const, epoch: view.getUint32(1, false) };
  }
  if (opcode !== 1 || data.byteLength <= 14) return null;
  return {
    type: 'media' as const,
    epoch: view.getUint32(2, false),
    timestampMs: Number(view.getBigUint64(6, false)),
    isKey: (view.getUint8(1) & 1) !== 0,
    payload: new Uint8Array(data, 14),
  };
}

export interface VideoWorkerCapabilities {
  hardwarePreferenceSupported: boolean | null;
  webGpuExposed: boolean;
}

export type VideoWorkerInput =
  | { type: 'dispose' }
  | { type: 'init'; canvas: OffscreenCanvas; isRefreshRecovery?: boolean }
  | { type: 'packet'; generation: number; data: ArrayBuffer; receivedAt: number }
  | { type: 'reset'; generation: number; newSocket: boolean }
  | { type: 'decision'; id: number; action: VideoPresentationAction };

export type VideoWorkerOutput =
  | { type: 'disposed' }
  | { type: 'ready'; capabilities: VideoWorkerCapabilities }
  | { type: 'consumed' }
  | { type: 'status'; generation: number; status: string }
  | { type: 'offer'; generation: number; id: number; epoch: number; timestampMs: number }
  | { type: 'rendered'; generation: number; epoch: number; timestampMs: number; drawnAt: number }
  | { type: 'telemetry'; generation: number; report: BrowserTelemetryReport }
  | { type: 'fatal'; reason: string };
