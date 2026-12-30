/**
 * Real Backend Client for `crates/app-web`.
 *
 * Strictly communicates with the real Rust `app-web` HTTP and WebSocket API.
 * NEVER silently falls back to simulated identities, sessions, streams, or social data.
 */

import {
  ApiErrorBody,
  AppStateView,
  BackendErrorCategory,
  BrowserTelemetryReport,
  DiagnosticsResponse,
  DurableChannelProfile,
  PublishProfileRequest,
  RealBackendError,
  SessionView,
  ShareRequest,
  SocialFollowLists,
  SocialModerationLists,
  SoundInputChange,
  StreamCapabilitiesView,
  WatchRequest,
} from './types';
import { BackendHealthProbe } from '../services/backendContracts';

const VALID_OUTER_STATES = new Set(['starting', 'ready', 'sharing', 'watching']);

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

function assertStrictBoolean(val: unknown, field: string): boolean {
  if (typeof val !== 'boolean') {
    throw new RealBackendError(
      `Malformed backend response: expected boolean for "${field}", got ${typeof val}`,
      'server_error'
    );
  }
  return val;
}

function assertStrictString(val: unknown, field: string): string {
  if (typeof val !== 'string') {
    throw new RealBackendError(
      `Malformed backend response: expected string for "${field}", got ${typeof val}`,
      'server_error'
    );
  }
  return val;
}

function assertStrictNumber(val: unknown, field: string): number {
  if (typeof val !== 'number' || Number.isNaN(val)) {
    throw new RealBackendError(
      `Malformed backend response: expected number for "${field}", got ${typeof val}`,
      'server_error'
    );
  }
  return val;
}

export function validateAppStateView(raw: unknown): AppStateView {
  if (!isRecord(raw) || typeof raw.state !== 'string' || !VALID_OUTER_STATES.has(raw.state)) {
    throw new RealBackendError(
      'Malformed backend response: invalid AppStateView.state',
      'server_error'
    );
  }
  if (raw.agent !== null && raw.agent !== undefined && typeof raw.agent !== 'string') {
    throw new RealBackendError(
      'Malformed backend response: invalid AppStateView.agent',
      'server_error'
    );
  }
  if (raw.share !== null && raw.share !== undefined) {
    if (!isRecord(raw.share)) {
      throw new RealBackendError('Malformed backend response: invalid share object', 'server_error');
    }
    assertStrictString(raw.share.state, 'share.state');
    assertStrictBoolean(raw.share.finished, 'share.finished');
  }
  if (raw.watch !== null && raw.watch !== undefined) {
    if (!isRecord(raw.watch)) {
      throw new RealBackendError('Malformed backend response: invalid watch object', 'server_error');
    }
    assertStrictString(raw.watch.state, 'watch.state');
    assertStrictBoolean(raw.watch.finished, 'watch.finished');
    assertStrictNumber(raw.watch.pictures, 'watch.pictures');
    assertStrictNumber(raw.watch.epoch, 'watch.epoch');
  }
  return raw as unknown as AppStateView;
}

export function validateSessionViewList(raw: unknown): SessionView[] {
  if (!Array.isArray(raw)) {
    throw new RealBackendError(
      'Malformed backend response: /api/sessions must return an array',
      'server_error'
    );
  }
  return raw.map((item, idx) => {
    if (!isRecord(item)) {
      throw new RealBackendError(
        `Malformed backend response: session[${idx}] is not an object`,
        'server_error'
      );
    }
    assertStrictString(item.session_id, `sessions[${idx}].session_id`);
    assertStrictString(item.publisher, `sessions[${idx}].publisher`);
    assertStrictString(item.source, `sessions[${idx}].source`);
    assertStrictString(item.state, `sessions[${idx}].state`);
    assertStrictNumber(item.created_at, `sessions[${idx}].created_at`);
    assertStrictNumber(item.expires_at, `sessions[${idx}].expires_at`);
    assertStrictBoolean(item.private, `sessions[${idx}].private`);
    return item as unknown as SessionView;
  });
}

export type FetchLike = (
  input: string | URL,
  init?: RequestInit
) => Promise<Response>;

function classifyHttpError(
  status: number,
  body: ApiErrorBody | null
): { category: BackendErrorCategory; message: string; kind: string | null } {
  const kind = body?.kind ?? null;
  const message = body?.error || `Backend request failed with HTTP ${status}`;

  if (kind === 'unauthorized' || status === 401 || status === 403) {
    return { category: 'unauthorized', message, kind: kind ?? 'unauthorized' };
  }
  if (kind === 'expired') {
    return { category: 'expired', message, kind };
  }
  if (kind === 'ended' || kind === 'no_longer_shared') {
    return { category: 'ended', message, kind };
  }
  if (kind === 'not_found' || status === 404) {
    return { category: 'not_found', message, kind: kind ?? 'not_found' };
  }
  if (kind === 'connection_failed') {
    return { category: 'transport_failed', message, kind };
  }
  if (kind === 'publisher_unavailable' || status === 502 || status === 503) {
    return { category: 'service_unavailable', message, kind };
  }
  if (status === 409) {
    return { category: 'conflict', message, kind };
  }
  if (status === 400) {
    return { category: 'bad_request', message, kind };
  }
  if (status === 501) {
    return { category: 'not_implemented', message, kind };
  }
  return { category: 'server_error', message, kind };
}

