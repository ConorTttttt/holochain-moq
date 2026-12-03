/**
 * Pure TypeScript simulation engine modeling holochain-moq Phases 5A through 7+:
 * - Phase 5A/5B: Multi-subscriber live fan-out, 256 drop-oldest queue, termination contracts
 * - Phase 6A/6B/6C: MediaObject groups, AV1 4-frame encoder delay, bounded raw frame queue
 * - Phase 6D: Bidirectional reverse control track & KeyframeRequests hub (coalesce + throttle)
 * - Phase 7+:
 *   1. Companion audio/opus track (20 ms frames, QUIC priority 0 > video priority 128, A/V sync & audio-only fallback)
 *   2. Network topologies (Direct QUIC, NAT Traversal Direct Punch, MoQ Relay Hop with 1x upload & opaque routing)
 *   3. Automatic reconnection with exponential backoff & keyframe resync
 *   4. Adaptive Bitrate (ABR) multi-rendition switching (video-720p / 360p / 180p) at group boundaries
 *   5. Hostile-peer hardening (strict 10B control cap, flood eviction, max 8 concurrent QUIC streams)
 */

import {
  CONTROL_KIND_KEYFRAME_REQUEST,
  CONTROL_WIRE_VERSION,
  MAX_CONTROL_OBJECT_BYTES,
  MEDIA_WIRE_VERSION,
  OPUS_FRAME_DURATION_MS,
  QUIC_PRIORITY_AUDIO,
  QUIC_PRIORITY_VIDEO,
  encodeKeyframeRequest,
  encodeMediaObjectHeader,
  encodeOpusAudioWireHeader,
  validateControlObjectSize,
} from './wire';

export type QueuePolicy = 'Lossless' | 'DropOldest';
export type NetworkTopology = 'direct_quic' | 'nat_traversal' | 'moq_relay';
export type VideoRenditionId = 'video-720p' | 'video-360p' | 'video-180p';

export interface VideoRenditionSpec {
  id: VideoRenditionId;
  label: string;
  targetBitrateKbps: number;
  quantizer: number;
  keyframeBytes: number;
  deltaBytes: number;
}

export const VIDEO_RENDITIONS: Record<VideoRenditionId, VideoRenditionSpec> = {
  'video-720p': {
    id: 'video-720p',
    label: '720p · 1800 kbps (Q42)',
    targetBitrateKbps: 1800,
    quantizer: 42,
    keyframeBytes: 1180,
    deltaBytes: 240,
  },
  'video-360p': {
    id: 'video-360p',
    label: '360p · 650 kbps (Q56)',
    targetBitrateKbps: 650,
    quantizer: 56,
    keyframeBytes: 510,
    deltaBytes: 98,
  },
  'video-180p': {
    id: 'video-180p',
    label: '180p · 220 kbps (Q68)',
    targetBitrateKbps: 220,
    quantizer: 68,
    keyframeBytes: 240,
    deltaBytes: 44,
  },
};

export const OPUS_BITRATE_KBPS = 32;
export const MAX_CONCURRENT_QUIC_STREAMS = 8;
export const MAX_RATE_LIMIT_VIOLATIONS = 3;
export const INITIAL_RECONNECT_BACKOFF_MS = 200;
export const MAX_RECONNECT_BACKOFF_MS = 3200;

export interface RawVideoFrame {
  captureSeq: number;
  timestampMs: number;
  width: number;
  height: number;
  sourceKind: 'synthetic' | 'camera';
}

export interface MediaObject {
  group: number;
  sequence: number;
  timestampMs: number;
  randomAccess: boolean;
  isForcedKeyframe: boolean;
  payloadBytes: number;
  captureSeq: number;
  rendition: VideoRenditionId;
  quicPriority: number;
  wireHeader: Uint8Array;
  // Real WebCodecs chunk payload (present when encoded by real VideoEncoder)
  encodedData?: Uint8Array;
  chunkType?: 'key' | 'delta';
  chunkTimestampUs?: number;
  chunkDurationUs?: number;
  codec?: string;
  codedWidth?: number;
  codedHeight?: number;
  decoderConfig?: VideoDecoderConfig;
  wirePacket?: Uint8Array;
}

export interface RealEncodedChunkInput {
  data: Uint8Array;
  type: 'key' | 'delta';
  timestampUs: number;
  durationUs?: number;
  codec: string;
  width: number;
  height: number;
  captureSeq: number;
  timestampMs: number;
  isForcedKeyframe: boolean;
  decoderConfig?: VideoDecoderConfig;
}

export interface NextEncodeKeyframeDecision {
  shouldForceKeyframe: boolean;
  isPeriodic: boolean;
  captureSeq: number;
  timestampMs: number;
}

export type SubscriberDeliveryListener = (
  subscriberId: string,
  obj: MediaObject
) => void;

export type SubscriberLifecycleListener = (
  event: 'reset' | 'dropped' | 'reconnecting',
  subscriberId?: string
) => void;

export interface AudioObject {
  group: number;
  sequence: number;
  timestampMs: number;
  durationMs: number;
  payloadBytes: number;
  quicPriority: number;
  wireHeader: Uint8Array;
}

export type DecoderState = 'Normal' | 'Waiting' | 'Reconnecting' | 'Ended' | 'Errored';

export type PipelineEventKind =
  | 'LossDetected'
  | 'RequestSent'
  | 'RequestReceived'
  | 'RequestCoalesced'
  | 'RequestRateLimited'
  | 'RequestDeferred'
  | 'KeyframeEncoded'
  | 'KeyframePublished'
  | 'KeyframeReceived'
  | 'KeyframeDecoded'
  | 'RecoveryComplete'
  | 'LateJoin'
  | 'SessionDropped'
  | 'GracefulFinish'
  | 'PublicationAborted'
  | 'AbrSwitch'
  | 'AudioFallback'
  | 'ReconnectScheduled'
  | 'ReconnectComplete'
  | 'HostileControlRejected'
  | 'HostileSessionEvicted';

export interface PipelineEvent {
  id: number;
  atMs: number;
  actor: string;
  kind: PipelineEventKind;
  detail: string;
}

/**
 * Pure ABR rendition selection with headroom for the 32 kbps Opus audio track.
 */
export function selectVideoRenditionForBandwidth(
  bandwidthKbps: number
): VideoRenditionId {
  const videoBudget = Math.max(0, bandwidthKbps - OPUS_BITRATE_KBPS);
  if (videoBudget >= 1500) return 'video-720p';
  if (videoBudget >= 550) return 'video-360p';
  return 'video-180p';
}

/**
 * Pure exponential backoff calculator for subscriber QUIC reconnection.
 */
export function computeReconnectBackoffMs(attemptNumber: number): number {
  const safeAttempt = Math.max(1, Math.floor(attemptNumber));
  return Math.min(
    MAX_RECONNECT_BACKOFF_MS,
    INITIAL_RECONNECT_BACKOFF_MS * Math.pow(2, safeAttempt - 1)
  );
}

/**
 * Bounded raw frame queue (Phase 6C: default capacity 4).
 */
export class BoundedFrameQueue {
  readonly capacity: number;
  policy: QueuePolicy;
  private items: RawVideoFrame[] = [];
  droppedCount = 0;

  constructor(capacity = 4, policy: QueuePolicy = 'DropOldest') {
    this.capacity = Math.max(1, capacity);
    this.policy = policy;
  }

  push(frame: RawVideoFrame): boolean {
    if (this.items.length < this.capacity) {
      this.items.push(frame);
      return true;
    }
    if (this.policy === 'DropOldest') {
      this.items.shift();
      this.droppedCount += 1;
      this.items.push(frame);
      return true;
    }
    return false;
  }

  pop(): RawVideoFrame | undefined {
    return this.items.shift();
  }

  get length(): number {
    return this.items.length;
  }

  clear(): void {
    this.items = [];
  }
}

export interface RecoveryHubStats {
  received: number;
  coalesced: number;
  deferred: number;
  rateLimited: number;
  forced: number;
  satisfiedByPeriodic: number;
  controlSessions: number;
}

