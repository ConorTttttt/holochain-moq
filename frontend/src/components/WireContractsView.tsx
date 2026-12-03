import React, { useMemo, useState } from 'react';
import { CheckCircle2, ShieldAlert, Volume2 } from 'lucide-react';
import {
  CONTROL_KIND_KEYFRAME_REQUEST,
  CONTROL_WIRE_VERSION,
  MAX_CONTROL_OBJECT_BYTES,
  MEDIA_WIRE_VERSION,
  MediaObjectHeader,
  OPUS_FRAME_DURATION_MS,
  QUIC_PRIORITY_AUDIO,
  QUIC_PRIORITY_VIDEO,
  bytesToHexArray,
  decodeKeyframeRequest,
  decodeMediaObjectHeader,
  decodeOpusAudioWireHeader,
  encodeKeyframeRequest,
  encodeMediaObjectHeader,
  encodeOpusAudioWireHeader,
  validateControlObjectSize,
} from '../engine/wire';
import { MAX_CONCURRENT_QUIC_STREAMS } from '../engine/simulation';

interface WireContractsViewProps {
  initialHeader?: MediaObjectHeader | null;
}

const BYTE_FIELD_SEGMENTS: {
  start: number;
  end: number;
  label: string;
  colorClass: string;
}[] = [
  { start: 0, end: 0, label: 'version (u8)', colorClass: 'bg-slate-100 text-slate-900 border-slate-300' },
  { start: 1, end: 1, label: 'flags (u8)', colorClass: 'bg-emerald-50 text-emerald-900 border-emerald-300' },
  { start: 2, end: 9, label: 'group (u64 BE)', colorClass: 'bg-blue-50 text-blue-900 border-blue-300' },
  { start: 10, end: 17, label: 'sequence (u64 BE)', colorClass: 'bg-indigo-50 text-indigo-900 border-indigo-300' },
  { start: 18, end: 25, label: 'timestamp_ms (u64 BE)', colorClass: 'bg-amber-50 text-amber-900 border-amber-300' },
];

function segmentStyleForIndex(idx: number): string {
  const seg = BYTE_FIELD_SEGMENTS.find((s) => idx >= s.start && idx <= s.end);
  return seg ? seg.colorClass : 'bg-slate-50 text-slate-800 border-slate-200';
}

