import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  ALICE_AGENT_KEY,
  BOB_AGENT_KEY,
  INVALID_CAP_SECRET,
  MALLORY_AGENT_KEY,
} from './controlPlane';
import { LivePipelineEngine } from './simulation';
import {
  DEVON_AGENT_KEY,
  KAITO_AGENT_KEY,
  MAYA_AGENT_KEY,
  NORA_AGENT_KEY,
  applyModerationAction,
  buildChannelShareReference,
  createInitialSocialPlaneState,
  expireStaleStreamHeartbeats,
  filterChatMessagesLocally,
  filterDirectoryChannelsAdvanced,
  recordRecentlyViewedChannel,
  refreshDirectoryHeartbeats,
  sendRemoteChatSignal,
  setBroadcasterLiveStatus,
  setChannelSlowMode,
  updateChannelRules,
  updateLocalChatFilterPrefs,
  validateProfileFormInput,
  validateStreamFormInput,
} from './socialPlane';
import {
  buildSanitizedDiagnosticReport,
  classifyViewportLayout,
  collectDiagnosticSnapshot,
  sanitizeDiagnosticPayload,
} from './diagnostics';
import { SimulationBackendAdapter } from '../services/simulationAdapter';
import { RealBackendClient, validateSessionViewList } from '../api/realBackendClient';
import { RealBackendError } from '../api/types';
import { WebCodecsMediaController, WebCodecsRuntimeState } from './webcodecs';

function makeMockMediaState(
  overrides: Partial<WebCodecsRuntimeState> = {}
): WebCodecsRuntimeState {
  return {
    supported: true,
    sourceMode: 'synthetic',
    activeCodec: 'av01.0.04M.08',
    codecLabel: 'AV1 (av01.0.04M.08)',
    captureWidth: 320,
    captureHeight: 180,
    encodedRealChunks: 24,
    lastChunkBytes: 4200,
    lastChunkType: 'delta',
    hasActiveMediaTracks: false,
    activeTrackLabel: null,
    sourceError: null,
    sourceNotice: null,
    switchingSource: false,
    cameraEnabled: true,
    micEnabled: false,
    micMuted: false,
    micLabel: null,
    micLevel: 42,
    micLevelProvenance: 'simulated',
    micError: null,
    ...overrides,
  };
}

describe('Round 2 — Home & Discovery Filters, Recently Viewed & Offline Recovery', () => {
  it('filters directory by public vs invite-only access and available stream quality', () => {
    const state = createInitialSocialPlaneState();

    const inviteOnly = filterDirectoryChannelsAdvanced(state.channels, {
      category: 'All',
      query: '',
      accessFilter: 'Invite-Only',
    });
    assert.equal(inviteOnly.length, 1);
    assert.equal(inviteOnly[0].agentPubKey, MAYA_AGENT_KEY);

    const hdOnly = filterDirectoryChannelsAdvanced(state.channels, {
      category: 'All',
      query: '',
      qualityFilter: 'video-720p',
    });
    assert.ok(hdOnly.some((c) => c.agentPubKey === ALICE_AGENT_KEY));
    assert.ok(!hdOnly.some((c) => c.agentPubKey === NORA_AGENT_KEY));

    const combined = filterDirectoryChannelsAdvanced(state.channels, {
      category: 'Audio & DSP',
      query: 'opus',
      accessFilter: 'Public',
      qualityFilter: 'video-720p',
    });
    assert.equal(combined.length, 1);
    assert.equal(combined[0].agentPubKey, KAITO_AGENT_KEY);
  });

  it('tracks recently viewed channels without duplicates and caps at 6 entries', () => {
    let state = createInitialSocialPlaneState();
    state = recordRecentlyViewedChannel(state, MAYA_AGENT_KEY);
    state = recordRecentlyViewedChannel(state, NORA_AGENT_KEY);
    state = recordRecentlyViewedChannel(state, MAYA_AGENT_KEY);

    assert.equal(state.recentlyViewedChannelKeys[0], MAYA_AGENT_KEY);
    assert.equal(state.recentlyViewedChannelKeys[1], NORA_AGENT_KEY);
    assert.equal(
      state.recentlyViewedChannelKeys.filter((k) => k === MAYA_AGENT_KEY).length,
      1
    );
    assert.ok(state.recentlyViewedChannelKeys.length <= 6);
  });

  it('recovers expired channels after offline heartbeat lapse via refreshDirectoryHeartbeats', () => {
    let state = createInitialSocialPlaneState();
    state = expireStaleStreamHeartbeats(state, 10_000);
    const expiredNora = state.channels.find((c) => c.agentPubKey === NORA_AGENT_KEY);
    assert.equal(expiredNora?.status, 'Expired');

    state = refreshDirectoryHeartbeats(state);
    const recoveredNora = state.channels.find((c) => c.agentPubKey === NORA_AGENT_KEY);
    assert.equal(recoveredNora?.status, 'Active');
  });

  it('builds deterministic shareable channel URI and paths', () => {
    const ref = buildChannelShareReference(ALICE_AGENT_KEY);
    assert.equal(ref.uri, `holochain-moq://channel/${ALICE_AGENT_KEY}`);
    assert.equal(ref.profilePath, `/profile/${ALICE_AGENT_KEY}`);
    assert.equal(ref.watchPath, `/channel/${ALICE_AGENT_KEY}`);
  });
});