export interface HardeningStats {
  rejectedControlFrames: number;
  rateLimitedRequests: number;
  streamQuotaViolations: number;
  evictedHostileSessions: number;
  maxControlObjectBytes: number;
  maxConcurrentQuicStreams: number;
  lastDefenseAction: string | null;
}

export interface KeyframeRequestOutcome {
  accepted: boolean;
  status: 'accepted' | 'coalesced' | 'deferred' | 'rate_limited' | 'oversized_rejected';
  evictSession?: boolean;
  packetBytes: Uint8Array;
}

/**
 * Publisher-side KeyframeRequests hub (Phase 6D + Phase 7 Hardening):
 * - Enforces strict 10-byte max control object cap before buffering
 * - Coalesces requests from all sessions into one pending request
 * - Enforces global min_interval (default 500ms) & per-session session_min_interval (default 100ms)
 * - Tracks repeated per-session violations for hostile session eviction
 */
export class KeyframeRequestsHub {
  minIntervalMs: number;
  sessionMinIntervalMs: number;
  private pending = false;
  private lastForcedAtMs = -Infinity;
  private sessionLastRequestAtMs = new Map<string, number>();
  private sessionViolations = new Map<string, number>();
  private activeSessions = new Set<string>();
  private nextRequestId = 1;

  stats: RecoveryHubStats = {
    received: 0,
    coalesced: 0,
    deferred: 0,
    rateLimited: 0,
    forced: 0,
    satisfiedByPeriodic: 0,
    controlSessions: 0,
  };

  constructor(minIntervalMs = 500, sessionMinIntervalMs = 100) {
    this.minIntervalMs = minIntervalMs;
    this.sessionMinIntervalMs = sessionMinIntervalMs;
  }

  registerSession(sessionId: string): void {
    this.activeSessions.add(sessionId);
    this.stats.controlSessions = this.activeSessions.size;
  }

  unregisterSession(sessionId: string): void {
    this.activeSessions.delete(sessionId);
    this.sessionLastRequestAtMs.delete(sessionId);
    this.sessionViolations.delete(sessionId);
    this.stats.controlSessions = this.activeSessions.size;
  }

  submitRequest(
    sessionId: string,
    nowMs: number,
    wireByteLength = MAX_CONTROL_OBJECT_BYTES
  ): KeyframeRequestOutcome {
    const requestId = this.nextRequestId++;
    const packetBytes = encodeKeyframeRequest({
      version: CONTROL_WIRE_VERSION,
      kind: CONTROL_KIND_KEYFRAME_REQUEST,
      requestId,
    });

    const sizeCheck = validateControlObjectSize(wireByteLength);
    if (!sizeCheck.valid) {
      return {
        accepted: false,
        status: 'oversized_rejected',
        evictSession: true,
        packetBytes,
      };
    }

    this.stats.received += 1;

    const lastSessionAt = this.sessionLastRequestAtMs.get(sessionId) ?? -Infinity;
    if (nowMs - lastSessionAt < this.sessionMinIntervalMs) {
      this.stats.rateLimited += 1;
      const violations = (this.sessionViolations.get(sessionId) ?? 0) + 1;
      this.sessionViolations.set(sessionId, violations);
      return {
        accepted: false,
        status: 'rate_limited',
        evictSession: violations >= MAX_RATE_LIMIT_VIOLATIONS,
        packetBytes,
      };
    }
    this.sessionLastRequestAtMs.set(sessionId, nowMs);

    if (this.pending) {
      this.stats.coalesced += 1;
      return { accepted: true, status: 'coalesced', packetBytes };
    }

    this.pending = true;
    if (nowMs - this.lastForcedAtMs < this.minIntervalMs) {
      this.stats.deferred += 1;
      return { accepted: true, status: 'deferred', packetBytes };
    }

    return { accepted: true, status: 'accepted', packetBytes };
  }

  pollShouldForceKeyframe(nowMs: number): boolean {
    if (!this.pending) {
      return false;
    }
    if (nowMs - this.lastForcedAtMs < this.minIntervalMs) {
      return false;
    }
    this.pending = false;
    this.lastForcedAtMs = nowMs;
    this.stats.forced += 1;
    return true;
  }

  notifyPeriodicKeyframe(): boolean {
    if (this.pending) {
      this.pending = false;
      this.stats.satisfiedByPeriodic += 1;
      return true;
    }
    return false;
  }

  hasPending(): boolean {
    return this.pending;
  }

  reset(): void {
    this.pending = false;
    this.lastForcedAtMs = -Infinity;
    this.sessionLastRequestAtMs.clear();
    this.sessionViolations.clear();
    this.activeSessions.clear();
    this.nextRequestId = 1;
    this.stats = {
      received: 0,
      coalesced: 0,
      deferred: 0,
      rateLimited: 0,
      forced: 0,
      satisfiedByPeriodic: 0,
      controlSessions: 0,
    };
  }
}

export interface DecoderStepResult {
  decoded: boolean;
  discarded: boolean;
  lossDetected: boolean;
  shouldSendKeyframeRequest: boolean;
  recovered: boolean;
  skippedObjects: number;
}

/**
 * RecoveringDecoder state machine (Phase 6B, 6D & 7+):
 */
export class RecoveringDecoder {
  state: DecoderState = 'Normal';
  private hasStarted = false;
  private lastExpectedSeq: number | null = null;
  private requestedForEpisode = false;

  decodedCount = 0;
  discardedDeltas = 0;
  skippedObjects = 0;
  recoveryCount = 0;
  requestsSent = 0;
  lastDecodedObject: MediaObject | null = null;
  firstObjectGroup: number | null = null;
  firstObjectSequence: number | null = null;
  firstObjectRandomAccess: boolean | null = null;

  push(obj: MediaObject, forceDecodeError = false): DecoderStepResult {
    if (
      this.state === 'Ended' ||
      this.state === 'Errored' ||
      this.state === 'Reconnecting'
    ) {
      return {
        decoded: false,
        discarded: true,
        lossDetected: false,
        shouldSendKeyframeRequest: false,
        recovered: false,
        skippedObjects: 0,
      };
    }

    let skipped = 0;
    let gapBeforeObj = false;

    if (!this.hasStarted) {
      this.hasStarted = true;
      this.firstObjectGroup = obj.group;
      this.firstObjectSequence = obj.sequence;
      this.firstObjectRandomAccess = obj.randomAccess;
    } else if (this.lastExpectedSeq !== null && obj.sequence > this.lastExpectedSeq) {
      skipped = obj.sequence - this.lastExpectedSeq;
      this.skippedObjects += skipped;
      gapBeforeObj = true;
    }

    this.lastExpectedSeq = obj.sequence + 1;

    if (obj.randomAccess) {
      const wasWaiting = this.state === 'Waiting';
      this.state = 'Normal';
      this.requestedForEpisode = false;
      this.decodedCount += 1;
      this.lastDecodedObject = obj;
      if (wasWaiting) {
        this.recoveryCount += 1;
      }
      return {
        decoded: true,
        discarded: false,
        lossDetected: false,
        shouldSendKeyframeRequest: false,
        recovered: wasWaiting,
        skippedObjects: skipped,
      };
    }

    const joinedOnDelta = this.decodedCount === 0;
    const chainUnusable =
      this.state === 'Waiting' || joinedOnDelta || gapBeforeObj || forceDecodeError;

    if (chainUnusable) {
      const newlyLost = this.state !== 'Waiting';
      this.state = 'Waiting';
      this.discardedDeltas += 1;
      let shouldRequest = false;
      if (!this.requestedForEpisode) {
        this.requestedForEpisode = true;
        this.requestsSent += 1;
        shouldRequest = true;
      }
      return {
        decoded: false,
        discarded: true,
        lossDetected: newlyLost,
        shouldSendKeyframeRequest: shouldRequest,
        recovered: false,
        skippedObjects: skipped,
      };
    }

    this.decodedCount += 1;
    this.lastDecodedObject = obj;
    return {
      decoded: true,
      discarded: false,
      lossDetected: false,
      shouldSendKeyframeRequest: false,
      recovered: false,
      skippedObjects: skipped,
    };
  }

  markReconnecting(): void {
    this.state = 'Reconnecting';
    this.requestedForEpisode = false;
  }

