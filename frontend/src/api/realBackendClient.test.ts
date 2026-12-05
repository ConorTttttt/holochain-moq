import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { RealBackendClient } from './realBackendClient';
import { RealBackendError } from './types';

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('RealBackendClient', () => {
  it('throws service_unavailable on network failure and never falls back to simulated data', async () => {
    const client = new RealBackendClient('http://127.0.0.1:4480', async () => {
      throw new TypeError('fetch failed');
    });

    await assert.rejects(
      () => client.getState(),
      (err: unknown) => {
        assert.ok(err instanceof RealBackendError);
        assert.equal(err.category, 'service_unavailable');
        assert.equal(err.status, null);
        return true;
      }
    );
  });

  it('distinguishes unauthorized, expired, ended, and transport errors from app-web', async () => {
    const cases: Array<{ status: number; kind: string; expected: string }> = [
      { status: 403, kind: 'unauthorized', expected: 'unauthorized' },
      { status: 410, kind: 'expired', expected: 'expired' },
      { status: 410, kind: 'ended', expected: 'ended' },
      { status: 502, kind: 'connection_failed', expected: 'transport_failed' },
      { status: 409, kind: 'conflict', expected: 'conflict' },
    ];

    for (const tc of cases) {
      const client = new RealBackendClient('http://127.0.0.1:4480', async () =>
        jsonResponse({ error: `failure: ${tc.kind}`, kind: tc.kind }, tc.status)
      );
      await assert.rejects(
        () => client.startWatch({ session_id: '00000000-0000-0000-0000-000000000001' }),
        (err: unknown) => {
          assert.ok(err instanceof RealBackendError);
          assert.equal(err.category, tc.expected);
          assert.equal(err.status, tc.status);
          return true;
        }
      );
    }
  });

  it('passes bearer watch_token on getState and stopWatch', async () => {
    const seen: Array<{ url: string; auth: string | null; method: string }> = [];
    const client = new RealBackendClient('http://127.0.0.1:4480', async (input, init) => {
      const headers = new Headers(init?.headers);
      seen.push({
        url: String(input),
        auth: headers.get('Authorization'),
        method: init?.method ?? 'GET',
      });
      return jsonResponse({
        state: 'ready',
        agent: 'uhCAkRealAgent',
        share: null,
        watch: null,
        last_error: null,
        last_error_kind: null,
        last_notice: null,
        diag: null,
      });
    });

    await client.getState('secret-token-123');
    await client.stopWatch('watch-42', 'secret-token-123');

    assert.equal(seen.length, 2);
    assert.equal(seen[0].url, 'http://127.0.0.1:4480/api/state');
    assert.equal(seen[0].auth, 'Bearer secret-token-123');
    assert.equal(seen[1].url, 'http://127.0.0.1:4480/api/watch/watch-42/stop');
    assert.equal(seen[1].method, 'POST');
    assert.equal(seen[1].auth, 'Bearer secret-token-123');
  });

  it('scopes broadcast Stop to the displayed session', async () => {
    const id = '00000000-0000-0000-0000-000000000001';
    const client = new RealBackendClient('http://127.0.0.1:4480', async (input, init) => {
      assert.equal(String(input), 'http://127.0.0.1:4480/api/share/stop');
      assert.equal(init?.method, 'POST');
      assert.deepEqual(JSON.parse(String(init?.body)), { session_id: id });
      return jsonResponse({ state: 'ready', share: null, watch: null });
    });
    await client.stopShare(id);
  });

  it('derives WebSocket URL from configured baseUrl', () => {
    const client = new RealBackendClient('http://127.0.0.1:4480');
    assert.equal(client.videoWebSocketUrl(), 'ws://127.0.0.1:4480/api/watch/video');
  });
});
