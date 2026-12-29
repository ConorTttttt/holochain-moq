import assert from 'node:assert/strict';
import test from 'node:test';
import {
  buildSanitizedDiagnosticReport,
  collectDiagnosticSnapshot,
} from './diagnostics';
import { LivePipelineEngine } from './simulation';
import { createInitialSocialPlaneState } from './socialPlane';
import type { WebCodecsRuntimeState } from './webcodecs';
import type { DiagnosticsResponse } from '../api/types';
import type { BackendHealthProbe } from '../services/backendContracts';

const mockMediaState: WebCodecsRuntimeState = {
  supported: true,
  sourceMode: 'synthetic',
  activeCodec: 'av01.0.08M.08',
  codecLabel: 'AV1 (av01.0.08M.08)',
  captureWidth: 1280,
  captureHeight: 720,
  encodedRealChunks: 0,
  lastChunkBytes: 0,
  lastChunkType: null,
  hasActiveMediaTracks: false,
  activeTrackLabel: null,
  sourceError: null,
  sourceNotice: null,
  switchingSource: false,
  cameraEnabled: false,
  micEnabled: false,
  micMuted: false,
  micLabel: null,
  micLevel: 0,
  micLevelProvenance: 'unavailable',
  micError: null,
};

const mockHealthProbe: BackendHealthProbe = {
  mode: 'real_backend',
  conductorConnected: true,
  directoryDnaAvailable: true,
  socialDnaAvailable: true,
  moqGatewayReachable: true,
  localAgentPubKey: 'uhCAk-test-agent',
  provenance: 'measured',
  detail: 'Connected',
  checkedAtMs: 1733430000000,
};

const mockRealDiagnostics: DiagnosticsResponse = {
  build: {
    version: '0.1.0',
    git_sha: '64508d71b47f87fef64317ac9066e4241cfcf34c',
    git_short_sha: '64508d71',
    dirty: false,
    profile: 'release',
    target: 'x86_64-unknown-linux-gnu',
    os: 'linux',
    arch: 'x86_64',
    features: [],
  },
  lease: {
    state: 'active',
    renewal_count: 3,
    consecutive_failures: 0,
    expires_in_ms: 42500,
    last_error: null,
  },
  effective_config: null,
  media: {
    publisher: null,
    viewer: {
      objects_received: 120,
      bytes_received: 240_000,
      objects_forwarded: 118,
      bytes_forwarded: 236_000,
      keyframes_received: 6,
      bitrate_bps: 1_500_000,
      media_time_ms: 4000,
      queue_dropped: 1,
      queue_depth: 1,
      queue_capacity: 64,
      discards: {
        total: 1,
        queue_overflow: 1,
        detached_socket: 0,
        initial_buffer_overflow: 0,
        waiting_for_keyframe: 0,
        stale_generation: 0,
        reattach_clear: 0,
        detach_clear: 0,
        send_aborted: 0,
        duplicate_objects: 0,
        invalid_media: 0,
        explicit_cancel: 0,
      },
    },
    browser: {
      watch_id: '00000000-0000-0000-0000-000000000001',
      seq: 10,
      ws_generation: 1,
      epoch: 1,
      chunks_received: 118,
      decoder_inputs: 118,
      frames_decoded: 118,
      frames_rendered: 118,
      dropped_before_render: 0,
      decoder_errors: 0,
      waiting_for_keyframe: false,
      discarded_waiting_for_keyframe: 0,
      discarded_old_epoch: 0,
      render_backlog: 0,
      width: 1280,
      height: 720,
      decode_fps: 30,
      render_fps: 30,
      first_decoded_ms: 120,
      first_rendered_ms: 140,
      refresh_recovery_ms: null,
      avg_decode_ms: 2.1,
      avg_render_delay_ms: 1.5,
      js_heap_used_mb: 32,
      js_heap_limit_mb: 512,
      hardware_concurrency: 8,
      age_ms: 250,
      rendering_measurement_note: 'measured',
    },
    process: {
      cpu_seconds: 4.2,
      uptime_seconds: 95,
      rss_mb: 84.2,
      threads: 12,
      cpu_cores: 8,
      cpu_percent_total: 4.5,
      cpu_percent_since_last: 12.1,
      cpu_percent_semantics: 'normalized',
    },
    capture_subprocess: null,
  },
  resources: {
    active_shares: 0,
    active_watches: 1,
    video_sockets_open: 1,
    encoded_queue_depth: 1,
    encoded_queue_capacity: 64,
    encoded_queue_dropped: 1,
    operations_in_flight: 1,
    runtime_tasks: 4,
  },
  app_state: 'watching',
  liveness: {
    last_page_contact_age_ms: 200,
    last_owner_contact_age_ms: 200,
    video_sockets_open: 1,
    video_socket_generation: 1,
    stale_telemetry_rejected: 0,
  },
  current_share: null,
  current_watch: {
    id: 'op-watch-1',
    kind: 'watch',
    session_id: 'sess-1',
    elapsed_ms: 5000,
    phase: 'live',
    phase_age_ms: 5000,
    terminal: null,
    failure_kind: null,
    finalisation_started_ms: null,
    finalisation_completed_ms: null,
    finalisation_duration_ms: null,
    finalisation_attempts: 0,
    duplicate_finalisation: false,
    events: [],
  },
  recent: [],
};

test('Real Backend diagnostics surface Sprint 2 build, lease, discard, process, and browser telemetry with zero simulated metrics', () => {
  const snapshot = collectDiagnosticSnapshot({
    backendMode: 'real_backend',
    healthProbe: mockHealthProbe,
    pipeline: new LivePipelineEngine().snapshot(),
    social: createInitialSocialPlaneState(),
    mediaState: mockMediaState,
    realDiagnostics: mockRealDiagnostics,
    memoryReading: null,
    hardwareConcurrency: 8,
  });

  const byId = new Map(snapshot.metrics.map((m) => [m.id, m]));
  assert.equal(
    snapshot.metrics.some((m) => m.provenance === 'simulated'),
    false,
    'Real Backend mode must never emit simulated provenance'
  );

  assert.equal(byId.get('build_revision')?.provenance, 'measured');
  assert.match(byId.get('build_revision')?.value ?? '', /64508d71/);

  assert.equal(byId.get('session_lease')?.provenance, 'measured');
  assert.match(byId.get('session_lease')?.value ?? '', /active · 3 renewals/);

  assert.equal(byId.get('dropped_frames')?.provenance, 'measured');
  assert.match(byId.get('dropped_frames')?.value ?? '', /1 total \(Q 1/);

  assert.equal(byId.get('backend_process')?.provenance, 'measured');
  assert.match(byId.get('backend_process')?.value ?? '', /84\.2 MB/);

  assert.equal(byId.get('keyframe_recovery')?.provenance, 'measured');
  assert.match(byId.get('keyframe_recovery')?.value ?? '', /6 KF · Err 0 · Backlog 0/);

  const report = buildSanitizedDiagnosticReport({
    snapshot,
    dhtMediaFrameCalls: null,
    dhtChatWrites: null,
    extraContext: { appState: 'watching' },
  });
  assert.equal(report.architectureInvariants.dhtMediaFrameCalls, null);
  assert.equal(report.architectureInvariants.dhtChatWrites, null);
});