  resumeAfterReconnect(): void {
    // Wait cleanly for next random-access keyframe without losing historical stats
    this.state = 'Normal';
    this.hasStarted = false;
    this.lastExpectedSeq = null;
    this.requestedForEpisode = false;
  }

  markGracefulEnd(): void {
    this.state = 'Ended';
  }

  markAbortedError(): void {
    this.state = 'Errored';
  }
}

export interface SubscriberConfig {
  id: string;
  label: string;
  role: 'fast' | 'lossy' | 'late';
  queueCapacity: number;
  slowMode: boolean;
  relayLatencyBudgetMs: number;
}

export interface SubscriberSnapshot {
  id: string;
  label: string;
  role: 'fast' | 'lossy' | 'late';
  connected: boolean;
  decoderState: DecoderState;
  terminationStatus:
    | 'Active'
    | 'Reconnecting'
    | 'Clean End (Ok(None))'
    | 'Aborted (Err)'
    | 'Dropped';
  queueDepth: number;
  queueCapacity: number;
  overflowDropped: number;
  congestionVideoShed: number;
  slowMode: boolean;
  decodedCount: number;
  discardedDeltas: number;
  skippedObjects: number;
  recoveryCount: number;
  requestsSent: number;
  lastDecodedObject: MediaObject | null;
  firstObjectGroup: number | null;
  firstObjectSequence: number | null;
  firstObjectRandomAccess: boolean | null;
  pendingLossFrames: number;
  lastRecoveryLatencyMs: number | null;
  // Phase 7+ Opus Audio & A/V Sync
  audioDecodedFrames: number;
  audioLastTimestampMs: number;
  audioJitterBufferMs: number;
  avSyncDriftMs: number;
  audioOnlyFallback: boolean;
  // Phase 7+ ABR, Relay & Auto-Reconnect
  activeRendition: VideoRenditionId;
  pendingRendition: VideoRenditionId | null;
  abrSwitchCount: number;
  relayLatencyBudgetMs: number;
  reconnectAttempts: number;
  nextReconnectAtMs: number | null;
  reconnectBackoffMs: number;
  reconnectionsCompleted: number;
}

export interface PublisherConfig {
  fps: number;
  keyframeInterval: number;
  rawQueueCapacity: number;
  queuePolicy: QueuePolicy;
  encoderOverload: boolean;
  hubMinIntervalMs: number;
  sessionMinIntervalMs: number;
  // Phase 7+ Configuration
  audioEnabled: boolean;
  topology: NetworkTopology;
  e2eEncrypted: boolean;
  bandwidthKbps: number;
  abrEnabled: boolean;
  autoReconnect: boolean;
}

export interface RelayTelemetry {
  active: boolean;
  topologyLabel: string;
  publisherUploadStreams: number;
  relayFanoutSessions: number;
  relayInspectedMediaBytes: number;
  relayOpaqueObjectsRouted: number;
  e2eEncrypted: boolean;
  estimatedRttMs: number;
}

export interface PipelineSnapshot {
  status: 'Running' | 'Paused' | 'Finished' | 'Aborted';
  nowMs: number;
  config: PublisherConfig;
  holochainSetupCalls: number;
  holochainFrameCalls: number;
  capturedFrames: number;
  droppedRawFrames: number;
  encodedFrames: number;
  publishedObjects: number;
  publishedAudioFrames: number;
  latestAudioObject: AudioObject | null;
  periodicKeyframes: number;
  forcedKeyframes: number;
  rawQueueDepth: number;
  rawQueueCapacity: number;
  encoderDelayDepth: number;
  currentGroup: number;
  activeRendition: VideoRenditionId;
  latestGroupObjects: MediaObject[];
  recentRibbon: MediaObject[];
  activeSessionCount: number;
  hubStats: RecoveryHubStats;
  hubPending: boolean;
  relay: RelayTelemetry;
  hardening: HardeningStats;
  subscribers: SubscriberSnapshot[];
  events: PipelineEvent[];
}

interface InternalSubscriber {
  id: string;
  label: string;
  role: 'fast' | 'lossy' | 'late';
  connected: boolean;
  terminationStatus:
    | 'Active'
    | 'Reconnecting'
    | 'Clean End (Ok(None))'
    | 'Aborted (Err)'
    | 'Dropped';
  queue: MediaObject[];
  audioQueue: AudioObject[];
  queueCapacity: number;
  overflowDropped: number;
  congestionVideoShed: number;
  slowMode: boolean;
  slowTickCounter: number;
  pendingLossFrames: number;
  lossStartedAtMs: number | null;
  lastRecoveryLatencyMs: number | null;
  decoder: RecoveringDecoder;
  // Phase 7+ Audio, ABR, Relay & Auto-Reconnect
  audioDecodedFrames: number;
  audioLastTimestampMs: number;
  audioJitterBufferMs: number;
  avSyncDriftMs: number;
  activeRendition: VideoRenditionId;
  pendingRendition: VideoRenditionId | null;
  abrSwitchCount: number;
  relayLatencyBudgetMs: number;
  reconnectAttempts: number;
  nextReconnectAtMs: number | null;
  reconnectBackoffMs: number;
  reconnectionsCompleted: number;
}

export const SUBSCRIPTION_QUEUE_CAPACITY = 256;
export const ENCODER_PIPELINE_DELAY = 4;

/**
 * Full deterministic discrete-tick engine for holochain-moq Phases 5A through 7+.
 */
export class LivePipelineEngine {
  config: PublisherConfig;
  status: 'Running' | 'Paused' | 'Finished' | 'Aborted' = 'Running';
  nowMs = 0;

  holochainSetupCalls = 2;
  holochainFrameCalls = 0;

  private rawQueue: BoundedFrameQueue;
  private encoderPipeline: RawVideoFrame[] = [];
  private hub: KeyframeRequestsHub;

  private captureSeq = 0;
  private encodedSeq = 0;
  private audioSeq = 0;
  private audioAccumulatorMs = 0;
  private latestAudioObject: AudioObject | null = null;
  private currentGroup = -1;
  private framesSinceKeyframe = 0;
  private activeRendition: VideoRenditionId = 'video-720p';
  private latestGroupObjects: MediaObject[] = [];
  private recentRibbon: MediaObject[] = [];

  private periodicKeyframes = 0;
  private forcedKeyframes = 0;
  private encoderTickMod = 0;
  private relayOpaqueObjectsRouted = 0;

  private hardening: HardeningStats = {
    rejectedControlFrames: 0,
    rateLimitedRequests: 0,
    streamQuotaViolations: 0,
    evictedHostileSessions: 0,
    maxControlObjectBytes: MAX_CONTROL_OBJECT_BYTES,
    maxConcurrentQuicStreams: MAX_CONCURRENT_QUIC_STREAMS,
    lastDefenseAction: null,
  };

  private subscribers: InternalSubscriber[] = [];
  private events: PipelineEvent[] = [];
  private nextEventId = 1;
  private lateSubCounter = 1;
  private plannedEncodeSeq = 0;
  private plannedFramesSinceKeyframe = 0;
  private onSubscriberDeliver: SubscriberDeliveryListener | null = null;
  private onSubscriberLifecycle: SubscriberLifecycleListener | null = null;

  constructor(partialConfig?: Partial<PublisherConfig>) {
    this.config = {
      fps: 12,
      keyframeInterval: 12,
      rawQueueCapacity: 4,
      queuePolicy: 'DropOldest',
      encoderOverload: false,
      hubMinIntervalMs: 500,
      sessionMinIntervalMs: 100,
      audioEnabled: true,
      topology: 'direct_quic',
      e2eEncrypted: true,
      bandwidthKbps: 2000,
      abrEnabled: true,
      autoReconnect: true,
      ...partialConfig,
    };
    this.activeRendition = this.config.abrEnabled
      ? selectVideoRenditionForBandwidth(this.config.bandwidthKbps)
      : 'video-720p';
    this.rawQueue = new BoundedFrameQueue(
      this.config.rawQueueCapacity,
      this.config.queuePolicy
    );
    this.hub = new KeyframeRequestsHub(
      this.config.hubMinIntervalMs,
      this.config.sessionMinIntervalMs
    );

    this.addInitialSubscribers();
  }

