/**
 * Frontend Integration Contracts for holochain-moq (Round 2)
 *
 * Strictly separates:
 *  - existing_real_backend: Operations already implemented or actively targeted by the Rust/Holochain backend
 *  - proposed_backend:      New domain APIs proposed for Antigravity integration
 *  - simulated:             Frontend-only workbench simulation (explicitly labelled in UI)
 *  - browser_local:         Pure client-side browser state (localStorage, WebCodecs, display filters)
 *
 * Security invariants:
 *  - Arbitrary raw Holochain zome calls are NEVER exposed to the browser.
 *  - Watch admission, session ownership, and moderation enforcement belong to the backend/Holochain.
 *  - Real-backend mode MUST NEVER silently fall back to simulated data.
 */

export type RuntimeBackendMode = 'simulation' | 'real_backend';

export type OperationOrigin =
  | 'existing_real_backend'
  | 'proposed_backend'
  | 'simulated'
  | 'browser_local';

export type MetricProvenance =
  | 'measured'
  | 'estimated'
  | 'simulated'
  | 'unavailable';

export type ArchitecturePlane =
  | 'Directory Control Plane'
  | 'Durable Social Plane'
  | 'Realtime Plane'
  | 'Browser-Local';

export type BackendErrorCode =
  | 'BACKEND_NOT_CONFIGURED'
  | 'BACKEND_UNREACHABLE'
  | 'CAPABILITY_NOT_IMPLEMENTED'
  | 'ADMISSION_REJECTED'
  | 'SESSION_EXPIRED'
  | 'STREAM_ENDED'
  | 'UNAUTHORIZED'
  | 'INVALID_INPUT';

export class BackendUnavailableError extends Error {
  readonly code: BackendErrorCode;
  readonly operation: string;
  readonly httpStatus?: number;
  readonly origin: OperationOrigin;
  readonly remediation: string;

  constructor(params: {
    code: BackendErrorCode;
    operation: string;
    message: string;
    origin?: OperationOrigin;
    httpStatus?: number;
    remediation?: string;
  }) {
    super(params.message);
    this.name = 'BackendUnavailableError';
    this.code = params.code;
    this.operation = params.operation;
    this.httpStatus = params.httpStatus;
    this.origin = params.origin ?? 'proposed_backend';
    this.remediation =
      params.remediation ??
      'Verify the local Rust/Holochain gateway is running and configured via VITE_BACKEND_URL, or explicitly switch to Simulation Mode in Diagnostics.';
  }
}

export interface BackendHealthProbe {
  mode: RuntimeBackendMode;
  conductorConnected: boolean;
  directoryDnaAvailable: boolean;
  socialDnaAvailable: boolean;
  moqGatewayReachable: boolean;
  localAgentPubKey: string | null;
  provenance: MetricProvenance;
  detail: string;
  checkedAtMs: number;
}

export interface WatchAdmissionRequest {
  channelAgentKey: string;
  streamId: string;
  /** Only supplied transiently by user input for invite-only streams; never stored in source or diagnostic exports. */
  inviteGrantToken?: string;
}

export interface WatchAdmissionResponse {
  admitted: boolean;
  reasonCode:
    | 'ADMITTED'
    | 'ADMISSION_REJECTED'
    | 'SESSION_EXPIRED'
    | 'STREAM_ENDED'
    | 'PUBLISHER_UNAVAILABLE';
  watchSessionId: string | null;
  moqEndpoint: string | null;
  pinnedCertSha256: string | null;
  expiresAtMs: number | null;
  origin: OperationOrigin;
  detail: string;
}

export interface DirectorySummaryResult {
  origin: OperationOrigin;
  fetchedAtMs: number;
  channelCount: number;
  liveCount: number;
}

export interface ModerationSubmissionRequest {
  channelAgentKey: string;
  scope: 'durable_policy' | 'temporary_session';
  action:
    | 'assign_moderator'
    | 'revoke_moderator'
    | 'ban_user'
    | 'unban_user'
    | 'timeout_user'
    | 'delete_message'
    | 'set_slow_mode'
    | 'update_channel_rules';
  targetAgentKey?: string;
  messageId?: string;
  reason?: string;
  durationSeconds?: number;
  rules?: string[];
}

export interface ModerationSubmissionResponse {
  accepted: boolean;
  code: string;
  detail: string;
  origin: OperationOrigin;
}

/**
 * High-level domain client adapter.
 * Intentionally excludes raw `callZome(dna, zome, fn, payload)` methods so the browser
 * never gains arbitrary zome invocation privileges.
 */
export interface HolochainMoqClientAdapter {
  readonly mode: RuntimeBackendMode;
  probeHealth(): Promise<BackendHealthProbe>;
  fetchDirectorySummary(): Promise<DirectorySummaryResult>;
  requestWatchAdmission(req: WatchAdmissionRequest): Promise<WatchAdmissionResponse>;
  submitModeration(req: ModerationSubmissionRequest): Promise<ModerationSubmissionResponse>;
}

export interface OperationContractSpec {
  id: string;
  name: string;
  plane: ArchitecturePlane;
  status: OperationOrigin;
  endpointOrApi: string;
  inputs: string;
  outputs: string;
  errorCases: string;
  notes: string;
}