export class RealBackendClient {
  private readonly baseUrl: string;
  private readonly fetchImpl: FetchLike;

  constructor(baseUrl = '', fetchImpl?: FetchLike) {
    this.baseUrl = baseUrl.replace(/\/+$/, '');
    this.fetchImpl =
      fetchImpl ??
      ((input, init) => {
        return fetch(input, init);
      });
  }

  private async requestJson<T>(
    path: string,
    init: RequestInit = {}
  ): Promise<T> {
    const url = `${this.baseUrl}${path}`;
    let res: Response;
    try {
      res = await this.fetchImpl(url, {
        ...init,
        headers: {
          Accept: 'application/json',
          ...(init.body ? { 'Content-Type': 'application/json' } : {}),
          ...(init.headers ?? {}),
        },
      });
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      throw new RealBackendError(
        `Unable to reach Holochain MoQ app-web backend (${detail}). Ensure holochain-moq-app-web is running.`,
        'service_unavailable',
        null,
        null
      );
    }

    if (!res.ok) {
      let body: ApiErrorBody | null = null;
      try {
        body = (await res.json()) as ApiErrorBody;
      } catch {
        // Non-JSON error response
      }
      const classified = classifyHttpError(res.status, body);
      throw new RealBackendError(
        classified.message,
        classified.category,
        res.status,
        classified.kind
      );
    }

    if (res.status === 204) {
      return undefined as T;
    }

    return (await res.json()) as T;
  }

  // --- Existing app-web control & discovery routes ---

  async getState(watchToken?: string | null): Promise<AppStateView> {
    const headers: Record<string, string> = {};
    if (watchToken) {
      headers.Authorization = `Bearer ${watchToken}`;
    }
    const raw = await this.requestJson<unknown>('/api/state', {
      method: 'GET',
      headers,
    });
    return validateAppStateView(raw);
  }

  async listSessions(): Promise<SessionView[]> {
    const raw = await this.requestJson<unknown>('/api/sessions', { method: 'GET' });
    return validateSessionViewList(raw);
  }

  async startShare(req: ShareRequest): Promise<AppStateView> {
    const raw = await this.requestJson<unknown>('/api/share', {
      method: 'POST',
      body: JSON.stringify(req),
    });
    return validateAppStateView(raw);
  }

  async stopShare(sessionId?: string | null): Promise<AppStateView> {
    const raw = await this.requestJson<unknown>('/api/share/stop', {
      method: 'POST',
      body: sessionId ? JSON.stringify({ session_id: sessionId }) : undefined,
    });
    return validateAppStateView(raw);
  }

  /** Change one sound input of the share `sessionId`, which must still be running. */
  async setShareSound(sessionId: string, change: SoundInputChange): Promise<AppStateView> {
    const raw = await this.requestJson<unknown>('/api/share/sound', {
      method: 'POST',
      body: JSON.stringify({ session_id: sessionId, ...change }),
    });
    return validateAppStateView(raw);
  }

  async startWatch(req: WatchRequest): Promise<AppStateView> {
    const raw = await this.requestJson<unknown>('/api/watch', {
      method: 'POST',
      body: JSON.stringify(req),
    });
    return validateAppStateView(raw);
  }