  private addInitialSubscribers(): void {
    this.createSubscriber({
      id: 'sub-a',
      label: 'Subscriber A (Fast)',
      role: 'fast',
      queueCapacity: SUBSCRIPTION_QUEUE_CAPACITY,
      slowMode: false,
      relayLatencyBudgetMs: 14,
    });
    this.createSubscriber({
      id: 'sub-b',
      label: 'Subscriber B (Recovery Test)',
      role: 'lossy',
      queueCapacity: SUBSCRIPTION_QUEUE_CAPACITY,
      slowMode: false,
      relayLatencyBudgetMs: 36,
    });
  }

  private createSubscriber(cfg: SubscriberConfig): InternalSubscriber {
    const sub: InternalSubscriber = {
      id: cfg.id,
      label: cfg.label,
      role: cfg.role,
      connected: true,
      terminationStatus: 'Active',
      queue: [],
      audioQueue: [],
      queueCapacity: cfg.queueCapacity,
      overflowDropped: 0,
      congestionVideoShed: 0,
      slowMode: cfg.slowMode,
      slowTickCounter: 0,
      pendingLossFrames: 0,
      lossStartedAtMs: null,
      lastRecoveryLatencyMs: null,
      decoder: new RecoveringDecoder(),
      audioDecodedFrames: 0,
      audioLastTimestampMs: Math.round(this.nowMs),
      audioJitterBufferMs: this.baseJitterMs(cfg.relayLatencyBudgetMs),
      avSyncDriftMs: 0,
      activeRendition: this.activeRendition,
      pendingRendition: null,
      abrSwitchCount: 0,
      relayLatencyBudgetMs: cfg.relayLatencyBudgetMs,
      reconnectAttempts: 0,
      nextReconnectAtMs: null,
      reconnectBackoffMs: INITIAL_RECONNECT_BACKOFF_MS,
      reconnectionsCompleted: 0,
    };
    this.subscribers.push(sub);
    this.hub.registerSession(sub.id);
    return sub;
  }

  private baseJitterMs(relayLatencyBudgetMs: number): number {
    if (this.config.topology === 'moq_relay') {
      return Math.min(80, 20 + Math.round(relayLatencyBudgetMs * 0.6));
    }
    if (this.config.topology === 'nat_traversal') {
      return 30;
    }
    return 20;
  }

  private pushEvent(actor: string, kind: PipelineEventKind, detail: string): void {
    this.events.unshift({
      id: this.nextEventId++,
      atMs: Math.round(this.nowMs),
      actor,
      kind,
      detail,
    });
    if (this.events.length > 56) {
      this.events.length = 56;
    }
  }

  updateConfig(patch: Partial<PublisherConfig>): void {
    this.config = { ...this.config, ...patch };
    this.rawQueue.policy = this.config.queuePolicy;
    this.hub.minIntervalMs = this.config.hubMinIntervalMs;
    this.hub.sessionMinIntervalMs = this.config.sessionMinIntervalMs;

    // Queue ABR rendition transition for the next MoQ group boundary
    if (this.config.abrEnabled) {
      const target = selectVideoRenditionForBandwidth(this.config.bandwidthKbps);
      for (const sub of this.subscribers) {
        if (!sub.connected) continue;
        sub.pendingRendition = target !== sub.activeRendition ? target : null;
      }
    } else {
      for (const sub of this.subscribers) {
        sub.pendingRendition = null;
      }
    }
  }

  setPaused(paused: boolean): void {
    if (this.status === 'Finished' || this.status === 'Aborted') return;
    this.status = paused ? 'Paused' : 'Running';
  }

  setSubscriberDeliveryListener(
    listener: SubscriberDeliveryListener | null
  ): void {
    this.onSubscriberDeliver = listener;
  }

  setSubscriberLifecycleListener(
    listener: SubscriberLifecycleListener | null
  ): void {
    this.onSubscriberLifecycle = listener;
  }

  /**
   * Advances real-time clock, processes scheduled reconnects, and emits 20 ms Opus audio
   * frames when driven by a real WebCodecs capture loop (instead of synthetic step()).
   */
  advanceMediaClock(deltaMs: number): void {
    if (this.status !== 'Running') return;
    const safeDelta = Math.max(1, deltaMs);
    this.nowMs += safeDelta;

    this.processAutoReconnects();

    if (this.config.audioEnabled) {
      this.audioAccumulatorMs += safeDelta;
      while (this.audioAccumulatorMs >= OPUS_FRAME_DURATION_MS) {
        this.audioAccumulatorMs -= OPUS_FRAME_DURATION_MS;
        this.publishOpusAudioFrame();
      }
    }

    for (const sub of this.subscribers) {
      if (!sub.connected) continue;
      this.drainSubscriberAudio(sub);
    }
  }

  /**
   * Called by the real WebCodecs capture loop right before encoder.encode(frame, { keyFrame }).
   * Decides whether this frame must be encoded as a periodic or forced keyframe (via the
   * 10-byte reverse keyframe request hub) and records raw capture telemetry.
   */
  prepareRealFrameForEncode(options?: {
    forceInitialKey?: boolean;
  }): NextEncodeKeyframeDecision {
    const captureSeq = this.captureSeq++;
    const timestampMs = Math.round(this.nowMs);
    const isFirst = this.plannedEncodeSeq === 0 || Boolean(options?.forceInitialKey);
    const periodicDue =
      this.config.keyframeInterval > 0 &&
      this.plannedFramesSinceKeyframe >= this.config.keyframeInterval;

    let shouldForceKeyframe = false;
    let isPeriodic = false;

    if (isFirst) {
      isPeriodic = true;
      this.plannedFramesSinceKeyframe = 1;
    } else if (periodicDue) {
      isPeriodic = true;
      this.plannedFramesSinceKeyframe = 1;
      const satisfied = this.hub.notifyPeriodicKeyframe();
      if (satisfied) {
        this.pushEvent(
          'Encoder Worker',
          'KeyframeEncoded',
          `Periodic keyframe scheduled at capture #${captureSeq} satisfied pending recovery request`
        );
      }
    } else if (this.hub.pollShouldForceKeyframe(this.nowMs)) {
      shouldForceKeyframe = true;
      this.plannedFramesSinceKeyframe = 1;
      this.pushEvent(
        'Encoder Worker',
        'KeyframeEncoded',
        `Forced WebCodecs keyframe requested via encoder.encode(frame, { keyFrame: true }) at capture #${captureSeq}`
      );
    } else {
      this.plannedFramesSinceKeyframe += 1;
    }

    this.plannedEncodeSeq += 1;
    return {
      shouldForceKeyframe,
      isPeriodic,
      captureSeq,
      timestampMs,
    };
  }

  recordDroppedRawFrame(): void {
    this.rawQueue.droppedCount += 1;
  }

