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
      { status: 502, kind: 'no_longer_shared', expected: 'ended' },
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

  it('changes the sound only of the share and input it names', async () => {
    const id = '00000000-0000-4000-8000-000000000001';
    const client = new RealBackendClient('http://127.0.0.1:4480', async (input, init) => {
      assert.equal(String(input), 'http://127.0.0.1:4480/api/share/sound');
      assert.equal(init?.method, 'POST');
      assert.deepEqual(JSON.parse(String(init?.body)), { session_id: id, input: 'computer', volume: 40 });
      return jsonResponse({ state: 'sharing', share: null, watch: null });
    });
    await client.setShareSound(id, { input: 'computer', volume: 40 });
  });

  it('derives WebSocket URL from configured baseUrl', () => {
    const client = new RealBackendClient('http://127.0.0.1:4480');
    assert.equal(client.videoWebSocketUrl(), 'ws://127.0.0.1:4480/api/watch/video');
  });

  it('fetches streaming capabilities and forwards stream_config in startShare', async () => {
    const calls: Array<{ url: string; method: string; body?: unknown }> = [];
    const client = new RealBackendClient('http://127.0.0.1:4484', async (input, init) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ url, method, body });
      if (url.endsWith('/api/capabilities')) {
        return jsonResponse({
          default_profile: 'standard',
          default_encoder: 'rav1e',
          profiles: [
            { id: 'low_bandwidth', label: 'Low bandwidth (360p15)', width: 640, height: 360, fps: 15, exploratory: false },
            { id: 'standard', label: 'Standard (720p15)', width: 1280, height: 720, fps: 15, exploratory: false },
          ],
          encoders: [
            {
              id: 'rav1e',
              label: 'rav1e',
              available: true,
              version: '0.8.1',
              reason: null,
              preset_min: 0,
              preset_max: 10,
              default_preset: 10,
              quality_mode: 'quantizer',
              quality_min: 0,
              quality_max: 255,
              default_quality: 60,
              supports_tiles: true,
              supports_in_flight: false,
            },
          ],
          limits: {
            min_width: 64,
            max_width: 3840,
            width_step: 8,
            min_height: 64,
            max_height: 2160,
            height_step: 2,
            min_fps: 1,
            max_core_fps: 30,
            max_exploratory_fps: 60,
            min_keyframe_ms: 100,
            max_keyframe_ms: 10000,
            min_keyframe_frames: 1,
            max_keyframe_frames: 600,
            default_keyframe_frames: 5,
            max_threads: 8,
            default_threads: 4,
            max_tiles: 16,
            default_tiles: 4,
            max_in_flight: 16,
            max_raw_queue_capacity: 16,
            default_raw_queue_capacity: 4,
          },
        });
      }
      return jsonResponse({
        state: 'sharing',
        agent: null,
        share: {
          state: 'live',
          source: 'synthetic',
          session_id: '00000000-0000-0000-0000-000000000009',
          title: 'Configured Stream',
          created_at: 1,
          expires_at: 2,
          access: 'public',
          allowed_agents: null,
          objects_published: 0,
          viewers: 0,
          finished: false,
          effective_config: {
            profile: 'low_bandwidth',
            source: 'synthetic',
            width: 640,
            height: 360,
            fps: 15,
            encoder: 'rav1e',
            encoder_version: '0.8.1',
            preset: 9,
            quality_mode: 'quantizer',
            quality_value: 70,
            keyframe_interval_frames: 15,
            keyframe_interval_ms: 1000,
            threads: 4,
            tiles: 4,
            in_flight: 1,
            raw_queue_capacity: 4,
            exploratory: false,
          },
        },
        watch: null,
        last_error: null,
        last_error_kind: null,
        last_notice: null,
        diag: null,
      });
    });

    const caps = await client.getCapabilities();
    assert.equal(caps.default_profile, 'standard');
    assert.equal(caps.encoders[0].id, 'rav1e');

    const state = await client.startShare({
      source: 'synthetic',
      title: 'Configured Stream',
      stream_config: {
        profile: 'low_bandwidth',
        encoder: 'rav1e',
        preset: 9,
        quality: 70,
        keyframe_interval_ms: 1000,
      },
    });
    assert.equal(state.share?.effective_config?.width, 640);
    assert.equal(state.share?.effective_config?.keyframe_interval_ms, 1000);
    assert.equal(calls[1].url, 'http://127.0.0.1:4484/api/share');
    assert.deepEqual((calls[1].body as { stream_config: unknown }).stream_config, {
      profile: 'low_bandwidth',
      encoder: 'rav1e',
      preset: 9,
      quality: 70,
      keyframe_interval_ms: 1000,
    });
  });
});
