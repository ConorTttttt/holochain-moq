import React, { useState } from 'react';
import {
  AlertTriangle,
  Camera,
  CheckCircle2,
  Cpu,
  Lock,
  Monitor,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  StepForward,
  StopCircle,
  UserMinus,
  Volume2,
  WifiOff,
  X,
  ZapOff,
} from 'lucide-react';
import {
  MediaObject,
  NetworkTopology,
  PipelineSnapshot,
  PublisherConfig,
  QueuePolicy,
  VIDEO_RENDITIONS,
} from '../engine/simulation';
import {
  CaptureSourceMode,
  WebCodecsMediaController,
  WebCodecsRuntimeState,
} from '../engine/webcodecs';
import {
  MEDIA_OBJECT_HEADER_BYTES,
  QUIC_PRIORITY_AUDIO,
  QUIC_PRIORITY_VIDEO,
  bytesToHexArray,
} from '../engine/wire';
import { PublisherPreviewSurface } from './PublisherPreviewSurface';
import { SubscriberVideoCanvas } from './SubscriberVideoCanvas';

interface LivePipelineViewProps {
  snapshot: PipelineSnapshot;
  mediaController: WebCodecsMediaController | null;
  mediaState: WebCodecsRuntimeState;
  onSelectCaptureSource: (mode: CaptureSourceMode) => void;
  onDismissMediaMessage: () => void;
  onTogglePause: () => void;
  onStep: () => void;
  onReset: () => void;
  onGracefulFinish: () => void;
  onAbortPublication: () => void;
  onJoinLateSubscriber: () => void;
  onInjectLoss: (subscriberId: string, count: number) => void;
  onSimulateLinkDrop: (subscriberId: string) => void;
  onToggleSlowMode: (subscriberId: string) => void;
  onDropSubscriber: (subscriberId: string) => void;
  onUpdateConfig: (patch: Partial<PublisherConfig>) => void;
  onSimulateOversizedControl: () => void;
  onSimulateKeyframeFlood: () => void;
  onSimulateStreamPileup: () => void;
  onInspectObjectInWireView: (obj: MediaObject) => void;
}

const TOPOLOGY_OPTIONS: { id: NetworkTopology; label: string }[] = [
  { id: 'direct_quic', label: 'Direct QUIC' },
  { id: 'nat_traversal', label: 'NAT Punch' },
  { id: 'moq_relay', label: 'MoQ Relay Hop' },
];

const CAPTURE_SOURCE_OPTIONS: {
  id: CaptureSourceMode;
  label: string;
  icon: 'webcam' | 'screen' | 'synthetic';
}[] = [
  { id: 'webcam', label: 'Webcam', icon: 'webcam' },
  { id: 'screen', label: 'Screen Share', icon: 'screen' },
  { id: 'synthetic', label: 'Synthetic', icon: 'synthetic' },
];