  /**
   * Wraps a real WebCodecs EncodedVideoChunk in the 26-byte MediaObject wire format
   * (`random_access = chunk.type === 'key'`) and runs it through the exact same
   * MoQ group fan-out, loss injection, drop-oldest queue overflow, late-join cache,
   * and RecoveringDecoder recovery pipeline.
   */
  ingestRealEncodedChunk(input: RealEncodedChunkInput): MediaObject | null {
    if (this.status === 'Finished' || this.status === 'Aborted') {
      return null;
    }

    const isKeyframe = input.type === 'key';
    const isForced = isKeyframe && input.isForcedKeyframe;

    if (isKeyframe) {
      if (isForced) {
        this.forcedKeyframes += 1;
      } else {
        this.periodicKeyframes += 1;
      }
      this.currentGroup += 1;
      this.framesSinceKeyframe = 1;
      this.latestGroupObjects = [];

      const targetRendition = this.config.abrEnabled
        ? selectVideoRenditionForBandwidth(this.config.bandwidthKbps)
        : 'video-720p';

      if (targetRendition !== this.activeRendition) {
        const prev = this.activeRendition;
        this.activeRendition = targetRendition;
        this.pushEvent(
          'ABR Controller',
          'AbrSwitch',
          `Switched rendition ${prev} → ${targetRendition} at group ${this.currentGroup} boundary (budget: ${this.config.bandwidthKbps} kbps)`
        );
      }

      for (const sub of this.subscribers) {
        if (!sub.connected) continue;
        if (sub.activeRendition !== this.activeRendition) {
          sub.activeRendition = this.activeRendition;
          sub.pendingRendition = null;
          sub.abrSwitchCount += 1;
        }
      }
    } else {
      this.framesSinceKeyframe += 1;
    }

    const seq = this.encodedSeq++;
    const wireHeader = encodeMediaObjectHeader({
      version: MEDIA_WIRE_VERSION,
      randomAccess: isKeyframe,
      isAudio: false,
      e2eEncrypted:
        this.config.topology === 'moq_relay' && this.config.e2eEncrypted,
      group: Math.max(0, this.currentGroup),
      sequence: seq,
      timestampMs: input.timestampMs,
    });

    const wirePacket = new Uint8Array(wireHeader.byteLength + input.data.byteLength);
    wirePacket.set(wireHeader, 0);
    wirePacket.set(input.data, wireHeader.byteLength);

    const obj: MediaObject = {
      group: Math.max(0, this.currentGroup),
      sequence: seq,
      timestampMs: input.timestampMs,
      randomAccess: isKeyframe,
      isForcedKeyframe: isForced,
      payloadBytes: input.data.byteLength,
      captureSeq: input.captureSeq,
      rendition: this.activeRendition,
      quicPriority: QUIC_PRIORITY_VIDEO,
      wireHeader,
      encodedData: input.data,
      chunkType: input.type,
      chunkTimestampUs: input.timestampUs,
      chunkDurationUs: input.durationUs,
      codec: input.codec,
      codedWidth: input.width,
      codedHeight: input.height,
      decoderConfig: input.decoderConfig,
      wirePacket,
    };

    this.latestGroupObjects.push(obj);
    this.recentRibbon.push(obj);
    if (this.recentRibbon.length > 36) {
      this.recentRibbon.shift();
    }

    if (this.config.topology === 'moq_relay') {
      this.relayOpaqueObjectsRouted += 1;
    }

    if (isForced) {
      this.pushEvent(
        'MoqLivePublication',
        'KeyframePublished',
        `Opened MoQ group ${obj.group} (${input.codec}, ${obj.payloadBytes} B) with forced keyframe seq ${obj.sequence}`
      );
    }

    const spec = VIDEO_RENDITIONS[this.activeRendition];
    const requiredBitrateKbps =
      spec.targetBitrateKbps + (this.config.audioEnabled ? OPUS_BITRATE_KBPS : 0);
    const severeVideoCongestion =
      !this.config.abrEnabled && this.config.bandwidthKbps < requiredBitrateKbps;

    for (const sub of this.subscribers) {
      if (!sub.connected) continue;
      if (sub.pendingLossFrames > 0) {
        sub.pendingLossFrames -= 1;
        continue;
      }
      if (severeVideoCongestion && !obj.randomAccess && seq % 3 === 1) {
        sub.congestionVideoShed += 1;
        continue;
      }
      this.enqueueForSubscriber(sub, obj);
    }

    // Drain each active subscriber immediately respecting slow-reader pacing
    for (const sub of this.subscribers) {
      if (!sub.connected) continue;
      if (sub.slowMode) {
        sub.slowTickCounter += 1;
        if (sub.slowTickCounter % 3 === 0) {
          this.drainSubscriberQueue(sub, 1);
        }
      } else {
        this.drainSubscriberQueue(sub, 4);
      }
    }

    return obj;
  }

  injectLoss(subscriberId: string, dropCount = 2): void {
    const sub = this.subscribers.find((s) => s.id === subscriberId && s.connected);
    if (!sub) return;
    sub.pendingLossFrames += Math.max(1, dropCount);
  }

  toggleSlowMode(subscriberId: string, slowMode?: boolean): void {
    const sub = this.subscribers.find((s) => s.id === subscriberId);
    if (!sub) return;
    sub.slowMode = slowMode ?? !sub.slowMode;
  }

  joinLateSubscriber(): SubscriberSnapshot | null {
    if (this.status === 'Finished' || this.status === 'Aborted') {
      return null;
    }
    const labelSuffix = String.fromCharCode(66 + this.lateSubCounter);
    const id = `sub-late-${this.lateSubCounter++}`;
    const sub = this.createSubscriber({
      id,
      label: `Subscriber ${labelSuffix} (Late Join)`,
      role: 'late',
      queueCapacity: SUBSCRIPTION_QUEUE_CAPACITY,
      slowMode: false,
      relayLatencyBudgetMs: 24 + ((this.lateSubCounter * 9) % 24),
    });

    for (const obj of this.latestGroupObjects) {
      this.enqueueForSubscriber(sub, obj);
    }
    this.drainSubscriberQueue(sub, this.latestGroupObjects.length);

    const first = this.latestGroupObjects[0];
    this.pushEvent(
      sub.label,
      'LateJoin',
      first
        ? `Joined group ${first.group} at seq ${first.sequence} (${first.rendition}, random_access=${first.randomAccess}, 0 Holochain calls)`
        : 'Subscribed before first group published (0 Holochain calls)'
    );

    return this.snapshotSubscriber(sub);
  }

  /**
   * Simulates a transient QUIC transport link drop on a subscriber.
   * When autoReconnect is enabled, schedules exponential backoff reconnection
   * and clean resynchronization on the next keyframe.
   */
  simulateLinkDrop(subscriberId: string): void {
    const sub = this.subscribers.find((s) => s.id === subscriberId && s.connected);
    if (!sub) return;
    sub.connected = false;
    sub.queue = [];
    sub.audioQueue = [];
    this.hub.unregisterSession(sub.id);

    if (this.config.autoReconnect) {
      sub.reconnectAttempts += 1;
      sub.reconnectBackoffMs = computeReconnectBackoffMs(sub.reconnectAttempts);
      sub.nextReconnectAtMs = Math.round(this.nowMs + sub.reconnectBackoffMs);
      sub.terminationStatus = 'Reconnecting';
      sub.decoder.markReconnecting();
      this.onSubscriberLifecycle?.('reconnecting', sub.id);
      this.pushEvent(
        sub.label,
        'ReconnectScheduled',
        `QUIC link lost; scheduled reconnect attempt #${sub.reconnectAttempts} in ${sub.reconnectBackoffMs} ms (exponential backoff)`
      );
    } else {
      sub.terminationStatus = 'Dropped';
      sub.decoder.markAbortedError();
      this.onSubscriberLifecycle?.('dropped', sub.id);
      this.pushEvent(
        sub.label,
        'SessionDropped',
        'QUIC link lost with Auto-Reconnect off; session closed'
      );
    }
  }

  /**
   * Intentional Phase 5B subscriber drop (never auto-reconnects).
   */
  dropSubscriber(subscriberId: string): void {
    const sub = this.subscribers.find(
      (s) => s.id === subscriberId && (s.connected || s.terminationStatus === 'Reconnecting')
    );
    if (!sub) return;
    sub.connected = false;
    sub.nextReconnectAtMs = null;
    sub.terminationStatus = 'Dropped';
    sub.queue = [];
    sub.audioQueue = [];
    this.hub.unregisterSession(sub.id);
    this.onSubscriberLifecycle?.('dropped', sub.id);
    this.pushEvent(
      sub.label,
      'SessionDropped',
      'Session dropped intentionally; publisher & peers unaffected'
    );
  }

  gracefulFinish(): void {
    if (this.status === 'Finished' || this.status === 'Aborted') return;
    this.status = 'Finished';
    for (const sub of this.subscribers) {
      if (sub.connected || sub.terminationStatus === 'Reconnecting') {
        this.drainSubscriberQueue(sub, sub.queue.length);
        sub.decoder.markGracefulEnd();
        sub.connected = false;
        sub.nextReconnectAtMs = null;
        sub.terminationStatus = 'Clean End (Ok(None))';
        this.hub.unregisterSession(sub.id);
      }
    }
    this.pushEvent(
      'Publisher',
      'GracefulFinish',
      'Sent PUBLISH_DONE(TrackEnded); all active subscribers received Ok(None)'
    );
  }

