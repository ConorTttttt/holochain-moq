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
  DurableChannelProfile,
  PublishProfileRequest,
  RealBackendError,
  SessionView,
  ShareRequest,
  SocialFollowLists,
  SocialModerationLists,
  WatchRequest,
} from './types';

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
  if (kind === 'ended') {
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

  getState(watchToken?: string | null): Promise<AppStateView> {
    const headers: Record<string, string> = {};
    if (watchToken) {
      headers.Authorization = `Bearer ${watchToken}`;
    }
    return this.requestJson<AppStateView>('/api/state', {
      method: 'GET',
      headers,
    });
  }

  listSessions(): Promise<SessionView[]> {
    return this.requestJson<SessionView[]>('/api/sessions', { method: 'GET' });
  }

  startShare(req: ShareRequest): Promise<AppStateView> {
    return this.requestJson<AppStateView>('/api/share', {
      method: 'POST',
      body: JSON.stringify(req),
    });
  }

  stopShare(): Promise<AppStateView> {
    return this.requestJson<AppStateView>('/api/share/stop', {
      method: 'POST',
    });
  }

  startWatch(req: WatchRequest): Promise<AppStateView> {
    return this.requestJson<AppStateView>('/api/watch', {
      method: 'POST',
      body: JSON.stringify(req),
    });
  }

  stopWatch(watchId: string, watchToken: string): Promise<AppStateView> {
    return this.requestJson<AppStateView>(
      `/api/watches/${encodeURIComponent(watchId)}/stop`,
      {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${watchToken}`,
        },
      }
    );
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