export const LivePipelineView: React.FC<LivePipelineViewProps> = ({
  snapshot,
  mediaController,
  mediaState,
  onSelectCaptureSource,
  onDismissMediaMessage,
  onTogglePause,
  onStep,
  onReset,
  onGracefulFinish,
  onAbortPublication,
  onJoinLateSubscriber,
  onInjectLoss,
  onSimulateLinkDrop,
  onToggleSlowMode,
  onDropSubscriber,
  onUpdateConfig,
  onSimulateOversizedControl,
  onSimulateKeyframeFlood,
  onSimulateStreamPileup,
  onInspectObjectInWireView,
}) => {
  const [selectedObject, setSelectedObject] = useState<MediaObject | null>(null);
  const inspectedObj =
    selectedObject ??
    snapshot.recentRibbon[snapshot.recentRibbon.length - 1] ??
    null;

  const isTerminated =
    snapshot.status === 'Finished' || snapshot.status === 'Aborted';
  const renditionSpec = VIDEO_RENDITIONS[snapshot.activeRendition];

  return (
    <div className="space-y-5">
      {/* Page Title & Architectural Boundary Summary Strip */}
      <section className="flex flex-col lg:flex-row lg:items-end justify-between gap-4 pb-4 border-b border-slate-200">
        <div className="space-y-1.5 max-w-2xl">
          <p className="text-xs font-medium text-blue-700">
            Dual-Plane Realtime Streaming Simulator · Phases 5A through 7+
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-slate-900 text-balance">
            Live AV1 + Opus Fan-Out, Relay Hops, ABR & Hardening
          </h1>
          <p className="text-sm text-slate-600 leading-relaxed">
            Holochain runs once during setup for discovery, CapGrants, and TLS pinning. Opus audio (QUIC priority 0), AV1 ABR video (priority 128), opaque relay fan-out, keyframe recovery, and hostile guards execute strictly on the ephemeral QUIC data plane.
          </p>
        </div>

        {/* Boundary Invariant Metrics */}
        <div className="flex flex-wrap items-center gap-6 shrink-0 pt-2 lg:pt-0">
          <div>
            <div className="text-xs text-slate-500">Holochain Setup</div>
            <div className="font-mono text-lg font-semibold text-slate-900 tabular-nums">
              {snapshot.holochainSetupCalls} calls
            </div>
          </div>
          <div className="h-8 w-px bg-slate-200 hidden sm:block" aria-hidden="true" />
          <div>
            <div className="text-xs text-slate-500">Holochain Frame Path</div>
            <div
              className="font-mono text-lg font-semibold text-emerald-700 tabular-nums"
              data-testid="holochain-frame-calls"
            >
              {snapshot.holochainFrameCalls} calls
            </div>
          </div>
          <div className="h-8 w-px bg-slate-200 hidden sm:block" aria-hidden="true" />
          <div>
            <div className="text-xs text-slate-500">Active MoQ Sessions</div>
            <div
              className="font-mono text-lg font-semibold text-slate-900 tabular-nums"
              data-testid="active-session-count"
            >
              {snapshot.activeSessionCount}
            </div>
          </div>
        </div>
      </section>

      {/* Main Two-Zone Sandbox Layout */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
        {/* LEFT STAGE (8 cols) */}
        <div className="xl:col-span-8 space-y-6">
          {/* Publisher + Transport Topology Stage */}
          <section className="bg-white border border-slate-200 rounded-xl p-5 sm:p-6">
            <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pb-4 border-b border-slate-100">
              <div>
                <h2 className="font-display text-base font-semibold text-slate-900">
                  Publisher Pipeline (Alice)
                </h2>
                <p className="text-xs text-slate-500 mt-0.5">
                  WebCodecs {mediaState.codecLabel} ({mediaState.captureWidth}×{mediaState.captureHeight}, prio {QUIC_PRIORITY_VIDEO}) · audio/opus (20 ms, prio {QUIC_PRIORITY_AUDIO})
                </p>
              </div>
              <div className="text-xs font-mono tabular-nums text-slate-600">
                Status:{' '}
                <span
                  className={
                    snapshot.status === 'Running'
                      ? 'text-emerald-700 font-semibold'
                      : snapshot.status === 'Aborted'
                      ? 'text-red-700 font-semibold'
                      : 'text-slate-900 font-semibold'
                  }
                >
                  {snapshot.status}
                </span>{' '}
                · t={snapshot.nowMs} ms
              </div>
            </div>

            {/* Real Capture Source Switcher (Webcam / Screen Share / Synthetic) */}
            <div className="py-3.5 border-b border-slate-100 flex flex-col lg:flex-row lg:items-center justify-between gap-3">
              <div className="flex items-center gap-2.5 flex-wrap">
                <span className="text-xs font-medium text-slate-700 whitespace-nowrap">
                  Capture Source:
                </span>
                <div
                  className="inline-flex max-w-full flex-wrap p-0.5 bg-slate-100 rounded-lg border border-slate-200"
                  role="group"
                  aria-label="Video capture source"
                  data-testid="capture-source-switcher"
                >
                  {CAPTURE_SOURCE_OPTIONS.map((opt) => {
                    const isActive = mediaState.sourceMode === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        disabled={mediaState.switchingSource || isTerminated}
                        onClick={() => onSelectCaptureSource(opt.id)}
                        aria-pressed={isActive}
                        data-testid={`capture-source-${opt.id}`}
                        className={`inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-medium rounded-md transition-colors whitespace-nowrap disabled:opacity-50 cursor-pointer ${
                          isActive
                            ? 'bg-white text-slate-900 shadow-xs'
                            : 'text-slate-600 hover:text-slate-900'
                        }`}
                      >
                        {opt.icon === 'webcam' ? (
                          <Camera className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                        ) : opt.icon === 'screen' ? (
                          <Monitor className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                        ) : (
                          <Cpu className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                        )}
                        <span>{opt.label}</span>
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-2.5 text-xs font-mono tabular-nums text-slate-600 shrink-0">
                <span data-testid="webcodecs-active-codec" className="whitespace-nowrap">
                  Codec:{' '}
                  <strong className="text-blue-700">
                    {mediaState.activeCodec ?? (mediaState.supported ? 'init…' : 'fallback')}
                  </strong>
                </span>
                <span aria-hidden="true" className="text-slate-300">
                  ·
                </span>
                <span data-testid="webcodecs-last-chunk" className="whitespace-nowrap">
                  Last chunk:{' '}
                  <strong className="text-slate-900">
                    {mediaState.lastChunkBytes > 0
                      ? `${mediaState.lastChunkBytes} B (${mediaState.lastChunkType})`
                      : 'warming…'}
                  </strong>
                </span>
              </div>
            </div>

            {(mediaState.sourceError || mediaState.sourceNotice) && (
              <div
                role={mediaState.sourceError ? 'alert' : 'status'}
                data-testid="capture-source-feedback"
                className={`mt-3.5 px-3.5 py-2.5 rounded-lg border flex items-start justify-between gap-3 text-xs ${
                  mediaState.sourceError
                    ? 'bg-amber-50 border-amber-200 text-amber-900'
                    : 'bg-blue-50 border-blue-200 text-blue-900'
                }`}
              >
                <div className="flex items-start gap-2 min-w-0">
                  <AlertTriangle
                    className="w-4 h-4 shrink-0 mt-0.5"
                    aria-hidden="true"
                  />
                  <span>{mediaState.sourceError ?? mediaState.sourceNotice}</span>
                </div>
                <button
                  type="button"
                  onClick={onDismissMediaMessage}
                  aria-label="Dismiss capture message"
                  className="p-0.5 rounded hover:bg-black/5 shrink-0 cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" aria-hidden="true" />
                </button>
              </div>
            )}

            {/* Phase 7+ Network Topology Selector & Opaque Relay Telemetry */}
            <div className="py-3.5 border-b border-slate-100 flex flex-col md:flex-row md:items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-xs font-medium text-slate-700">
                  Network Topology:
                </span>
                <div
                  className="inline-flex max-w-full flex-wrap p-0.5 bg-slate-100 rounded-lg border border-slate-200"
                  role="group"
                  aria-label="Network topology mode"
                >
                  {TOPOLOGY_OPTIONS.map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() => onUpdateConfig({ topology: opt.id })}
                      aria-pressed={snapshot.config.topology === opt.id}
                      className={`px-2.5 py-1 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                        snapshot.config.topology === opt.id
                          ? 'bg-white text-slate-900 shadow-xs'
                          : 'text-slate-600 hover:text-slate-900'
                      }`}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-2.5 text-xs font-mono tabular-nums text-slate-600 shrink-0">
                <span data-testid="topology-upload-stat" className="whitespace-nowrap">
                  Publisher upload:{' '}
                  <strong className="text-slate-900">
                    {snapshot.relay.publisherUploadStreams}×
                  </strong>
                </span>
                {snapshot.relay.active && (
                  <>
                    <span aria-hidden="true" className="text-slate-300">
                      ·
                    </span>
                    <span data-testid="relay-inspected-bytes" className="whitespace-nowrap">
                      Relay inspected:{' '}
                      <strong className="text-emerald-700">
                        {snapshot.relay.relayInspectedMediaBytes} B
                      </strong>
                    </span>
                  </>
                )}
              </div>
            </div>

            {snapshot.relay.active && (
              <div
                className="mt-3.5 px-3.5 py-2.5 rounded-lg bg-slate-50 border border-slate-200 flex flex-wrap items-center justify-between gap-3 text-xs text-slate-700"
                data-testid="relay-hop-banner"
              >
                <div className="flex items-center gap-2 min-w-0">
                  <Lock
                    className={`w-4 h-4 shrink-0 ${
                      snapshot.config.e2eEncrypted
                        ? 'text-emerald-700'
                        : 'text-blue-700'
                    }`}
                    aria-hidden="true"
                  />
                  <span>
                    <strong>moq-relay-ietf Hop Active:</strong> 1× ingest →{' '}
                    <span className="font-mono tabular-nums font-semibold">
                      {snapshot.relay.relayFanoutSessions}×
                    </span>{' '}
                    opaque fan-out ({snapshot.relay.relayOpaqueObjectsRouted} objects, zero codec inspection).
                  </span>
                </div>
                <div className="flex items-center gap-3 shrink-0">
                  <label className="inline-flex items-center gap-1.5 font-sans text-slate-700 cursor-pointer whitespace-nowrap">
                    <input
                      type="checkbox"
                      checked={snapshot.config.e2eEncrypted}
                      onChange={(e) =>
                        onUpdateConfig({ e2eEncrypted: e.target.checked })
                      }
                      className="h-3.5 w-3.5 rounded border-slate-300 text-blue-600"
                    />
                    <span>
                      {snapshot.config.e2eEncrypted
                        ? 'E2E Encrypted'
                        : 'Opaque Plaintext'}
                    </span>
                  </label>
                  <span aria-hidden="true" className="text-slate-300">
                    ·
                  </span>
                  <span className="font-mono text-[11px] text-slate-500 tabular-nums whitespace-nowrap">
                    RTT ~{snapshot.relay.estimatedRttMs} ms
                  </span>
                </div>
              </div>
            )}

            {/* Horizontal Publisher Flow */}
            <div className="grid grid-cols-1 md:grid-cols-12 gap-5 pt-5 items-center">
              <div className="md:col-span-4 flex items-center gap-3">
                <PublisherPreviewSurface
                  controller={mediaController}
                  sourceMode={mediaState.sourceMode}
                  fallbackFrameIndex={
                    snapshot.capturedFrames > 0 ? snapshot.capturedFrames - 1 : 0
                  }
                  ended={snapshot.status === 'Finished'}
                  errored={snapshot.status === 'Aborted'}
                  width={120}
                  height={76}
                  testId="publisher-canvas"
                />
                <div className="space-y-1 min-w-0">
                  <div className="text-xs font-medium text-slate-900 whitespace-nowrap">
                    Local Preview
                  </div>
                  <div className="font-mono text-xs text-slate-600 tabular-nums whitespace-nowrap">
                    Captured: {snapshot.capturedFrames}
                  </div>
                  <div className="font-mono text-xs text-slate-600 tabular-nums whitespace-nowrap">
                    Dropped:{' '}
                    <span
                      className={
                        snapshot.droppedRawFrames > 0
                          ? 'text-amber-700 font-semibold'
                          : 'text-slate-900'
                      }
                      data-testid="dropped-raw-count"
                    >
                      {snapshot.droppedRawFrames}
                    </span>
                  </div>
                  <div className="font-mono text-xs text-slate-500 tabular-nums whitespace-nowrap">
                    {mediaState.hasActiveMediaTracks
                      ? 'Track: Live'
                      : `${mediaState.captureWidth}×${mediaState.captureHeight}`}
                  </div>
                </div>
              </div>

              <div className="md:col-span-4 border-t md:border-t-0 md:border-l border-slate-100 pt-4 md:pt-0 md:pl-5 space-y-1.5">
                <div className="text-xs font-medium text-slate-900">
                  WebCodecs VideoEncoder
                </div>
                <div className="grid grid-cols-2 gap-x-4 gap-y-1 font-mono text-xs tabular-nums text-slate-600">
                  <span>Chunks: {snapshot.encodedFrames}</span>
                  <span>Real: {mediaState.encodedRealChunks}</span>
                  <span>Periodic K: {snapshot.periodicKeyframes}</span>
                  <span>
                    Forced K:{' '}
                    <strong className="text-blue-700" data-testid="forced-keyframe-count">
                      {snapshot.forcedKeyframes}
                    </strong>
                  </span>
                </div>
                <div className="font-mono text-xs text-slate-700 tabular-nums pt-0.5">
                  Rendition:{' '}
                  <strong
                    className="text-blue-700"
                    data-testid="active-rendition-label"
                  >
                    {snapshot.activeRendition}
                  </strong>{' '}
                  (Q{renditionSpec.quantizer})
                </div>
              </div>

              <div className="md:col-span-4 border-t md:border-t-0 md:border-l border-slate-100 pt-4 md:pt-0 md:pl-5 space-y-1.5">
                <div className="text-xs font-medium text-slate-900">
                  Opus Audio Track (Priority 0)
                </div>
                <div className="font-mono text-xs tabular-nums text-slate-600 space-y-1">
                  <div>
                    Status:{' '}
                    <span
                      className={
                        snapshot.config.audioEnabled
                          ? 'text-emerald-700 font-semibold'
                          : 'text-slate-400'
                      }
                    >
                      {snapshot.config.audioEnabled
                        ? 'audio/opus Active'
                        : 'Muted / Off'}
                    </span>
                  </div>
                  <div>Frames (20 ms): {snapshot.publishedAudioFrames}</div>
                  <div>
                    Group: {snapshot.currentGroup} · Hub pending:{' '}
                    <span
                      className={
                        snapshot.hubPending
                          ? 'text-amber-700 font-semibold'
                          : 'text-slate-700'
                      }
                    >
                      {snapshot.hubPending ? 'Yes' : 'No'}
                    </span>
                  </div>
                </div>
              </div>
            </div>

            {/* Live MoQ Group / Object Ribbon */}
            <div className="mt-6 pt-5 border-t border-slate-100">
              <div className="flex flex-wrap items-center justify-between gap-2 mb-3">
                <div className="text-xs font-medium text-slate-900">
                  Live MoQ Object Ribbon (click any object to inspect 26-byte wire header)
                </div>
                <div className="text-xs text-slate-500">
                  K = Keyframe (new group) · F·K = Forced recovery · D = Delta
                </div>
              </div>

              {snapshot.recentRibbon.length === 0 ? (
                <div className="py-6 text-center text-xs text-slate-500 border border-dashed border-slate-200 rounded-lg">
                  Warming 4-frame AV1 encoder pipeline…
                </div>
              ) : (
                <div
                  className="flex items-center gap-1.5 overflow-x-auto pb-1.5"
                  data-testid="moq-object-ribbon"
                >
                  {snapshot.recentRibbon.slice(-15).map((obj) => {
                    const isLatestGroup = obj.group === snapshot.currentGroup;
                    const isSelected = inspectedObj?.sequence === obj.sequence;
                    return (
                      <button
                        key={obj.sequence}
                        type="button"
                        onClick={() => setSelectedObject(obj)}
                        aria-label={`Inspect object sequence ${obj.sequence} group ${obj.group} ${
                          obj.randomAccess ? 'keyframe' : 'delta'
                        }`}
                        className={`shrink-0 w-12 py-1.5 px-1 rounded-md border text-center transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-600 ${
                          obj.isForcedKeyframe
                            ? 'bg-blue-50 border-blue-400 text-blue-900'
                            : obj.randomAccess
                            ? 'bg-emerald-50 border-emerald-400 text-emerald-900'
                            : isLatestGroup
                            ? 'bg-slate-50 border-slate-300 text-slate-800'
                            : 'bg-white border-slate-200 text-slate-400'
                        } ${isSelected ? 'ring-2 ring-slate-900' : ''}`}
                      >
                        <div className="font-mono text-[10px] font-semibold leading-none">
                          {obj.isForcedKeyframe
                            ? 'F·K'
                            : obj.randomAccess
                            ? 'K'
                            : 'D'}
                        </div>
                        <div className="font-mono text-[11px] font-medium tabular-nums mt-1">
                          {obj.sequence}
                        </div>
                        <div className="font-mono text-[9px] tabular-nums opacity-75">
                          g{obj.group}
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}

              {/* Selected Object 26-Byte Wire Peek */}
              {inspectedObj && (
                <div className="mt-3 pt-3 border-t border-slate-100 flex flex-wrap items-center justify-between gap-3 text-xs">
                  <div className="font-mono text-slate-700 tabular-nums flex flex-wrap items-center gap-x-3 gap-y-1">
                    <span>
                      <strong>seq={inspectedObj.sequence}</strong>
                    </span>
                    <span aria-hidden="true">·</span>
                    <span>group={inspectedObj.group}</span>
                    <span aria-hidden="true">·</span>
                    <span>
                      {inspectedObj.codec ?? inspectedObj.rendition}
                    </span>
                    <span aria-hidden="true">·</span>
                    <span>
                      random_access={inspectedObj.randomAccess ? 'true' : 'false'}
                    </span>
                    <span aria-hidden="true">·</span>
                    <span>
                      wire={MEDIA_OBJECT_HEADER_BYTES + inspectedObj.payloadBytes} B (26B + {inspectedObj.payloadBytes} B)
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => onInspectObjectInWireView(inspectedObj)}
                    className="text-xs font-medium text-blue-700 hover:text-blue-900 underline underline-offset-2 whitespace-nowrap shrink-0 cursor-pointer"
                  >
                    Open 26-byte hex header →
                  </button>
                  <div tabIndex={0} role="region" aria-label="Media object details" className="w-full font-mono text-[11px] text-slate-500 overflow-x-auto whitespace-nowrap">
                    26B Header: {bytesToHexArray(inspectedObj.wireHeader).join(' ')}
                  </div>
                </div>
              )}
            </div>
          </section>

          {/* Multi-Subscriber Fan-Out Deck */}
          <section className="bg-white border border-slate-200 rounded-xl p-5">
            <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pb-4 border-b border-slate-100">
              <div className="min-w-0">
                <h2 className="font-display text-base font-semibold text-slate-900">
                  Subscribers & RecoveringDecoder Sessions
                </h2>
                <p className="text-xs text-slate-500 mt-0.5">
                  Shared QUIC session · audio/opus (prio 0) survives video congestion · 256 drop-oldest video queue
                </p>
              </div>
              <button
                type="button"
                onClick={onJoinLateSubscriber}
                disabled={isTerminated}
                className="inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium text-slate-900 bg-slate-100 hover:bg-slate-200 disabled:opacity-40 disabled:cursor-not-allowed rounded-lg transition-colors whitespace-nowrap shrink-0 cursor-pointer self-start sm:self-auto"
              >
                <Plus className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Join Late Subscriber</span>
              </button>
            </div>

            <div className="divide-y divide-slate-200" data-testid="subscriber-list">
              {snapshot.subscribers.map((sub) => {
                const isWaiting = sub.decoderState === 'Waiting';
                const isReconnecting = sub.terminationStatus === 'Reconnecting';
                const isErrored = sub.decoderState === 'Errored';
                const isEnded = sub.decoderState === 'Ended';
                const driftSign = sub.avSyncDriftMs >= 0 ? '+' : '';
                const retryRemaining =
                  sub.nextReconnectAtMs !== null
                    ? Math.max(0, sub.nextReconnectAtMs - snapshot.nowMs)
                    : 0;

                return (
                  <div
                    key={sub.id}
                    className="py-5 first:pt-4 last:pb-1 flex flex-col sm:flex-row gap-4 sm:items-start justify-between"
                    data-testid={`subscriber-row-${sub.id}`}
                  >
                    <div className="flex items-start gap-4 min-w-0">
                      <SubscriberVideoCanvas
                        controller={mediaController}
                        subscriberId={sub.id}
                        fallbackFrameIndex={
                          sub.lastDecodedObject
                            ? sub.lastDecodedObject.captureSeq
                            : null
                        }
                        frozen={isWaiting}
                        reconnecting={isReconnecting}
                        errored={isErrored}
                        ended={isEnded}
                        label={`${sub.label} real WebCodecs VideoDecoder output`}
                        width={142}
                        height={82}
                        testId={`subscriber-canvas-${sub.id}`}
                      />
                      <div className="space-y-1.5 min-w-0">
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                          <h3 className="font-display text-sm font-semibold text-slate-900">
                            {sub.label}
                          </h3>
                          <span aria-hidden="true" className="text-slate-300">
                            ·
                          </span>
                          <span
                            className={`inline-flex items-center gap-1 text-xs font-medium ${
                              isReconnecting
                                ? 'text-blue-700'
                                : isWaiting
                                ? 'text-amber-700'
                                : isErrored
                                ? 'text-red-700'
                                : isEnded || !sub.connected
                                ? 'text-slate-500'
                                : 'text-emerald-700'
                            }`}
                          >
                            {isReconnecting ? (
                              <RefreshCw className="w-3.5 h-3.5" aria-hidden="true" />
                            ) : isWaiting ? (
                              <AlertTriangle className="w-3.5 h-3.5" aria-hidden="true" />
                            ) : isErrored ? (
                              <ZapOff className="w-3.5 h-3.5" aria-hidden="true" />
                            ) : (
                              <CheckCircle2 className="w-3.5 h-3.5" aria-hidden="true" />
                            )}
                            <span>
                              {isReconnecting
                                ? `Reconnecting (attempt #${sub.reconnectAttempts} · ${retryRemaining} ms)`
                                : sub.connected
                                ? `Decoder: ${sub.decoderState}`
                                : sub.terminationStatus}
                            </span>
                          </span>
                        </div>

                        {/* Video & ABR telemetry row */}
                        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-xs text-slate-600 tabular-nums">
                          <span className="text-slate-900 font-medium">
                            {sub.activeRendition}
                            {sub.pendingRendition
                              ? ` → ${sub.pendingRendition}`
                              : ''}
                          </span>
                          <span aria-hidden="true" className="text-slate-300">
                            ·
                          </span>
                          <span>Video: {sub.decodedCount}</span>
                          <span aria-hidden="true" className="text-slate-300">
                            ·
                          </span>
                          <span>Skipped: {sub.skippedObjects}</span>
                          {sub.congestionVideoShed > 0 && (
                            <>
                              <span aria-hidden="true" className="text-slate-300">
                                ·
                              </span>
                              <span className="text-amber-700">
                                Shed: {sub.congestionVideoShed}
                              </span>
                            </>
                          )}
                          <span aria-hidden="true" className="text-slate-300">
                            ·
                          </span>
                          <span>
                            Queue: {sub.queueDepth}/{sub.queueCapacity}
                          </span>
                        </div>

                        {/* Phase 7+ Opus Audio & A/V Sync telemetry row */}
                        {snapshot.config.audioEnabled && (
                          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-xs tabular-nums">
                            <span className="inline-flex items-center gap-1 text-emerald-700 font-medium">
                              <Volume2 className="w-3.5 h-3.5" aria-hidden="true" />
                              <span>Opus: {sub.audioDecodedFrames} f</span>
                            </span>
                            <span aria-hidden="true" className="text-slate-300">
                              ·
                            </span>
                            <span className="text-slate-600">
                              A/V drift: {driftSign}
                              {sub.avSyncDriftMs} ms
                            </span>
                            <span aria-hidden="true" className="text-slate-300">
                              ·
                            </span>
                            <span className="text-slate-600">
                              Jitter: {sub.audioJitterBufferMs} ms
                            </span>
                            {snapshot.relay.active && (
                              <>
                                <span aria-hidden="true" className="text-slate-300">
                                  ·
                                </span>
                                <span className="text-slate-500">
                                  Relay budget: {sub.relayLatencyBudgetMs} ms
                                </span>
                              </>
                            )}
                          </div>
                        )}

                        {/* Audio-Only Fallback Indicator when video is waiting for keyframe recovery */}
                        {sub.audioOnlyFallback && (
                          <div
                            className="text-xs font-medium text-amber-800 flex items-center gap-1.5"
                            data-testid={`audio-fallback-${sub.id}`}
                          >
                            <Volume2 className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                            <span>
                              Audio-only fallback active: Opus audio continuing uninterrupted while video awaits keyframe recovery
                            </span>
                          </div>
                        )}

                        {/* Recovery / Reconnect / Late Join metadata row */}
                        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-xs text-slate-500 tabular-nums">
                          <span>Requests: {sub.requestsSent}</span>
                          <span aria-hidden="true" className="text-slate-300">
                            ·
                          </span>
                          <span>Recoveries: {sub.recoveryCount}</span>
                          {sub.reconnectionsCompleted > 0 && (
                            <>
                              <span aria-hidden="true" className="text-slate-300">
                                ·
                              </span>
                              <span className="text-blue-700 font-medium">
                                Reconnects: {sub.reconnectionsCompleted}
                              </span>
                            </>
                          )}
                          {sub.lastRecoveryLatencyMs !== null && (
                            <>
                              <span aria-hidden="true" className="text-slate-300">
                                ·
                              </span>
                              <span className="text-blue-700 font-medium">
                                Last recovery: {sub.lastRecoveryLatencyMs} ms
                              </span>
                            </>
                          )}
                          {sub.firstObjectGroup !== null && sub.role === 'late' && (
                            <>
                              <span aria-hidden="true" className="text-slate-300">
                                ·
                              </span>
                              <span className="text-emerald-700">
                                Joined g{sub.firstObjectGroup} seq{' '}
                                {sub.firstObjectSequence} (keyframe=
                                {sub.firstObjectRandomAccess ? 'true' : 'false'})
                              </span>
                            </>
                          )}
                        </div>
                      </div>
                    </div>

                    {/* Per-Subscriber Actions */}
                    <div className="flex flex-wrap sm:flex-col items-stretch sm:items-end gap-2 shrink-0">
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          disabled={!sub.connected || isTerminated}
                          onClick={() => onInjectLoss(sub.id, 2)}
                          aria-label={`Inject 2-object loss on ${sub.label}`}
                          className="px-2.5 py-1.5 text-xs font-medium text-amber-900 bg-amber-50 hover:bg-amber-100 border border-amber-200 disabled:opacity-40 disabled:cursor-not-allowed rounded-md transition-colors whitespace-nowrap cursor-pointer"
                        >
                          Inject Loss
                        </button>
                        <button
                          type="button"
                          disabled={!sub.connected || isTerminated}
                          onClick={() => onSimulateLinkDrop(sub.id)}
                          aria-label={`Simulate link drop on ${sub.label}`}
                          className="inline-flex items-center gap-1 px-2.5 py-1.5 text-xs font-medium text-blue-900 bg-blue-50 hover:bg-blue-100 border border-blue-200 disabled:opacity-40 disabled:cursor-not-allowed rounded-md transition-colors whitespace-nowrap cursor-pointer"
                        >
                          <WifiOff className="w-3.5 h-3.5" aria-hidden="true" />
                          <span>Drop Link</span>
                        </button>
                      </div>
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          disabled={!sub.connected || isTerminated}
                          onClick={() => onToggleSlowMode(sub.id)}
                          aria-pressed={sub.slowMode}
                          aria-label={`Toggle slow reader on ${sub.label}`}
                          className={`px-2.5 py-1.5 text-xs font-medium border rounded-md transition-colors whitespace-nowrap disabled:opacity-40 cursor-pointer ${
                            sub.slowMode
                              ? 'bg-slate-900 text-white border-slate-900'
                              : 'bg-white text-slate-700 border-slate-200 hover:bg-slate-50'
                          }`}
                        >
                          {sub.slowMode ? 'Slow: On' : 'Slow: Off'}
                        </button>
                        <button
                          type="button"
                          disabled={!sub.connected && !isReconnecting}
                          onClick={() => onDropSubscriber(sub.id)}
                          aria-label={`Drop session for ${sub.label}`}
                          className="inline-flex items-center gap-1 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:text-red-700 bg-white hover:bg-red-50 border border-slate-200 disabled:opacity-40 rounded-md transition-colors whitespace-nowrap cursor-pointer"
                        >
                          <UserMinus className="w-3.5 h-3.5" aria-hidden="true" />
                          <span>Drop</span>
                        </button>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </section>
        </div>

        {/* RIGHT CONTROL, HARDENING & OBSERVABILITY DECK (4 cols) */}
        <aside className="xl:col-span-4 space-y-6">
          {/* Stream, ABR & Audio Controls */}
          <section className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
            <h2 className="font-display text-sm font-semibold text-slate-900">
              Stream, ABR & Congestion Controls
            </h2>

            <div className="grid grid-cols-3 gap-2">
              <button
                type="button"
                onClick={onTogglePause}
                disabled={isTerminated}
                className="inline-flex items-center justify-center gap-1.5 px-3 py-2 text-xs font-medium text-slate-900 bg-slate-100 hover:bg-slate-200 disabled:opacity-40 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
              >
                {snapshot.status === 'Running' ? (
                  <>
                    <Pause className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>Pause</span>
                  </>
                ) : (
                  <>
                    <Play className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>Play</span>
                  </>
                )}
              </button>
              <button
                type="button"
                onClick={onStep}
                disabled={isTerminated}
                className="inline-flex items-center justify-center gap-1.5 px-3 py-2 text-xs font-medium text-slate-900 bg-slate-100 hover:bg-slate-200 disabled:opacity-40 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
              >
                <StepForward className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Step</span>
              </button>
              <button
                type="button"
                onClick={onReset}
                className="inline-flex items-center justify-center gap-1.5 px-3 py-2 text-xs font-medium text-slate-900 bg-slate-100 hover:bg-slate-200 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
              >
                <RotateCcw className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Reset</span>
              </button>
            </div>

            <div className="pt-3 border-t border-slate-100 grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={onGracefulFinish}
                disabled={isTerminated}
                className="inline-flex items-center justify-center gap-1.5 px-3 py-2 text-xs font-medium text-slate-800 bg-white hover:bg-slate-50 border border-slate-200 disabled:opacity-40 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
              >
                <StopCircle className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Graceful Finish</span>
              </button>
              <button
                type="button"
                onClick={onAbortPublication}
                disabled={isTerminated}
                className="inline-flex items-center justify-center gap-1.5 px-3 py-2 text-xs font-medium text-red-700 bg-red-50 hover:bg-red-100 border border-red-200 disabled:opacity-40 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
              >
                <ZapOff className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Abort Publication</span>
              </button>
            </div>

            {/* Phase 7+ Bandwidth / Congestion & ABR Controls */}
            <div className="pt-4 border-t border-slate-100 space-y-3.5">
              <div>
                <div className="flex justify-between text-xs mb-1">
                  <label htmlFor="bw-slider" className="font-medium text-slate-700">
                    Link Bandwidth Budget
                  </label>
                  <span className="font-mono text-slate-900 tabular-nums">
                    {snapshot.config.bandwidthKbps} kbps
                  </span>
                </div>
                <input
                  id="bw-slider"
                  type="range"
                  min={150}
                  max={2500}
                  step={50}
                  value={snapshot.config.bandwidthKbps}
                  onChange={(e) =>
                    onUpdateConfig({ bandwidthKbps: Number(e.target.value) })
                  }
                  className="w-full accent-blue-600 cursor-pointer"
                />
                <div className="flex justify-between text-[11px] font-mono text-slate-600">
                  <span>180p (150k)</span>
                  <span>360p (650k)</span>
                  <span>720p (1.8M+)</span>
                </div>
              </div>

              <div className="space-y-2 pt-1">
                <label className="flex items-center justify-between gap-2 text-xs text-slate-700 cursor-pointer">
                  <span className="font-medium">
                    Adaptive Bitrate (ABR at group boundary)
                  </span>
                  <input
                    type="checkbox"
                    checked={snapshot.config.abrEnabled}
                    onChange={(e) =>
                      onUpdateConfig({ abrEnabled: e.target.checked })
                    }
                    className="h-4 w-4 rounded border-slate-300 text-blue-600 focus:ring-blue-600"
                  />
                </label>

                <label className="flex items-center justify-between gap-2 text-xs text-slate-700 cursor-pointer">
                  <span className="font-medium">
                    Companion Opus Audio Track (QUIC prio 0)
                  </span>
                  <input
                    type="checkbox"
                    checked={snapshot.config.audioEnabled}
                    onChange={(e) =>
                      onUpdateConfig({ audioEnabled: e.target.checked })
                    }
                    className="h-4 w-4 rounded border-slate-300 text-blue-600 focus:ring-blue-600"
                  />
                </label>

                <label className="flex items-center justify-between gap-2 text-xs text-slate-700 cursor-pointer">
                  <span className="font-medium">
                    Auto-Reconnect (Exponential Backoff)
                  </span>
                  <input
                    type="checkbox"
                    checked={snapshot.config.autoReconnect}
                    onChange={(e) =>
                      onUpdateConfig({ autoReconnect: e.target.checked })
                    }
                    className="h-4 w-4 rounded border-slate-300 text-blue-600 focus:ring-blue-600"
                  />
                </label>
              </div>
            </div>

            {/* Capture & Encoder Parameters */}
            <div className="pt-4 border-t border-slate-100 space-y-3.5">
              <div>
                <div className="flex justify-between text-xs mb-1">
                  <label htmlFor="fps-slider" className="font-medium text-slate-700">
                    Capture Frame Rate
                  </label>
                  <span className="font-mono text-slate-900 tabular-nums">
                    {snapshot.config.fps} fps
                  </span>
                </div>
                <input
                  id="fps-slider"
                  type="range"
                  min={4}
                  max={30}
                  step={1}
                  value={snapshot.config.fps}
                  onChange={(e) =>
                    onUpdateConfig({ fps: Number(e.target.value) })
                  }
                  className="w-full accent-blue-600 cursor-pointer"
                />
              </div>

              <div>
                <div className="flex justify-between text-xs mb-1">
                  <label htmlFor="kf-slider" className="font-medium text-slate-700">
                    Periodic Keyframe Interval
                  </label>
                  <span className="font-mono text-slate-900 tabular-nums">
                    {snapshot.config.keyframeInterval === 0
                      ? 'Off (Recovery Only)'
                      : `${snapshot.config.keyframeInterval} frames`}
                  </span>
                </div>
                <input
                  id="kf-slider"
                  type="range"
                  min={0}
                  max={40}
                  step={2}
                  value={snapshot.config.keyframeInterval}
                  onChange={(e) =>
                    onUpdateConfig({ keyframeInterval: Number(e.target.value) })
                  }
                  className="w-full accent-blue-600 cursor-pointer"
                />
              </div>

              <div>
                <div className="flex justify-between text-xs mb-1">
                  <label htmlFor="throttle-slider" className="font-medium text-slate-700">
                    Hub min_interval Throttle
                  </label>
                  <span className="font-mono text-slate-900 tabular-nums">
                    {snapshot.config.hubMinIntervalMs} ms
                  </span>
                </div>
                <input
                  id="throttle-slider"
                  type="range"
                  min={100}
                  max={2000}
                  step={100}
                  value={snapshot.config.hubMinIntervalMs}
                  onChange={(e) =>
                    onUpdateConfig({ hubMinIntervalMs: Number(e.target.value) })
                  }
                  className="w-full accent-blue-600 cursor-pointer"
                />
              </div>

              <div className="pt-1 space-y-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-medium text-slate-700">
                    Raw Frame Queue Policy
                  </span>
                  <div className="inline-flex p-0.5 bg-slate-100 rounded-md">
                    {(['DropOldest', 'Lossless'] as QueuePolicy[]).map((pol) => (
                      <button
                        key={pol}
                        type="button"
                        onClick={() => onUpdateConfig({ queuePolicy: pol })}
                        className={`px-2.5 py-1 text-xs font-medium rounded transition-colors cursor-pointer ${
                          snapshot.config.queuePolicy === pol
                            ? 'bg-white text-slate-900 shadow-xs'
                            : 'text-slate-600 hover:text-slate-900'
                        }`}
                      >
                        {pol}
                      </button>
                    ))}
                  </div>
                </div>

                <label className="flex items-center justify-between gap-2 text-xs text-slate-700 cursor-pointer">
                  <span className="font-medium">
                    Simulate Encoder Overload (drop raw frames)
                  </span>
                  <input
                    type="checkbox"
                    checked={snapshot.config.encoderOverload}
                    onChange={(e) =>
                      onUpdateConfig({ encoderOverload: e.target.checked })
                    }
                    className="h-4 w-4 rounded border-slate-300 text-blue-600 focus:ring-blue-600"
                  />
                </label>
              </div>
            </div>
          </section>

          {/* Phase 7+ Hostile-Peer Hardening Attack Simulator */}
          <section className="bg-white border border-slate-200 rounded-xl p-5 space-y-3.5">
            <div className="flex items-center justify-between gap-2">
              <div className="inline-flex items-center gap-1.5">
                <ShieldAlert className="w-4 h-4 text-red-700" aria-hidden="true" />
                <h2 className="font-display text-sm font-semibold text-slate-900">
                  Simulate Hostile Peer
                </h2>
              </div>
              <span className="font-mono text-[11px] text-slate-500 tabular-nums">
                cap: {snapshot.hardening.maxControlObjectBytes} B · max {snapshot.hardening.maxConcurrentQuicStreams} streams
              </span>
            </div>

            <div className="grid grid-cols-1 gap-2">
              <button
                type="button"
                onClick={onSimulateOversizedControl}
                className="w-full px-3 py-2 text-left text-xs font-medium text-red-900 bg-red-50 hover:bg-red-100 border border-red-200 rounded-lg transition-colors cursor-pointer"
              >
                Oversized Control Frame (64 KB &gt; 10 B cap)
              </button>
              <button
                type="button"
                onClick={onSimulateKeyframeFlood}
                className="w-full px-3 py-2 text-left text-xs font-medium text-amber-900 bg-amber-50 hover:bg-amber-100 border border-amber-200 rounded-lg transition-colors cursor-pointer"
              >
                Keyframe Request Flood (burst &lt; 100 ms)
              </button>
              <button
                type="button"
                onClick={onSimulateStreamPileup}
                className="w-full px-3 py-2 text-left text-xs font-medium text-slate-900 bg-slate-100 hover:bg-slate-200 border border-slate-200 rounded-lg transition-colors cursor-pointer"
              >
                QUIC Stream Pile-Up (16 &gt; 8 max streams)
              </button>
            </div>

            <dl
              className="grid grid-cols-2 gap-x-4 gap-y-2 text-xs font-mono tabular-nums pt-1"
              data-testid="hardening-counters"
            >
              <div className="flex justify-between border-b border-slate-100 pb-1">
                <dt className="text-slate-500">rejected_ctrl</dt>
                <dd className="text-red-700 font-semibold">
                  {snapshot.hardening.rejectedControlFrames}
                </dd>
              </div>
              <div className="flex justify-between border-b border-slate-100 pb-1">
                <dt className="text-slate-500">rate_limited</dt>
                <dd className="text-amber-700 font-semibold">
                  {snapshot.hardening.rateLimitedRequests}
                </dd>
              </div>
              <div className="flex justify-between">
                <dt className="text-slate-500">stream_quota</dt>
                <dd className="text-slate-900 font-semibold">
                  {snapshot.hardening.streamQuotaViolations}
                </dd>
              </div>
              <div className="flex justify-between">
                <dt className="text-slate-500">evicted_peers</dt>
                <dd className="text-red-700 font-semibold">
                  {snapshot.hardening.evictedHostileSessions}
                </dd>
              </div>
            </dl>

            {snapshot.hardening.lastDefenseAction && (
              <p className="text-xs text-slate-600 pt-2 border-t border-slate-100 leading-relaxed">
                {snapshot.hardening.lastDefenseAction}
              </p>
            )}
          </section>

          {/* KeyframeRequests Hub Telemetry (Phase 6D) */}
          <section className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="font-display text-sm font-semibold text-slate-900">
                KeyframeRequests Hub
              </h2>
              <span className="font-mono text-xs text-slate-500 tabular-nums">
                {snapshot.hubStats.controlSessions} control sessions
              </span>
            </div>
            <dl className="grid grid-cols-2 gap-x-4 gap-y-2 text-xs font-mono tabular-nums pt-1">
              <div className="flex justify-between border-b border-slate-100 pb-1">
                <dt className="text-slate-500">received</dt>
                <dd className="text-slate-900 font-semibold">
                  {snapshot.hubStats.received}
                </dd>
              </div>
              <div className="flex justify-between border-b border-slate-100 pb-1">
                <dt className="text-slate-500">forced</dt>
                <dd className="text-blue-700 font-semibold">
                  {snapshot.hubStats.forced}
                </dd>
              </div>
              <div className="flex justify-between border-b border-slate-100 pb-1">
                <dt className="text-slate-500">coalesced</dt>
                <dd className="text-slate-900">{snapshot.hubStats.coalesced}</dd>
              </div>
              <div className="flex justify-between border-b border-slate-100 pb-1">
                <dt className="text-slate-500">deferred</dt>
                <dd className="text-slate-900">{snapshot.hubStats.deferred}</dd>
              </div>
              <div className="flex justify-between">
                <dt className="text-slate-500">rate_limited</dt>
                <dd className="text-slate-900">{snapshot.hubStats.rateLimited}</dd>
              </div>
              <div className="flex justify-between">
                <dt className="text-slate-500">periodic_sat</dt>
                <dd className="text-slate-900">
                  {snapshot.hubStats.satisfiedByPeriodic}
                </dd>
              </div>
            </dl>
          </section>

          {/* Real-Time Recovery, ABR & Hardening Event Feed */}
          <section className="bg-white border border-slate-200 rounded-xl p-5 space-y-3">
            <h2 className="font-display text-sm font-semibold text-slate-900">
              Observability Event Trace
            </h2>
            {snapshot.events.length === 0 ? (
              <p className="text-xs text-slate-500 leading-relaxed">
                Stream running cleanly with zero recovery or hardening events. Try{' '}
                <strong>Inject Loss</strong>, <strong>Drop Link</strong>, lower{' '}
                <strong>Bandwidth</strong>, or launch a <strong>Hostile Peer</strong> test.
              </p>
            ) : (
              <ul
                className="space-y-2.5 max-h-72 overflow-y-auto pr-1"
                data-testid="event-trace-list"
              >
                {snapshot.events.slice(0, 16).map((ev) => (
                  <li
                    key={ev.id}
                    className="text-xs pb-2 border-b border-slate-100 last:border-b-0 last:pb-0"
                  >
                    <div className="flex items-center justify-between gap-2 font-mono text-[11px] tabular-nums">
                      <span
                        className={`font-semibold ${
                          ev.kind === 'LossDetected' ||
                          ev.kind === 'PublicationAborted' ||
                          ev.kind === 'HostileControlRejected' ||
                          ev.kind === 'HostileSessionEvicted'
                            ? 'text-red-700'
                            : ev.kind === 'RecoveryComplete' ||
                              ev.kind === 'KeyframeDecoded' ||
                              ev.kind === 'LateJoin' ||
                              ev.kind === 'ReconnectComplete'
                            ? 'text-emerald-700'
                            : ev.kind === 'AbrSwitch' ||
                              ev.kind === 'ReconnectScheduled'
                            ? 'text-amber-700'
                            : 'text-blue-700'
                        }`}
                      >
                        {ev.kind}
                      </span>
                      <span className="text-slate-400">{ev.atMs} ms</span>
                    </div>
                    <div className="text-slate-800 mt-0.5 leading-snug">
                      <span className="font-medium text-slate-900">
                        {ev.actor}:
                      </span>{' '}
                      {ev.detail}
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </aside>
      </div>
    </div>
  );
};