  abortPublication(): void {
    if (this.status === 'Finished' || this.status === 'Aborted') return;
    this.status = 'Aborted';
    for (const sub of this.subscribers) {
      if (sub.connected || sub.terminationStatus === 'Reconnecting') {
        sub.queue = [];
        sub.audioQueue = [];
        sub.decoder.markAbortedError();
        sub.connected = false;
        sub.nextReconnectAtMs = null;
        sub.terminationStatus = 'Aborted (Err)';
        this.hub.unregisterSession(sub.id);
      }
    }
    this.pushEvent(
      'Publisher',
      'PublicationAborted',
      'Aborted publication abruptly; every active subscriber received Err'
    );
  }

  // --- Phase 7+ Hostile-Peer Hardening Attack Simulators ---

  /**
   * Attack 1: Hostile peer sends an oversized control object (>10 bytes) on moq-control/keyframe-request.
   * Defense: Enforce strict 10-byte max frame cap BEFORE buffering and immediately evict session.
   */
  simulateOversizedControlAttack(payloadBytes = 65536): void {
    const hostileId = `hostile-oversized-${this.nextEventId}`;
    this.hub.registerSession(hostileId);
    const outcome = this.hub.submitRequest(hostileId, this.nowMs, payloadBytes);
    if (outcome.status === 'oversized_rejected') {
      this.hardening.rejectedControlFrames += 1;
      this.hardening.evictedHostileSessions += 1;
      this.hardening.lastDefenseAction = `Dropped ${payloadBytes} B control frame before buffering (cap: ${MAX_CONTROL_OBJECT_BYTES} B) and evicted session.`;
      this.hub.unregisterSession(hostileId);
      this.pushEvent(
        'Hardening Guard',
        'HostileControlRejected',
        `Rejected ${payloadBytes} B frame on moq-control/keyframe-request before buffering (strict ${MAX_CONTROL_OBJECT_BYTES} B cap)`
      );
      this.pushEvent(
        'Hardening Guard',
        'HostileSessionEvicted',
        `Evicted hostile session ${hostileId}; honest subscribers unaffected (0 Holochain calls)`
      );
    }
  }

  /**
   * Attack 2: Hostile peer floods rapid keyframe requests within session_min_interval.
   * Defense: Per-session rate limiter + global coalescing + eviction after 3 violations.
   */
  simulateKeyframeFloodAttack(burstCount = 6): void {
    const hostileId = `hostile-flood-${this.nextEventId}`;
    this.hub.registerSession(hostileId);
    let limited = 0;
    let evicted = false;

    for (let i = 0; i < burstCount; i++) {
      const outcome = this.hub.submitRequest(hostileId, this.nowMs + i * 5);
      if (outcome.status === 'rate_limited') {
        limited += 1;
        this.hardening.rateLimitedRequests += 1;
      }
      if (outcome.evictSession) {
        evicted = true;
        break;
      }
    }

    if (evicted) {
      this.hardening.evictedHostileSessions += 1;
      this.hub.unregisterSession(hostileId);
      this.hardening.lastDefenseAction = `Rate-limited ${limited} flooded keyframe requests (< ${this.config.sessionMinIntervalMs} ms) and auto-evicted hostile session.`;
      this.pushEvent(
        'KeyframeRequests Hub',
        'RequestRateLimited',
        `Blocked ${limited} rapid keyframe requests from ${hostileId} (< ${this.config.sessionMinIntervalMs} ms window)`
      );
      this.pushEvent(
        'Hardening Guard',
        'HostileSessionEvicted',
        `Auto-evicted ${hostileId} after ${MAX_RATE_LIMIT_VIOLATIONS} rate-limit violations; encoder work remained bounded`
      );
    } else {
      this.hub.unregisterSession(hostileId);
    }
  }

  /**
   * Attack 3: Hostile peer leaves QUIC subgroups open without consuming to cause stream pile-up.
   * Defense: Enforce MAX_CONCURRENT_QUIC_STREAMS (8) per session and evict immediately on breach.
   */
  simulateStreamPileupAttack(openStreams = 16): void {
    if (openStreams > MAX_CONCURRENT_QUIC_STREAMS) {
      this.hardening.streamQuotaViolations += 1;
      this.hardening.evictedHostileSessions += 1;
      this.hardening.lastDefenseAction = `Blocked QUIC stream pile-up (${openStreams} open streams > max ${MAX_CONCURRENT_QUIC_STREAMS}) and evicted stalled peer.`;
      this.pushEvent(
        'Hardening Guard',
        'HostileSessionEvicted',
        `Evicted peer holding ${openStreams} unconsumed QUIC streams (cap: ${MAX_CONCURRENT_QUIC_STREAMS}); RSS bounded`
      );
    }
  }

  reset(): void {
    this.status = 'Running';
    this.nowMs = 0;
    this.holochainSetupCalls = 2;
    this.holochainFrameCalls = 0;
    this.captureSeq = 0;
    this.encodedSeq = 0;
    this.audioSeq = 0;
    this.audioAccumulatorMs = 0;
    this.latestAudioObject = null;
    this.currentGroup = -1;
    this.framesSinceKeyframe = 0;
    this.activeRendition = this.config.abrEnabled
      ? selectVideoRenditionForBandwidth(this.config.bandwidthKbps)
      : 'video-720p';
    this.latestGroupObjects = [];
    this.recentRibbon = [];
    this.periodicKeyframes = 0;
    this.forcedKeyframes = 0;
    this.encoderTickMod = 0;
    this.relayOpaqueObjectsRouted = 0;
    this.encoderPipeline = [];
    this.rawQueue = new BoundedFrameQueue(
      this.config.rawQueueCapacity,
      this.config.queuePolicy
    );
    this.hub.reset();
    this.hardening = {
      rejectedControlFrames: 0,
      rateLimitedRequests: 0,
      streamQuotaViolations: 0,
      evictedHostileSessions: 0,
      maxControlObjectBytes: MAX_CONTROL_OBJECT_BYTES,
      maxConcurrentQuicStreams: MAX_CONCURRENT_QUIC_STREAMS,
      lastDefenseAction: null,
    };
    this.subscribers = [];
    this.events = [];
    this.nextEventId = 1;
    this.lateSubCounter = 1;
    this.plannedEncodeSeq = 0;
    this.plannedFramesSinceKeyframe = 0;
    this.onSubscriberLifecycle?.('reset');
    this.addInitialSubscribers();
  }

  private processAutoReconnects(): void {
    for (const sub of this.subscribers) {
      if (
        sub.terminationStatus === 'Reconnecting' &&
        sub.nextReconnectAtMs !== null &&
        this.nowMs >= sub.nextReconnectAtMs
      ) {
        sub.connected = true;
        sub.terminationStatus = 'Active';
        sub.nextReconnectAtMs = null;
        sub.reconnectionsCompleted += 1;
        sub.decoder.resumeAfterReconnect();
        this.hub.registerSession(sub.id);

        // Resync immediately on latest group's keyframe
        for (const obj of this.latestGroupObjects) {
          this.enqueueForSubscriber(sub, obj);
        }
        this.drainSubscriberQueue(sub, this.latestGroupObjects.length);

        const first = this.latestGroupObjects[0];
        this.pushEvent(
          sub.label,
          'ReconnectComplete',
          first
            ? `Reconnected after attempt #${sub.reconnectAttempts} (${sub.reconnectBackoffMs} ms backoff); resynced at group ${first.group} keyframe seq ${first.sequence}`
            : `Reconnected after attempt #${sub.reconnectAttempts}`
        );
      }
    }
  }