  async stopWatch(watchId: string, watchToken: string): Promise<AppStateView> {
    const raw = await this.requestJson<unknown>(
      `/api/watch/${encodeURIComponent(watchId)}/stop`,
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${watchToken}`,
        },
      }
    );
    return validateAppStateView(raw);
  }

  getDiagnostics(): Promise<DiagnosticsResponse> {
    return this.requestJson<DiagnosticsResponse>('/api/diagnostics', {
      method: 'GET',
    });
  }

  getCapabilities(): Promise<StreamCapabilitiesView> {
    return this.requestJson<StreamCapabilitiesView>('/api/capabilities', {
      method: 'GET',
    });
  }

  postWatchTelemetry(
    watchId: string,
    watchToken: string,
    report: BrowserTelemetryReport
  ): Promise<void> {
    return this.requestJson<void>(
      `/api/watch/${encodeURIComponent(watchId)}/telemetry`,
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${watchToken}`,
        },
        body: JSON.stringify(report),
      }
    );
  }

  getMediaTimings(): Promise<Record<string, unknown>> {
    return this.requestJson<Record<string, unknown>>('/api/media/timings', {
      method: 'GET',
    });
  }

  /**
   * Probes the real Rust `app-web` server via `/api/state` and (when an agent is present)
   * `/api/social/profiles/{agent}`. Never calls fictional `/api/v1/*` endpoints and never
   * falls back to simulated data.
   */
  async probeHealth(): Promise<BackendHealthProbe> {
    const checkedAtMs = Date.now();
    try {
      const state = await this.getState();
      let socialDnaAvailable = false;
      if (state.agent) {
        try {
          await this.getProfile(state.agent);
          socialDnaAvailable = true;
        } catch {
          socialDnaAvailable = false;
        }
      }
      return {
        mode: 'real_backend',
        conductorConnected: state.state !== 'starting',
        directoryDnaAvailable: Boolean(state.agent),
        socialDnaAvailable,
        moqGatewayReachable: true,
        localAgentPubKey: state.agent,
        provenance: 'measured',
        detail: socialDnaAvailable
          ? `Connected to app-web (${state.state}); moq_directory and moq_social ready.`
          : `Connected to app-web (${state.state}); moq_directory ready, moq_social unavailable.`,
        checkedAtMs,
      };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      return {
        mode: 'real_backend',
        conductorConnected: false,
        directoryDnaAvailable: false,
        socialDnaAvailable: false,
        moqGatewayReachable: false,
        localAgentPubKey: null,
        provenance: 'unavailable',
        detail: msg,
        checkedAtMs,
      };
    }
  }

  videoWebSocketUrl(): string {
    if (this.baseUrl) {
      const wsBase = this.baseUrl.replace(/^http/i, 'ws');
      return `${wsBase}/api/watch/video`;
    }
    if (typeof window !== 'undefined') {
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      return `${proto}//${window.location.host}/api/watch/video`;
    }
    return 'ws://127.0.0.1:4480/api/watch/video';
  }

  audioWebSocketUrl(): string {
    if (this.baseUrl) {
      const wsBase = this.baseUrl.replace(/^http/i, 'ws');
      return `${wsBase}/api/watch/audio`;
    }
    if (typeof window !== 'undefined') {
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      return `${proto}//${window.location.host}/api/watch/audio`;
    }
    return 'ws://127.0.0.1:4480/api/watch/audio';
  }

  // --- Durable Social API routes (wired in Phase 5) ---

  getProfile(agent: string): Promise<DurableChannelProfile | null> {
    return this.requestJson<DurableChannelProfile | null>(
      `/api/social/profiles/${encodeURIComponent(agent)}`,
      { method: 'GET' }
    );
  }

  publishProfile(req: PublishProfileRequest): Promise<DurableChannelProfile> {
    return this.requestJson<DurableChannelProfile>('/api/social/profile', {
      method: 'POST',
      body: JSON.stringify(req),
    });
  }

  followChannel(broadcaster: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/follow/${encodeURIComponent(broadcaster)}`,
      { method: 'POST' }
    );
  }

  unfollowChannel(broadcaster: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/follow/${encodeURIComponent(broadcaster)}`,
      { method: 'DELETE' }
    );
  }

  getFollowLists(agent: string): Promise<SocialFollowLists> {
    return this.requestJson<SocialFollowLists>(
      `/api/social/follows/${encodeURIComponent(agent)}`,
      { method: 'GET' }
    );
  }

  getChannelsByCategory(slug: string): Promise<string[]> {
    return this.requestJson<string[]>(
      `/api/social/categories/${encodeURIComponent(slug)}`,
      { method: 'GET' }
    );
  }

  setChannelCategory(slug: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/categories/${encodeURIComponent(slug)}`,
      { method: 'POST' }
    );
  }

  removeChannelCategory(slug: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/categories/${encodeURIComponent(slug)}`,
      { method: 'DELETE' }
    );
  }

  getModerationLists(broadcaster: string): Promise<SocialModerationLists> {
    return this.requestJson<SocialModerationLists>(
      `/api/social/moderation/${encodeURIComponent(broadcaster)}`,
      { method: 'GET' }
    );
  }

  assignModerator(target: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/moderators/${encodeURIComponent(target)}`,
      { method: 'POST' }
    );
  }

  revokeModerator(target: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/moderators/${encodeURIComponent(target)}`,
      { method: 'DELETE' }
    );
  }

  banUser(target: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/bans/${encodeURIComponent(target)}`,
      { method: 'POST' }
    );
  }

  unbanUser(target: string): Promise<void> {
    return this.requestJson<void>(
      `/api/social/bans/${encodeURIComponent(target)}`,
      { method: 'DELETE' }
    );
  }
}