describe('Round 2 — Form Input Validation', () => {
  it('rejects invalid broadcast stream form inputs explicitly', () => {
    const emptyTitle = validateStreamFormInput({ title: '  ', tagsRaw: 'Rust' });
    assert.equal(emptyTitle.valid, false);
    assert.ok(emptyTitle.errors.title);

    const tooManyTags = validateStreamFormInput({
      title: 'Valid Stream Title',
      tagsRaw: 'a, b, c, d, e, f, g',
    });
    assert.equal(tooManyTags.valid, false);
    assert.ok(tooManyTags.errors.tags);

    const valid = validateStreamFormInput({
      title: 'Valid Holochain MoQ Broadcast',
      description: 'Testing WebCodecs AV1 + Opus',
      tagsRaw: 'Rust, MoQ, AV1',
    });
    assert.equal(valid.valid, true);
    assert.deepEqual(valid.errors, {});
  });

  it('rejects invalid channel profile inputs including bad handles and non-HTTPS social URLs', () => {
    const badHandle = validateProfileFormInput({
      displayName: 'Alice',
      handle: 'bad handle!@#',
      bio: 'Bio',
    });
    assert.equal(badHandle.valid, false);
    assert.ok(badHandle.errors.handle);

    const insecureUrl = validateProfileFormInput({
      displayName: 'Alice Chen',
      handle: 'alice_moq',
      bio: 'Systems engineer',
      socialLinks: [{ label: 'Site', url: 'javascript:alert(1)' }],
    });
    assert.equal(insecureUrl.valid, false);
    assert.ok(insecureUrl.errors.socialLinks);

    const ok = validateProfileFormInput({
      displayName: 'Alice Chen',
      handle: 'alice_moq',
      bio: 'Systems engineer',
      socialLinks: [
        { label: 'GitHub', url: 'https://github.com/ConorTttttt/holochain-moq' },
      ],
    });
    assert.equal(ok.valid, true);
  });
});

describe('Round 2 — Responsive Breakpoint Layout Classification', () => {
  it('classifies mobile, tablet, laptop, and desktop viewports consistently', () => {
    assert.deepEqual(classifyViewportLayout(390), {
      layout: 'mobile',
      columns: 1,
      sidebarMode: 'stacked',
    });
    assert.deepEqual(classifyViewportLayout(768), {
      layout: 'tablet',
      columns: 2,
      sidebarMode: 'stacked',
    });
    assert.deepEqual(classifyViewportLayout(1180), {
      layout: 'laptop',
      columns: 2,
      sidebarMode: 'docked',
    });
    assert.deepEqual(classifyViewportLayout(1440), {
      layout: 'desktop',
      columns: 3,
      sidebarMode: 'docked',
    });
  });
});