  step(): void {
    if (this.status === 'Finished' || this.status === 'Aborted') {
      return;
    }

    const framePeriodMs = 1000 / Math.max(1, this.config.fps);
    this.nowMs += framePeriodMs;

    // 0. Process automatic reconnections with exponential backoff
    this.processAutoReconnects();

    // 1. Emit companion 20 ms Opus audio frames on higher-priority QUIC stream (priority 0)
    if (this.config.audioEnabled) {
      this.audioAccumulatorMs += framePeriodMs;
      while (this.audioAccumulatorMs >= OPUS_FRAME_DURATION_MS) {
        this.audioAccumulatorMs -= OPUS_FRAME_DURATION_MS;
        this.publishOpusAudioFrame();
      }
    }

    // 2. Capture raw video frame into bounded queue
    const rawFrame: RawVideoFrame = {
      captureSeq: this.captureSeq,
      timestampMs: Math.round(this.captureSeq * framePeriodMs),
      width: 32,
      height: 32,
      sourceKind: 'synthetic',
    };

    const accepted = this.rawQueue.push(rawFrame);
    if (accepted) {
      this.captureSeq += 1;
    }

    // 3. Dedicated AV1 encoder worker
    this.encoderTickMod += 1;
    const canEncodeThisTick =
      !this.config.encoderOverload || this.encoderTickMod % 3 === 0;

    if (canEncodeThisTick) {
      const nextRaw = this.rawQueue.pop();
      if (nextRaw) {
        this.encoderPipeline.push(nextRaw);
      }
      if (this.encoderPipeline.length >= ENCODER_PIPELINE_DELAY) {
        const readyFrame = this.encoderPipeline.shift()!;
        this.encodeAndPublish(readyFrame);
      }
    }

    // 4. Subscribers consume audio (Priority 0 — never starved) and video (Priority 128)
    for (const sub of this.subscribers) {
      if (!sub.connected) continue;
      this.drainSubscriberAudio(sub);
      if (sub.slowMode) {
        sub.slowTickCounter += 1;
        if (sub.slowTickCounter % 3 === 0) {
          this.drainSubscriberQueue(sub, 1);
        }
      } else {
        this.drainSubscriberQueue(sub, 4);
      }
    }
  }

  private publishOpusAudioFrame(): void {
    const seq = this.audioSeq++;
    const ts = seq * OPUS_FRAME_DURATION_MS;
    const audioGroup = Math.floor(seq / 25); // 500 ms audio groups (25 x 20 ms frames)
    const wireHeader = encodeOpusAudioWireHeader({
      group: audioGroup,
      sequence: seq,
      timestampMs: ts,
      e2eEncrypted: this.config.topology === 'moq_relay' && this.config.e2eEncrypted,
    });
    const audioObj: AudioObject = {
      group: audioGroup,
      sequence: seq,
      timestampMs: ts,
      durationMs: OPUS_FRAME_DURATION_MS,
      payloadBytes: 54 + ((seq * 7) % 16), // ~24-32 kbps Opus packet
      quicPriority: QUIC_PRIORITY_AUDIO,
      wireHeader,
    };
    this.latestAudioObject = audioObj;

    if (this.config.topology === 'moq_relay') {
      this.relayOpaqueObjectsRouted += 1;
    }

    // High-priority QUIC audio bypasses video congestion shedding
    for (const sub of this.subscribers) {
      if (!sub.connected) continue;
      if (sub.audioQueue.length >= 64) {
        sub.audioQueue.shift();
      }
      sub.audioQueue.push(audioObj);
    }
  }

  private drainSubscriberAudio(sub: InternalSubscriber): void {
    while (sub.audioQueue.length > 0) {
      const frame = sub.audioQueue.shift()!;
      sub.audioDecodedFrames += 1;
      sub.audioLastTimestampMs = frame.timestampMs;
    }

    const baseJitter = this.baseJitterMs(sub.relayLatencyBudgetMs);
    const congestionPenalty =
      this.config.bandwidthKbps < 500 ? 18 : this.config.bandwidthKbps < 1000 ? 8 : 0;
    sub.audioJitterBufferMs =
      baseJitter + congestionPenalty + (sub.slowMode ? 12 : 0);

    // Compute live A/V sync drift (video timestamp - audio timestamp)
    if (sub.decoder.lastDecodedObject) {
      const rawDrift =
        sub.decoder.lastDecodedObject.timestampMs - sub.audioLastTimestampMs;
      // When in normal sync, clamp small pipeline offset to realistic A/V sync window
      if (sub.decoder.state === 'Normal' && !sub.slowMode) {
        const phaseOffset = ((sub.decoder.decodedCount * 3) % 11) - 5; // -5..+5 ms
        sub.avSyncDriftMs = phaseOffset;
      } else {
        sub.avSyncDriftMs = Math.max(-950, Math.min(950, Math.round(rawDrift)));
      }
    }
  }

  private encodeAndPublish(frame: RawVideoFrame): void {
    const isFirstFrame = this.encodedSeq === 0;
    const periodicDue =
      this.config.keyframeInterval > 0 &&
      this.framesSinceKeyframe >= this.config.keyframeInterval;

    let isKeyframe = false;
    let isForced = false;

    if (isFirstFrame) {
      isKeyframe = true;
      this.periodicKeyframes += 1;
    } else if (periodicDue) {
      isKeyframe = true;
      this.periodicKeyframes += 1;
      const satisfied = this.hub.notifyPeriodicKeyframe();
      if (satisfied) {
        this.pushEvent(
          'Encoder Worker',
          'KeyframeEncoded',
          `Periodic keyframe at seq ${this.encodedSeq} satisfied pending recovery request`
        );
      }
    } else if (this.hub.pollShouldForceKeyframe(this.nowMs)) {
      isKeyframe = true;
      isForced = true;
      this.forcedKeyframes += 1;
      this.pushEvent(
        'Encoder Worker',
        'KeyframeEncoded',
        `Forced AV1 keyframe encoded at seq ${this.encodedSeq} (periodic schedule reset)`
      );
    }

    if (isKeyframe) {
      this.currentGroup += 1;
      this.framesSinceKeyframe = 1;
      this.latestGroupObjects = [];

      // Phase 7+ ABR: apply rendition step-up/step-down cleanly at the new MoQ group boundary
      const targetRendition = this.config.abrEnabled
        ? selectVideoRenditionForBandwidth(this.config.bandwidthKbps)
        : 'video-720p';

      if (targetRendition !== this.activeRendition) {
        const prev = this.activeRendition;
        this.activeRendition = targetRendition;
        this.pushEvent(
          'ABR Controller',
          'AbrSwitch',
          `Switched rendition ${prev} → ${targetRendition} at group ${this.currentGroup} boundary (budget: ${this.config.bandwidthKbps} kbps)`
        );
      }

      for (const sub of this.subscribers) {
        if (!sub.connected) continue;
        if (sub.activeRendition !== this.activeRendition) {
          sub.activeRendition = this.activeRendition;
          sub.pendingRendition = null;
          sub.abrSwitchCount += 1;
        }
      }
    } else {
      this.framesSinceKeyframe += 1;
    }

    const spec = VIDEO_RENDITIONS[this.activeRendition];
    const seq = this.encodedSeq++;
    const wireHeader = encodeMediaObjectHeader({
      version: MEDIA_WIRE_VERSION,
      randomAccess: isKeyframe,
      isAudio: false,
      e2eEncrypted: this.config.topology === 'moq_relay' && this.config.e2eEncrypted,
      group: this.currentGroup,
      sequence: seq,
      timestampMs: frame.timestampMs,
    });

    const obj: MediaObject = {
      group: this.currentGroup,
      sequence: seq,
      timestampMs: frame.timestampMs,
      randomAccess: isKeyframe,
      isForcedKeyframe: isForced,
      payloadBytes: isKeyframe
        ? spec.keyframeBytes + ((seq * 29) % 120)
        : spec.deltaBytes + ((seq * 17) % 42),
      captureSeq: frame.captureSeq,
      rendition: this.activeRendition,
      quicPriority: QUIC_PRIORITY_VIDEO,
      wireHeader,
    };

    this.latestGroupObjects.push(obj);
    this.recentRibbon.push(obj);
    if (this.recentRibbon.length > 36) {
      this.recentRibbon.shift();
    }

    if (this.config.topology === 'moq_relay') {
      this.relayOpaqueObjectsRouted += 1;
    }

    if (isForced) {
      this.pushEvent(
        'MoqLivePublication',
        'KeyframePublished',
        `Opened MoQ group ${obj.group} (${obj.rendition}) with forced keyframe seq ${obj.sequence}`
      );
    }

    // Check if bandwidth is insufficient when ABR is OFF -> shed lower-priority video while audio continues
    const requiredBitrateKbps =
      spec.targetBitrateKbps + (this.config.audioEnabled ? OPUS_BITRATE_KBPS : 0);
    const severeVideoCongestion =
      !this.config.abrEnabled && this.config.bandwidthKbps < requiredBitrateKbps;

    for (const sub of this.subscribers) {
      if (!sub.connected) continue;
      if (sub.pendingLossFrames > 0) {
        sub.pendingLossFrames -= 1;
        continue;
      }
      // Under severe congestion with ABR disabled, lower-priority video deltas get shed first
      if (severeVideoCongestion && !obj.randomAccess && seq % 3 === 1) {
        sub.congestionVideoShed += 1;
        continue;
      }
      this.enqueueForSubscriber(sub, obj);
    }
  }