export const OPERATION_CONTRACT_REGISTRY: OperationContractSpec[] = [
  {
    id: 'state.read',
    name: 'Local Application State & Identity',
    plane: 'Directory Control Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'GET /api/state',
    inputs: 'Optional Authorization: Bearer <watch_token> for owner attendance',
    outputs: 'state, agent (AgentPubKey), share, watch, last_error, last_error_kind, diag',
    errorCases: 'BACKEND_UNREACHABLE',
    notes: 'Read-only status check; never leaks private keys or watch tokens.',
  },
  {
    id: 'directory.list_live',
    name: 'List Joinable Holochain Sessions',
    plane: 'Directory Control Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'GET /api/sessions',
    inputs: 'None',
    outputs: 'Live, unexpired SessionView[] discovered on moq_directory DNA',
    errorCases: 'BACKEND_UNREACHABLE',
    notes: 'Decentralized Holochain DHT query; discovery is not admission authorization.',
  },
  {
    id: 'session.publish_lifecycle',
    name: 'Start / Stop Broadcast Session',
    plane: 'Directory Control Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'POST /api/share · POST /api/share/stop',
    inputs: 'source (screen | synthetic), access (public | allowed), allowed_agents, title',
    outputs: 'Updated AppStateView with live session_id, viewer count, objects_published',
    errorCases: 'INVALID_INPUT, UNAUTHORIZED, BACKEND_UNREACHABLE',
    notes: 'Coordinates moq_directory session announcement and MoqLivePublication.',
  },
  {
    id: 'session.watch_lifecycle',
    name: 'Scoped Watch Admission & Video WebSocket',
    plane: 'Directory Control Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'POST /api/watch · POST /api/watch/{watch_id}/stop · WS /api/watch/video',
    inputs: 'session_id; bearer watch_token returned once by POST /api/watch',
    outputs: 'Scoped watch_id, bearer watch_token, authenticated AV1 binary frames over WS',
    errorCases: 'ADMISSION_REJECTED, SESSION_EXPIRED, STREAM_ENDED, PUBLISHER_UNAVAILABLE',
    notes: 'Watch token is offered via WS subprotocol holochain-moq-watch.<token> and never exported.',
  },
  {
    id: 'diagnostics.read',
    name: 'Lifecycle Diagnostics & Media Timings',
    plane: 'Realtime Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'GET /api/diagnostics · GET /api/media/timings',
    inputs: 'None',
    outputs: 'Bounded operation lifecycle trace and per-object stage timings',
    errorCases: 'BACKEND_UNREACHABLE',
    notes: 'Loopback development telemetry; contains no media bytes or credentials.',
  },
  {
    id: 'social.channel_profile',
    name: 'Read / Publish Durable Channel Profile',
    plane: 'Durable Social Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'GET /api/social/profiles/{agent} · POST /api/social/profile',
    inputs: 'display_name (<=64B), bio (<=512B), optional http(s) avatar_url',
    outputs: 'Append-only ChannelProfileRecord committed to moq_social DNA',
    errorCases: 'INVALID_INPUT, BACKEND_UNREACHABLE (503 if moq_social not connected)',
    notes: 'Write route always acts as the local conductor agent; never trusts body author.',
  },
  {
    id: 'social.follow_toggle',
    name: 'Follow / Unfollow Channel & Read Lists',
    plane: 'Durable Social Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'GET /api/social/follows/{agent} · POST/DELETE /api/social/follow/{broadcaster}',
    inputs: 'broadcaster AgentPubKey',
    outputs: 'Deduplicated following & authoritatively verified followers lists',
    errorCases: 'INVALID_INPUT, BACKEND_UNREACHABLE',
    notes: 'Backed by AgentToFollowing + ChannelToFollower links in moq_social DNA.',
  },
  {
    id: 'social.categories',
    name: 'Category Index Read / Tag / Untag',
    plane: 'Durable Social Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'GET/POST/DELETE /api/social/categories/{slug}',
    inputs: 'Canonical slug ([a-z0-9-], 1..=32 bytes)',
    outputs: 'Deduplicated AgentPubKey list for category',
    errorCases: 'INVALID_INPUT, BACKEND_UNREACHABLE',
    notes: 'Deterministic ExternalHash anchor validated by moq_social_integrity.',
  },
  {
    id: 'social.durable_moderation',
    name: 'Durable Moderation Policy (Moderators & Bans)',
    plane: 'Durable Social Plane',
    status: 'existing_real_backend',
    endpointOrApi: 'GET /api/social/moderation/{broadcaster} · POST/DELETE /api/social/moderators/{target} · POST/DELETE /api/social/bans/{target}',
    inputs: 'target AgentPubKey',
    outputs: 'Deduplicated moderators & banned lists owned by channel broadcaster',
    errorCases: 'INVALID_INPUT, BACKEND_UNREACHABLE',
    notes: 'Durable DHT policy is eventually consistent; live enforcement is deferred to Phase 7.',
  },
  {
    id: 'realtime.authenticated_chat',
    name: 'Authenticated Realtime Live Chat, Presence & Timeouts (Phase 7)',
    plane: 'Realtime Plane',
    status: 'proposed_backend',
    endpointOrApi: 'Deferred to Phase 7 (MoQ realtime service)',
    inputs: 'Session-scoped authenticated messages and live moderation commands',
    outputs: 'Ephemeral chat frames, viewer presence, temporary timeouts',
    errorCases: 'CAPABILITY_NOT_IMPLEMENTED',
    notes: 'Intentionally excluded from this milestone; never written to the Holochain DHT.',
  },
  {
    id: 'browser.local_preferences',
    name: 'Recently Viewed Channels & Local Display Preferences',
    plane: 'Browser-Local',
    status: 'browser_local',
    endpointOrApi: 'Browser Memory / localStorage',
    inputs: 'Viewed channel keys, local display toggles',
    outputs: 'Client-only UI convenience state',
    errorCases: 'None',
    notes: 'Explicitly browser-local state — never authenticated moderation.',
  },
];