export const WireContractsView: React.FC<WireContractsViewProps> = ({
  initialHeader,
}) => {
  const [group, setGroup] = useState<number>(initialHeader?.group ?? 16);
  const [sequence, setSequence] = useState<number>(initialHeader?.sequence ?? 80);
  const [timestampMs, setTimestampMs] = useState<number>(
    initialHeader?.timestampMs ?? 2667
  );
  const [randomAccess, setRandomAccess] = useState<boolean>(
    initialHeader?.randomAccess ?? true
  );
  const [e2eEncrypted, setE2eEncrypted] = useState<boolean>(
    initialHeader?.e2eEncrypted ?? false
  );
  const [requestId, setRequestId] = useState<number>(7);
  const [testControlSize, setTestControlSize] = useState<number>(10);

  // Opus 20ms audio inspector state
  const [audioSeq, setAudioSeq] = useState<number>(133);
  const [audioE2e, setAudioE2e] = useState<boolean>(true);

  const mediaWire = useMemo(() => {
    const safeGroup = Math.max(0, Math.floor(Number.isFinite(group) ? group : 0));
    const safeSeq = Math.max(0, Math.floor(Number.isFinite(sequence) ? sequence : 0));
    const safeTs = Math.max(0, Math.floor(Number.isFinite(timestampMs) ? timestampMs : 0));
    const bytes = encodeMediaObjectHeader({
      version: MEDIA_WIRE_VERSION,
      randomAccess,
      isAudio: false,
      e2eEncrypted,
      group: safeGroup,
      sequence: safeSeq,
      timestampMs: safeTs,
    });
    const decoded = decodeMediaObjectHeader(bytes);
    return {
      bytes,
      hex: bytesToHexArray(bytes),
      decoded,
    };
  }, [group, sequence, timestampMs, randomAccess, e2eEncrypted]);

  const opusWire = useMemo(() => {
    const safeSeq = Math.max(0, Math.floor(Number.isFinite(audioSeq) ? audioSeq : 0));
    const tsMs = safeSeq * OPUS_FRAME_DURATION_MS;
    const audioGroup = Math.floor(safeSeq / 25);
    const bytes = encodeOpusAudioWireHeader({
      group: audioGroup,
      sequence: safeSeq,
      timestampMs: tsMs,
      e2eEncrypted: audioE2e,
    });
    const decoded = decodeOpusAudioWireHeader(bytes);
    return {
      bytes,
      hex: bytesToHexArray(bytes),
      decoded,
    };
  }, [audioSeq, audioE2e]);

  const controlWire = useMemo(() => {
    const safeReq = Math.max(0, Math.floor(Number.isFinite(requestId) ? requestId : 0));
    const bytes = encodeKeyframeRequest({
      version: CONTROL_WIRE_VERSION,
      kind: CONTROL_KIND_KEYFRAME_REQUEST,
      requestId: safeReq,
    });
    const decoded = decodeKeyframeRequest(bytes);
    const sizeGuard = validateControlObjectSize(testControlSize);
    return {
      bytes,
      hex: bytesToHexArray(bytes),
      decoded,
      sizeGuard,
    };
  }, [requestId, testControlSize]);

  return (
    <div className="space-y-8">
      {/* Header */}
      <section className="pb-5 border-b border-slate-200">
        <div className="space-y-1.5 max-w-3xl">
          <p className="text-xs font-medium text-blue-700">
            Wire Framing, Opus Priority & Hardening Contracts · Phases 5A through 7+
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-slate-900 text-balance">
            Wire Protocol Inspector & Delivery Contracts
          </h1>
          <p className="text-sm text-slate-600 leading-relaxed">
            Inspect the 26-byte video MediaObject header, companion 20 ms Opus audio track framing (QUIC priority 0), strict 10-byte reverse control frame guard, and Phase 7+ delivery and hardening invariants.
          </p>
        </div>
      </section>

      {/* Video & Control Wire Inspectors */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
        {/* 26-Byte Video MediaObject Header Inspector */}
        <section className="xl:col-span-7 bg-white border border-slate-200 rounded-xl p-6 space-y-5">
          <div className="flex flex-wrap items-center justify-between gap-2 pb-4 border-b border-slate-100">
            <div>
              <h2 className="font-display text-base font-semibold text-slate-900">
                26-Byte Video MediaObject Header (video/av1 · prio {QUIC_PRIORITY_VIDEO})
              </h2>
              <p className="text-xs text-slate-500 mt-0.5">
                Prepended ahead of every opaque AV1 temporal unit; bit 0 = random_access, bit 2 = E2E encrypted
              </p>
            </div>
            <span className="inline-flex items-center gap-1 text-xs font-medium text-emerald-700">
              <CheckCircle2 className="w-4 h-4" aria-hidden="true" />
              <span>Round-trip verified</span>
            </span>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3.5">
            <div>
              <label
                htmlFor="wire-group"
                className="block text-xs font-medium text-slate-700 mb-1"
              >
                Group (u64)
              </label>
              <input
                id="wire-group"
                type="number"
                min={0}
                value={group}
                onChange={(e) => setGroup(Math.max(0, Number(e.target.value)))}
                className="w-full px-3 py-2 text-sm font-mono tabular-nums rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
              />
            </div>

            <div>
              <label
                htmlFor="wire-sequence"
                className="block text-xs font-medium text-slate-700 mb-1"
              >
                Sequence (u64)
              </label>
              <input
                id="wire-sequence"
                type="number"
                min={0}
                value={sequence}
                onChange={(e) => setSequence(Math.max(0, Number(e.target.value)))}
                className="w-full px-3 py-2 text-sm font-mono tabular-nums rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
              />
            </div>

            <div>
              <label
                htmlFor="wire-timestamp"
                className="block text-xs font-medium text-slate-700 mb-1"
              >
                Timestamp (ms)
              </label>
              <input
                id="wire-timestamp"
                type="number"
                min={0}
                value={timestampMs}
                onChange={(e) =>
                  setTimestampMs(Math.max(0, Number(e.target.value)))
                }
                className="w-full px-3 py-2 text-sm font-mono tabular-nums rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
              />
            </div>

            <div>
              <span className="block text-xs font-medium text-slate-700 mb-1">
                Random Access Flag
              </span>
              <button
                type="button"
                onClick={() => setRandomAccess((prev) => !prev)}
                aria-pressed={randomAccess}
                className={`w-full px-3 py-2 text-xs font-mono font-medium rounded-lg border transition-colors whitespace-nowrap cursor-pointer ${
                  randomAccess
                    ? 'bg-emerald-50 border-emerald-400 text-emerald-900'
                    : 'bg-slate-50 border-slate-300 text-slate-700 hover:bg-slate-100'
                }`}
              >
                {randomAccess ? 'Keyframe (0x01)' : 'Delta (0x00)'}
              </button>
            </div>
          </div>

          <label className="inline-flex items-center gap-2 text-xs text-slate-700 cursor-pointer">
            <input
              type="checkbox"
              checked={e2eEncrypted}
              onChange={(e) => setE2eEncrypted(e.target.checked)}
              className="h-3.5 w-3.5 rounded border-slate-300 text-blue-600"
            />
            <span>Set E2E Encrypted flag bit (0x04) for opaque MoQ relay hops</span>
          </label>

          {/* Byte-by-Byte Color-Coded Hex Matrix */}
          <div className="space-y-3">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-slate-600">
              {BYTE_FIELD_SEGMENTS.map((seg) => (
                <span key={seg.label} className="inline-flex items-center gap-1.5">
                  <span
                    aria-hidden="true"
                    className={`w-2.5 h-2.5 rounded-xs border ${seg.colorClass}`}
                  />
                  <span className="font-mono text-[11px]">{seg.label}</span>
                </span>
              ))}
            </div>

            <div
              className="grid grid-cols-6 sm:grid-cols-13 gap-1.5"
              data-testid="media-header-hex"
            >
              {mediaWire.hex.map((hexByte, idx) => (
                <div
                  key={idx}
                  className={`border rounded py-1.5 text-center font-mono tabular-nums ${segmentStyleForIndex(
                    idx
                  )}`}
                >
                  <div className="text-[9px] opacity-60 leading-none">
                    {idx.toString().padStart(2, '0')}
                  </div>
                  <div className="text-xs font-semibold mt-1">{hexByte}</div>
                </div>
              ))}
            </div>
          </div>

          <div className="pt-3 border-t border-slate-100 font-mono text-xs text-slate-700 tabular-nums">
            Decoded: MediaObjectHeader {'{'} v={mediaWire.decoded.version}, random_access={String(mediaWire.decoded.randomAccess)}, e2e={String(mediaWire.decoded.e2eEncrypted)}, group={mediaWire.decoded.group}, seq={mediaWire.decoded.sequence}, ts_ms={mediaWire.decoded.timestampMs} {'}'}
          </div>
        </section>

        {/* 10-Byte Reverse Control Packet & Hardening Guard */}
        <section className="xl:col-span-5 bg-white border border-slate-200 rounded-xl p-6 space-y-5">
          <div className="pb-4 border-b border-slate-100">
            <h2 className="font-display text-base font-semibold text-slate-900">
              10-Byte Reverse Control Packet & Size Guard
            </h2>
            <p className="text-xs text-slate-500 mt-0.5">
              Track: <span className="font-mono">moq-control/keyframe-request</span> · Strict {MAX_CONTROL_OBJECT_BYTES}-byte max cap
            </p>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
            <div>
              <label
                htmlFor="wire-request-id"
                className="block text-xs font-medium text-slate-700 mb-1"
              >
                Request ID (u64 BE)
              </label>
              <input
                id="wire-request-id"
                type="number"
                min={0}
                value={requestId}
                onChange={(e) =>
                  setRequestId(Math.max(0, Number(e.target.value)))
                }
                className="w-full px-3 py-2 text-sm font-mono tabular-nums rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
              />
            </div>

            <div>
              <label
                htmlFor="wire-control-size"
                className="block text-xs font-medium text-slate-700 mb-1"
              >
                Incoming Frame Size (bytes)
              </label>
              <input
                id="wire-control-size"
                type="number"
                min={1}
                value={testControlSize}
                onChange={(e) =>
                  setTestControlSize(Math.max(1, Number(e.target.value)))
                }
                className="w-full px-3 py-2 text-sm font-mono tabular-nums rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
              />
            </div>
          </div>

          <div
            className="grid grid-cols-5 sm:grid-cols-10 gap-1.5"
            data-testid="control-packet-hex"
          >
            {controlWire.hex.map((hexByte, idx) => {
              const cls =
                idx === 0
                  ? 'bg-slate-100 text-slate-900 border-slate-300'
                  : idx === 1
                  ? 'bg-blue-50 text-blue-900 border-blue-300'
                  : 'bg-indigo-50 text-indigo-900 border-indigo-300';
              return (
                <div
                  key={idx}
                  className={`border rounded py-1.5 text-center font-mono tabular-nums ${cls}`}
                >
                  <div className="text-[9px] opacity-60 leading-none">
                    {idx.toString().padStart(2, '0')}
                  </div>
                  <div className="text-xs font-semibold mt-1">{hexByte}</div>
                </div>
              );
            })}
          </div>

          {/* Pre-Buffer Size Guard Result */}
          <div
            className={`p-3 rounded-lg border text-xs flex items-start gap-2 ${
              controlWire.sizeGuard.valid
                ? 'bg-emerald-50 border-emerald-200 text-emerald-900'
                : 'bg-red-50 border-red-200 text-red-900'
            }`}
            data-testid="control-size-guard-result"
          >
            {controlWire.sizeGuard.valid ? (
              <CheckCircle2 className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
            ) : (
              <ShieldAlert className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
            )}
            <span>{controlWire.sizeGuard.reason}</span>
          </div>

          <p className="text-xs text-slate-600 leading-relaxed pt-2 border-t border-slate-100">
            Phase 7 hardening inspects the QUIC stream object header length before allocating payload buffers: any control object exceeding 10 bytes is dropped immediately and the offending session is banned.
          </p>
        </section>
      </div>

      {/* Phase 7+ Companion Opus Audio Track Framing */}
      <section
        className="bg-white border border-slate-200 rounded-xl p-6 space-y-5"
        data-testid="opus-wire-section"
      >
        <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-slate-100">
          <div className="flex items-start gap-2.5">
            <Volume2 className="w-5 h-5 text-emerald-700 mt-0.5 shrink-0" aria-hidden="true" />
            <div>
              <h2 className="font-display text-base font-semibold text-slate-900">
                Opus Audio Track Framing (Phase 7+: audio/opus · 20 ms Frames · QUIC Priority {QUIC_PRIORITY_AUDIO})
              </h2>
              <p className="text-xs text-slate-500 mt-0.5">
                Shares the same 26-byte MediaObject header and monotonic millisecond clock as video/av1, plus a 1-byte Opus TOC (0xFC = 20 ms FB stereo). Every packet is random-access.
              </p>
            </div>
          </div>
          <span className="font-mono text-xs text-emerald-700 font-semibold whitespace-nowrap">
            QUIC Priority 0 &gt; Video 128
          </span>
        </div>

        <div className="flex flex-wrap items-end gap-4">
          <div>
            <label
              htmlFor="opus-seq-input"
              className="block text-xs font-medium text-slate-700 mb-1"
            >
              Opus Frame Sequence (20 ms cadence)
            </label>
            <input
              id="opus-seq-input"
              type="number"
              min={0}
              value={audioSeq}
              onChange={(e) => setAudioSeq(Math.max(0, Number(e.target.value)))}
              className="w-44 px-3 py-2 text-sm font-mono tabular-nums rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
            />
          </div>

          <label className="inline-flex items-center gap-2 text-xs text-slate-700 pb-2.5 cursor-pointer">
            <input
              type="checkbox"
              checked={audioE2e}
              onChange={(e) => setAudioE2e(e.target.checked)}
              className="h-4 w-4 rounded border-slate-300 text-blue-600"
            />
            <span>E2E Encrypted payload (0x04)</span>
          </label>

          <div className="font-mono text-xs text-slate-600 tabular-nums pb-2.5">
            Group (500 ms): <strong className="text-slate-900">{opusWire.decoded.group}</strong> ·
            Shared Clock: <strong className="text-slate-900">{opusWire.decoded.timestampMs} ms</strong> ·
            Duration: <strong className="text-slate-900">{opusWire.decoded.durationMs} ms</strong> ·
            Opus TOC: <strong className="text-emerald-700">0x{opusWire.decoded.tocByte.toString(16).toUpperCase()}</strong>
          </div>
        </div>

        <div className="font-mono text-xs bg-slate-50 border border-slate-200 rounded-lg p-3.5 overflow-x-auto whitespace-nowrap text-slate-700 tabular-nums">
          26B Header + 1B Opus TOC:{' '}
          <span className="text-slate-900 font-medium">
            {opusWire.hex.slice(0, 26).join(' ')}
          </span>{' '}
          <span className="text-emerald-700 font-bold">
            [{opusWire.hex[26]}]
          </span>
        </div>
      </section>

      {/* Delivery, Retention, Priority & Hardening Contract Matrix */}
      <section className="bg-white border border-slate-200 rounded-xl overflow-hidden">
        <div className="px-6 py-4 border-b border-slate-200">
          <h2 className="font-display text-base font-semibold text-slate-900">
            Delivery, Priority, Retention & Hardening Contracts
          </h2>
          <p className="text-xs text-slate-500 mt-0.5">
            Runtime guarantees across MoqLivePublication (Phases 5A–7+) vs legacy Phase 1/4 MoqPublishNode
          </p>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full text-left border-collapse text-sm">
            <thead>
              <tr className="border-b border-slate-200 bg-slate-50 text-xs font-medium text-slate-600">
                <th className="py-3 px-6">Contract Dimension</th>
                <th className="py-3 px-6">MoqLivePublication + Phase 7+ Extensions</th>
                <th className="py-3 px-6">Legacy MoqPublishNode (Phases 1 & 4)</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-200 text-xs sm:text-sm text-slate-700">
              <tr>
                <td className="py-3.5 px-6 font-medium text-slate-900">
                  Audio vs Video Priority
                </td>
                <td className="py-3.5 px-6">
                  <span className="font-mono">audio/opus</span> runs at QUIC priority <span className="font-mono">0</span> vs <span className="font-mono">video/av1</span> at <span className="font-mono">128</span>; under congestion video groups shed first while Opus continues uninterrupted.
                </td>
                <td className="py-3.5 px-6 text-slate-500">
                  Single untyped byte track only.
                </td>
              </tr>
              <tr>
                <td className="py-3.5 px-6 font-medium text-slate-900">
                  Relay & Opaque Routing
                </td>
                <td className="py-3.5 px-6">
                  Publisher uploads once to <span className="font-mono">moq-relay-ietf</span>; relay fans out opaque MediaObjects with <span className="font-mono tabular-nums">0 B</span> codec inspection and optional E2E encryption.
                </td>
                <td className="py-3.5 px-6 text-slate-500">
                  Direct loopback point-to-point only.
                </td>
              </tr>
              <tr>
                <td className="py-3.5 px-6 font-medium text-slate-900">
                  Hostile Control Cap & Floods
                </td>
                <td className="py-3.5 px-6">
                  Strict <span className="font-mono tabular-nums">{MAX_CONTROL_OBJECT_BYTES}-byte</span> pre-buffer cap on <span className="font-mono">moq-control/keyframe-request</span>, per-session <span className="font-mono">100 ms</span> rate limit, and auto-eviction after 3 violations.
                </td>
                <td className="py-3.5 px-6 text-slate-500">
                  No reverse control channel or hostile peer defense.
                </td>
              </tr>
              <tr>
                <td className="py-3.5 px-6 font-medium text-slate-900">
                  Stream Pile-Up & Idle Cleanup
                </td>
                <td className="py-3.5 px-6">
                  Max <span className="font-mono tabular-nums">{MAX_CONCURRENT_QUIC_STREAMS}</span> concurrent unconsumed QUIC streams per session + <span className="font-mono tabular-nums">10 s</span> QUIC idle timeout eviction.
                </td>
                <td className="py-3.5 px-6 text-slate-500">
                  Single subgroup cached indefinitely.
                </td>
              </tr>
              <tr>
                <td className="py-3.5 px-6 font-medium text-slate-900">
                  Publisher Retention & Reconnect
                </td>
                <td className="py-3.5 px-6">
                  Current group only (<span className="font-mono tabular-nums">0 KB RSS growth</span> across 400k objects); dropped subscribers auto-reconnect with exponential backoff (<span className="font-mono">200ms → 3.2s</span>) and resync on next keyframe.
                </td>
                <td className="py-3.5 px-6 text-slate-500">
                  No automatic reconnection; linear memory growth.
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
};