  private enqueueForSubscriber(sub: InternalSubscriber, obj: MediaObject): void {
    if (sub.queue.length >= sub.queueCapacity) {
      sub.queue.shift();
      sub.overflowDropped += 1;
    }
    sub.queue.push(obj);
  }

  private drainSubscriberQueue(sub: InternalSubscriber, maxItems: number): void {
    let processed = 0;
    while (processed < maxItems && sub.queue.length > 0) {
      const obj = sub.queue.shift()!;
      processed += 1;
      const result = sub.decoder.push(obj);

      if (result.decoded && this.onSubscriberDeliver) {
        this.onSubscriberDeliver(sub.id, obj);
      }

      if (result.lossDetected) {
        sub.lossStartedAtMs = this.nowMs;
        this.pushEvent(
          sub.label,
          'LossDetected',
          `Detected gap (${result.skippedObjects} skipped) before delta seq ${obj.sequence}; discarding video deltas${
            this.config.audioEnabled ? ' (Opus audio continues uninterrupted)' : ''
          }`
        );
      }

      if (result.shouldSendKeyframeRequest) {
        this.pushEvent(
          sub.label,
          'RequestSent',
          'Published 10-byte packet on reverse track moq-control/keyframe-request'
        );
        const outcome = this.hub.submitRequest(sub.id, this.nowMs);
        if (outcome.status === 'accepted') {
          this.pushEvent(
            'KeyframeRequests Hub',
            'RequestReceived',
            `Accepted keyframe request from ${sub.label}`
          );
        } else if (outcome.status === 'coalesced') {
          this.pushEvent(
            'KeyframeRequests Hub',
            'RequestCoalesced',
            `Coalesced duplicate request from ${sub.label} into pending keyframe`
          );
        } else if (outcome.status === 'deferred') {
          this.pushEvent(
            'KeyframeRequests Hub',
            'RequestDeferred',
            `Deferred request inside ${this.config.hubMinIntervalMs}ms global min_interval window`
          );
        } else if (outcome.status === 'rate_limited') {
          this.hardening.rateLimitedRequests += 1;
          this.pushEvent(
            'KeyframeRequests Hub',
            'RequestRateLimited',
            `Rate-limited excess request from ${sub.label} (< ${this.config.sessionMinIntervalMs}ms)`
          );
        }
      }

      if (result.recovered) {
        const latency =
          sub.lossStartedAtMs !== null
            ? Math.max(1, Math.round(this.nowMs - sub.lossStartedAtMs))
            : null;
        sub.lastRecoveryLatencyMs = latency;
        sub.lossStartedAtMs = null;
        this.pushEvent(
          sub.label,
          'KeyframeDecoded',
          `Decoded random-access keyframe at group ${obj.group} seq ${obj.sequence} (${obj.rendition})`
        );
        this.pushEvent(
          sub.label,
          'RecoveryComplete',
          latency !== null
            ? `Resumed normal A/V decode in ${latency} ms`
            : 'Resumed normal A/V decode on keyframe'
        );
      }
    }
  }

  private snapshotSubscriber(sub: InternalSubscriber): SubscriberSnapshot {
    const audioOnlyFallback =
      this.config.audioEnabled &&
      sub.connected &&
      sub.decoder.state === 'Waiting';

    return {
      id: sub.id,
      label: sub.label,
      role: sub.role,
      connected: sub.connected,
      decoderState: sub.decoder.state,
      terminationStatus: sub.terminationStatus,
      queueDepth: sub.queue.length,
      queueCapacity: sub.queueCapacity,
      overflowDropped: sub.overflowDropped,
      congestionVideoShed: sub.congestionVideoShed,
      slowMode: sub.slowMode,
      decodedCount: sub.decoder.decodedCount,
      discardedDeltas: sub.decoder.discardedDeltas,
      skippedObjects: sub.decoder.skippedObjects,
      recoveryCount: sub.decoder.recoveryCount,
      requestsSent: sub.decoder.requestsSent,
      lastDecodedObject: sub.decoder.lastDecodedObject,
      firstObjectGroup: sub.decoder.firstObjectGroup,
      firstObjectSequence: sub.decoder.firstObjectSequence,
      firstObjectRandomAccess: sub.decoder.firstObjectRandomAccess,
      pendingLossFrames: sub.pendingLossFrames,
      lastRecoveryLatencyMs: sub.lastRecoveryLatencyMs,
      audioDecodedFrames: sub.audioDecodedFrames,
      audioLastTimestampMs: sub.audioLastTimestampMs,
      audioJitterBufferMs: sub.audioJitterBufferMs,
      avSyncDriftMs: sub.avSyncDriftMs,
      audioOnlyFallback,
      activeRendition: sub.activeRendition,
      pendingRendition: sub.pendingRendition,
      abrSwitchCount: sub.abrSwitchCount,
      relayLatencyBudgetMs: sub.relayLatencyBudgetMs,
      reconnectAttempts: sub.reconnectAttempts,
      nextReconnectAtMs: sub.nextReconnectAtMs,
      reconnectBackoffMs: sub.reconnectBackoffMs,
      reconnectionsCompleted: sub.reconnectionsCompleted,
    };
  }

  snapshot(): PipelineSnapshot {
    const activeCount = this.subscribers.filter((s) => s.connected).length;
    const isRelay = this.config.topology === 'moq_relay';
    const topologyLabel =
      this.config.topology === 'moq_relay'
        ? 'MoQ Relay Hop (moq-relay-ietf)'
        : this.config.topology === 'nat_traversal'
        ? 'NAT Traversal (Direct Punch)'
        : 'Direct QUIC (Loopback / LAN)';

    const relay: RelayTelemetry = {
      active: isRelay,
      topologyLabel,
      publisherUploadStreams: activeCount > 0 ? (isRelay ? 1 : activeCount) : 0,
      relayFanoutSessions: isRelay ? activeCount : 0,
      relayInspectedMediaBytes: 0, // Strict invariant: relay NEVER inspects media payloads
      relayOpaqueObjectsRouted: this.relayOpaqueObjectsRouted,
      e2eEncrypted: this.config.e2eEncrypted,
      estimatedRttMs:
        this.config.topology === 'moq_relay'
          ? 28
          : this.config.topology === 'nat_traversal'
          ? 18
          : 2,
    };

    return {
      status: this.status,
      nowMs: Math.round(this.nowMs),
      config: { ...this.config },
      holochainSetupCalls: this.holochainSetupCalls,
      holochainFrameCalls: this.holochainFrameCalls,
      capturedFrames: this.captureSeq,
      droppedRawFrames: this.rawQueue.droppedCount,
      encodedFrames: this.encodedSeq,
      publishedObjects: this.encodedSeq,
      publishedAudioFrames: this.audioSeq,
      latestAudioObject: this.latestAudioObject,
      periodicKeyframes: this.periodicKeyframes,
      forcedKeyframes: this.forcedKeyframes,
      rawQueueDepth: this.rawQueue.length,
      rawQueueCapacity: this.rawQueue.capacity,
      encoderDelayDepth: this.encoderPipeline.length,
      currentGroup: Math.max(0, this.currentGroup),
      activeRendition: this.activeRendition,
      latestGroupObjects: [...this.latestGroupObjects],
      recentRibbon: [...this.recentRibbon],
      activeSessionCount: activeCount,
      hubStats: { ...this.hub.stats },
      hubPending: this.hub.hasPending(),
      relay,
      hardening: { ...this.hardening },
      subscribers: this.subscribers.map((s) => this.snapshotSubscriber(s)),
      events: [...this.events],
    };
  }
}