describe('Round 2 — Strict Runtime Validation & Real Backend Separation', () => {
  it('never coerces string "false" into boolean true when validating backend responses', () => {
    assert.throws(
      () =>
        validateSessionViewList([
          {
            session_id: '00000000-0000-0000-0000-000000000001',
            publisher: 'uhCAkAlice',
            title: 'Test',
            source: 'Screen',
            state: 'Live',
            created_at: 1000,
            expires_at: 2000,
            private: 'false', // MUST be rejected, never coerced to true!
          },
        ]),
      (err: unknown) =>
        err instanceof RealBackendError && err.message.includes('expected boolean')
    );
  });

  it('RealBackendClient.probeHealth queries real /api/state and /api/social/profiles (never /api/v1)', async () => {
    const requestedUrls: string[] = [];
    const client = new RealBackendClient('http://127.0.0.1:4480', async (input) => {
      const url = String(input);
      requestedUrls.push(url);
      if (url.endsWith('/api/state')) {
        return new Response(
          JSON.stringify({
            state: 'ready',
            agent: 'uhCAkRealAgent',
            share: null,
            watch: null,
            last_error: null,
            last_error_kind: null,
            last_notice: null,
            diag: null,
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } }
        );
      }
      if (url.includes('/api/social/profiles/')) {
        return new Response(JSON.stringify(null), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      return new Response('not found', { status: 404 });
    });

    const probe = await client.probeHealth();
    assert.equal(probe.conductorConnected, true);
    assert.equal(probe.directoryDnaAvailable, true);
    assert.equal(probe.socialDnaAvailable, true);
    assert.equal(probe.provenance, 'measured');
    assert.ok(requestedUrls.every((u) => !u.includes('/api/v1/')));
  });

  it('SimulationBackendAdapter explicitly labels responses as simulated and enforces ended/expired/admission failures', async () => {
    let state = createInitialSocialPlaneState();
    const adapter = new SimulationBackendAdapter(() => state);

    const health = await adapter.probeHealth();
    assert.equal(health.provenance, 'simulated');

    const rejected = await adapter.requestWatchAdmission({
      channelAgentKey: MAYA_AGENT_KEY,
      streamId: 'stream-maya-capgrant-04',
      inviteGrantToken: INVALID_CAP_SECRET,
    });
    assert.equal(rejected.admitted, false);
    assert.equal(rejected.reasonCode, 'ADMISSION_REJECTED');
    assert.equal(rejected.origin, 'simulated');

    state = setBroadcasterLiveStatus(state, false);
    const ended = await adapter.requestWatchAdmission({
      channelAgentKey: ALICE_AGENT_KEY,
      streamId: 'stream-alice-phase8-01',
    });
    assert.equal(ended.admitted, false);
    assert.equal(ended.reasonCode, 'STREAM_ENDED');

    state = expireStaleStreamHeartbeats(state, 10_000);
    const expired = await adapter.requestWatchAdmission({
      channelAgentKey: NORA_AGENT_KEY,
      streamId: 'stream-nora-fuzz-07',
    });
    assert.equal(expired.admitted, false);
    assert.equal(expired.reasonCode, 'SESSION_EXPIRED');
  });
});

describe('Round 2 — Moderation Permissions, Slow Mode & Local Display Filters', () => {
  it('separates durable policy vs temporary live-session moderation scopes and blocks unauthorized actors', () => {
    let state = createInitialSocialPlaneState();

    const badRules = updateChannelRules(state, {
      channelAgentKey: ALICE_AGENT_KEY,
      actorAgentKey: MALLORY_AGENT_KEY,
      actorHandle: 'mallory_spoofer',
      rules: ['Hack the planet'],
    });
    assert.equal(badRules.validation.valid, false);

    const badSlow = setChannelSlowMode(state, {
      channelAgentKey: ALICE_AGENT_KEY,
      actorAgentKey: MALLORY_AGENT_KEY,
      actorHandle: 'mallory_spoofer',
      seconds: 30,
    });
    assert.equal(badSlow.validation.valid, false);

    const banRes = applyModerationAction(state, {
      channelAgentKey: ALICE_AGENT_KEY,
      actorAgentKey: ALICE_AGENT_KEY,
      actorHandle: 'alice_moq',
      action: 'ban_user',
      targetAgentKey: MALLORY_AGENT_KEY,
      targetHandle: 'mallory_spoofer',
    });
    assert.equal(banRes.validation.valid, true);
    state = banRes.state;
    assert.equal(state.moderatorActivityLog[0].scope, 'durable_policy');

    const slowRes = setChannelSlowMode(state, {
      channelAgentKey: ALICE_AGENT_KEY,
      actorAgentKey: BOB_AGENT_KEY,
      actorHandle: 'bob_verifier',
      seconds: 15,
    });
    assert.equal(slowRes.validation.valid, true);
    state = slowRes.state;
    assert.equal(state.moderatorActivityLog[0].scope, 'temporary_session');
    assert.equal(state.slowModeSecondsByChannel[ALICE_AGENT_KEY], 15);

    const firstMsg = sendRemoteChatSignal(state, {
      channelAgentKey: ALICE_AGENT_KEY,
      senderAgentKey: DEVON_AGENT_KEY,
      senderHandle: 'devon_poly',
      text: 'First message!',
    });
    assert.equal(firstMsg.delivered, true);
    state = firstMsg.state;

    const secondMsg = sendRemoteChatSignal(state, {
      channelAgentKey: ALICE_AGENT_KEY,
      senderAgentKey: DEVON_AGENT_KEY,
      senderHandle: 'devon_poly',
      text: 'Rapid second message!',
    });
    assert.equal(secondMsg.delivered, false);
    assert.ok(secondMsg.dropReason?.includes('Slow mode active'));
  });

  it('applies browser-local chat display filters without mutating channel messages', () => {
    let state = createInitialSocialPlaneState();
    const delRes = applyModerationAction(state, {
      channelAgentKey: ALICE_AGENT_KEY,
      actorAgentKey: ALICE_AGENT_KEY,
      actorHandle: 'alice_moq',
      action: 'delete_message',
      messageId: 'sig-3',
    });
    state = delRes.state;
    state = updateLocalChatFilterPrefs(state, {
      hideDeleted: true,
      blockedKeywords: ['handshake'],
    });

    const allMsgs = state.chatByChannel[ALICE_AGENT_KEY];
    const filtered = filterChatMessagesLocally(allMsgs, state.chatFilterPrefs);
    assert.equal(allMsgs.length, 3);
    assert.equal(filtered.hiddenLocallyCount, 2);
    assert.equal(filtered.visible.length, 1);
  });
});

describe('Round 2 — Diagnostics Provenance & Safe-Field Allowlist Export', () => {
  it('never labels simulated frame drops, queue depths, or keyframe counters as measured', async () => {
    const engine = new LivePipelineEngine();
    engine.step();
    const social = createInitialSocialPlaneState();
    const simAdapter = new SimulationBackendAdapter(() => social);
    const healthProbe = await simAdapter.probeHealth();

    const simDiag = collectDiagnosticSnapshot({
      backendMode: 'simulation',
      healthProbe,
      pipeline: engine.snapshot(),
      social,
      mediaState: makeMockMediaState({ supported: true }),
    });
    for (const id of ['dropped_frames', 'queue_depth', 'keyframe_recovery', 'media_fps']) {
      const m = simDiag.metrics.find((x) => x.id === id);
      assert.equal(m?.provenance, 'simulated', `${id} must be simulated, not measured`);
    }

    const unreachableClient = new RealBackendClient('http://127.0.0.1:4480', async () => {
      throw new TypeError('connection refused');
    });
    const realProbe = await unreachableClient.probeHealth();
    const realDiag = collectDiagnosticSnapshot({
      backendMode: 'real_backend',
      healthProbe: realProbe,
      pipeline: engine.snapshot(),
      social,
      mediaState: makeMockMediaState({ supported: false, activeCodec: null }),
      memoryReading: null,
      hardwareConcurrency: 8,
    });
    for (const id of ['hc_conductor', 'quic_rtt', 'dropped_frames', 'queue_depth', 'keyframe_recovery']) {
      const m = realDiag.metrics.find((x) => x.id === id);
      assert.equal(m?.provenance, 'unavailable', `${id} must be unavailable in real_backend mode`);
    }
  });

  it('enforces an explicit safe-field allowlist and strips watch tokens, URL tokens, and local paths', async () => {
    const engine = new LivePipelineEngine();
    engine.step();
    const social = createInitialSocialPlaneState();
    const simAdapter = new SimulationBackendAdapter(() => social);
    const healthProbe = await simAdapter.probeHealth();

    const diag = collectDiagnosticSnapshot({
      backendMode: 'simulation',
      healthProbe,
      pipeline: engine.snapshot(),
      social,
      mediaState: makeMockMediaState(),
    });

    const report = buildSanitizedDiagnosticReport({
      snapshot: diag,
      dhtMediaFrameCalls: 0,
      dhtChatWrites: 0,
      extraContext: {
        activeCodec: 'av01.0.04M.08',
        capSecret: 'cap_sec_super_secret_token_999',
        privateKey: '-----BEGIN PRIVATE KEY-----\nMIIEvAIBADAN\n-----END PRIVATE KEY-----',
        watchToken: 'holochain-moq-watch.secret_watch_99',
        authorization: 'Bearer eyJhbGciOiJIUzI1NiJ9.secret',
        leakedUrl: 'ws://127.0.0.1:4480/api/watch/video?token=supersecret123',
        localPath: '/mnt/holochain/private/key.pem',
      },
    });

    // Non-allowlisted keys are excluded completely
    assert.deepEqual(Object.keys(report.extraContext ?? {}), ['activeCodec']);
    const serialized = JSON.stringify(report);
    assert.ok(!serialized.includes('cap_sec_super_secret_token_999'));
    assert.ok(!serialized.includes('secret_watch_99'));
    assert.ok(!serialized.includes('supersecret123'));
    assert.ok(!serialized.includes('MIIEvAIBADAN'));
    assert.ok(!serialized.includes('/mnt/holochain/private/key.pem'));

    const directSanitized = sanitizeDiagnosticPayload({
      url: 'http://127.0.0.1:4480/api?token=abc123&ok=1',
      proto: 'holochain-moq-watch.tok_xyz',
      nested: { api_key: 'sk-12345', safeField: 'ok' },
    });
    assert.ok(!directSanitized.url.includes('abc123'));
    assert.equal(directSanitized.proto, '[REDACTED]');
    assert.equal(directSanitized.nested.api_key, '[REDACTED]');
    assert.equal(directSanitized.nested.safeField, 'ok');
  });
});

describe('Round 2 — Microphone Capture Races, Cancellation, Mute & Teardown', () => {
  it('stops late-resolving microphone tracks when cancelled before getUserMedia resolves', async () => {
    const engine = new LivePipelineEngine();
    const ctrl = new WebCodecsMediaController(engine, () => {});
    let stopped = false;
    let resolveGum!: (stream: unknown) => void;
    const gumPromise = new Promise((resolve) => {
      resolveGum = resolve;
    });

    const origNav = globalThis.navigator;
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: {
        mediaDevices: {
          getUserMedia: () => gumPromise,
        },
      },
    });

    try {
      const enablePromise = ctrl.toggleMicrophone(true);
      // User cancels / disables mic BEFORE getUserMedia resolves
      await ctrl.toggleMicrophone(false);
      // Now getUserMedia resolves late
      resolveGum({
        getTracks: () => [{ stop: () => { stopped = true; } }],
        getAudioTracks: () => [{ label: 'Test Mic', enabled: true, stop: () => { stopped = true; } }],
      });
      await enablePromise;

      assert.equal(stopped, true, 'late-arriving microphone track must be stopped immediately');
      assert.equal(ctrl.getState().micEnabled, false);
    } finally {
      Object.defineProperty(globalThis, 'navigator', {
        configurable: true,
        value: origNav,
      });
      ctrl.dispose();
    }
  });

  it('handles microphone permission denial cleanly without throwing', async () => {
    const engine = new LivePipelineEngine();
    const ctrl = new WebCodecsMediaController(engine, () => {});
    const origNav = globalThis.navigator;
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: {
        mediaDevices: {
          getUserMedia: async () => {
            const err = new Error('Permission denied');
            err.name = 'NotAllowedError';
            throw err;
          },
        },
      },
    });

    try {
      await ctrl.toggleMicrophone(true);
      const st = ctrl.getState();
      assert.equal(st.micEnabled, false);
      assert.ok(st.micError && st.micError.length > 0);
    } finally {
      Object.defineProperty(globalThis, 'navigator', {
        configurable: true,
        value: origNav,
      });
      ctrl.dispose();
    }
  });
});
