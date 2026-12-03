import test from 'node:test';
import assert from 'node:assert/strict';
import {
  CONTROL_KIND_KEYFRAME_REQUEST,
  CONTROL_PACKET_BYTES,
  CONTROL_WIRE_VERSION,
  MEDIA_OBJECT_HEADER_BYTES,
  MEDIA_WIRE_VERSION,
  OPUS_FRAME_DURATION_MS,
  QUIC_PRIORITY_AUDIO,
  decodeKeyframeRequest,
  decodeMediaObjectHeader,
  decodeOpusAudioWireHeader,
  encodeKeyframeRequest,
  encodeMediaObjectHeader,
  encodeOpusAudioWireHeader,
  generateSyntheticLuma,
  validateControlObjectSize,
} from './wire';
import {
  BoundedFrameQueue,
  KeyframeRequestsHub,
  LivePipelineEngine,
  RecoveringDecoder,
  computeReconnectBackoffMs,
  selectVideoRenditionForBandwidth,
} from './simulation';

test('26-byte MediaObject header encodes and decodes big-endian fields accurately', () => {
  const encoded = encodeMediaObjectHeader({
    version: MEDIA_WIRE_VERSION,
    randomAccess: true,
    group: 16,
    sequence: 80,
    timestampMs: 2667,
  });

  assert.equal(encoded.byteLength, MEDIA_OBJECT_HEADER_BYTES);
  const decoded = decodeMediaObjectHeader(encoded);
  assert.deepEqual(decoded, {
    version: 1,
    randomAccess: true,
    isAudio: false,
    e2eEncrypted: false,
    group: 16,
    sequence: 80,
    timestampMs: 2667,
  });

  const deltaEncoded = encodeMediaObjectHeader({
    version: MEDIA_WIRE_VERSION,
    randomAccess: false,
    group: 16,
    sequence: 81,
    timestampMs: 2700,
  });
  assert.equal(decodeMediaObjectHeader(deltaEncoded).randomAccess, false);
});

test('Opus 20ms audio header encodes and decodes with high QUIC priority and E2E flag', () => {
  const encoded = encodeOpusAudioWireHeader({
    group: 4,
    sequence: 100,
    timestampMs: 2000,
    e2eEncrypted: true,
  });
  assert.equal(encoded.byteLength, MEDIA_OBJECT_HEADER_BYTES + 1);
  const decoded = decodeOpusAudioWireHeader(encoded);
  assert.equal(decoded.durationMs, OPUS_FRAME_DURATION_MS);
  assert.equal(decoded.quicPriority, QUIC_PRIORITY_AUDIO);
  assert.equal(decoded.e2eEncrypted, true);
  assert.equal(decoded.timestampMs, 2000);
});

test('10-byte reverse control packet validates strict size cap before buffering', () => {
  const packet = encodeKeyframeRequest({
    version: CONTROL_WIRE_VERSION,
    kind: CONTROL_KIND_KEYFRAME_REQUEST,
    requestId: 42,
  });
  assert.equal(packet.byteLength, CONTROL_PACKET_BYTES);
  assert.deepEqual(decodeKeyframeRequest(packet), {
    version: 1,
    kind: 1,
    requestId: 42,
  });

  assert.equal(validateControlObjectSize(10).valid, true);
  assert.equal(validateControlObjectSize(65536).valid, false);
  assert.throws(() => decodeKeyframeRequest(new Uint8Array(64)));
});

test('synthetic_luma generates deterministic 32x32 8-bit plane', () => {
  const frame0 = generateSyntheticLuma(0, 32, 32);
  const frame0Again = generateSyntheticLuma(0, 32, 32);
  const frame1 = generateSyntheticLuma(1, 32, 32);
  assert.equal(frame0.byteLength, 1024);
  assert.deepEqual(frame0, frame0Again);
  assert.notDeepEqual(frame0, frame1);
});

test('BoundedFrameQueue enforces DropOldest and Lossless policies', () => {
  const dropQ = new BoundedFrameQueue(2, 'DropOldest');
  dropQ.push({ captureSeq: 0, timestampMs: 0, width: 32, height: 32, sourceKind: 'synthetic' });
  dropQ.push({ captureSeq: 1, timestampMs: 33, width: 32, height: 32, sourceKind: 'synthetic' });
  dropQ.push({ captureSeq: 2, timestampMs: 66, width: 32, height: 32, sourceKind: 'synthetic' });
  assert.equal(dropQ.droppedCount, 1);
  assert.equal(dropQ.pop()?.captureSeq, 1);
  assert.equal(dropQ.pop()?.captureSeq, 2);

  const losslessQ = new BoundedFrameQueue(2, 'Lossless');
  assert.equal(
    losslessQ.push({ captureSeq: 0, timestampMs: 0, width: 32, height: 32, sourceKind: 'synthetic' }),
    true
  );
  assert.equal(
    losslessQ.push({ captureSeq: 1, timestampMs: 33, width: 32, height: 32, sourceKind: 'synthetic' }),
    true
  );
  assert.equal(
    losslessQ.push({ captureSeq: 2, timestampMs: 66, width: 32, height: 32, sourceKind: 'synthetic' }),
    false
  );
  assert.equal(losslessQ.droppedCount, 0);
});

test('RecoveringDecoder asks once per loss episode and resumes on random-access keyframe', () => {
  const dec = new RecoveringDecoder();
  const makeObj = (group: number, sequence: number, randomAccess: boolean) => ({
    group,
    sequence,
    timestampMs: sequence * 33,
    randomAccess,
    isForcedKeyframe: false,
    payloadBytes: randomAccess ? 450 : 90,
    captureSeq: sequence,
    rendition: 'video-720p' as const,
    quicPriority: 128,
    wireHeader: encodeMediaObjectHeader({
      version: 1,
      randomAccess,
      group,
      sequence,
      timestampMs: sequence * 33,
    }),
  });

  const r0 = dec.push(makeObj(0, 0, true));
  assert.equal(r0.decoded, true);
  assert.equal(r0.shouldSendKeyframeRequest, false);

  const r1 = dec.push(makeObj(0, 1, false));
  assert.equal(r1.decoded, true);

  const r4 = dec.push(makeObj(0, 4, false));
  assert.equal(dec.state, 'Waiting');
  assert.equal(r4.lossDetected, true);
  assert.equal(r4.shouldSendKeyframeRequest, true);
  assert.equal(r4.discarded, true);

  const r5 = dec.push(makeObj(0, 5, false));
  assert.equal(dec.state, 'Waiting');
  assert.equal(r5.shouldSendKeyframeRequest, false);
  assert.equal(r5.discarded, true);

  const r6 = dec.push(makeObj(1, 6, true));
  assert.equal(dec.state, 'Normal');
  assert.equal(r6.decoded, true);
  assert.equal(r6.recovered, true);
  assert.equal(dec.requestsSent, 1);
  assert.equal(dec.recoveryCount, 1);
});

test('KeyframeRequestsHub coalesces, throttles, and flags oversized/flooding sessions for eviction', () => {
  const hub = new KeyframeRequestsHub(500, 100);
  hub.registerSession('sub-a');
  hub.registerSession('sub-b');

  const o1 = hub.submitRequest('sub-a', 1000);
  assert.equal(o1.status, 'accepted');

  const o2 = hub.submitRequest('sub-b', 1010);
  assert.equal(o2.status, 'coalesced');
  assert.equal(hub.stats.coalesced, 1);

  const o3 = hub.submitRequest('sub-a', 1050);
  assert.equal(o3.status, 'rate_limited');
  assert.equal(hub.stats.rateLimited, 1);

  assert.equal(hub.pollShouldForceKeyframe(1020), true);
  assert.equal(hub.stats.forced, 1);

  // Oversized control frame rejected before buffering
  const oversized = hub.submitRequest('sub-b', 2000, 4096);
  assert.equal(oversized.status, 'oversized_rejected');
  assert.equal(oversized.evictSession, true);
});

test('ABR rendition selector and exponential reconnect backoff calculations', () => {
  assert.equal(selectVideoRenditionForBandwidth(2000), 'video-720p');
  assert.equal(selectVideoRenditionForBandwidth(800), 'video-360p');
  assert.equal(selectVideoRenditionForBandwidth(300), 'video-180p');

  assert.equal(computeReconnectBackoffMs(1), 200);
  assert.equal(computeReconnectBackoffMs(2), 400);
  assert.equal(computeReconnectBackoffMs(3), 800);
  assert.equal(computeReconnectBackoffMs(10), 3200);
});

test('LivePipelineEngine proves Phase 6D recovery, Phase 7+ Opus audio priority, Relay 1x upload, ABR, Auto-Reconnect & Hardening', () => {
  const engine = new LivePipelineEngine({
    fps: 15,
    keyframeInterval: 10,
    hubMinIntervalMs: 100,
    sessionMinIntervalMs: 50,
    topology: 'moq_relay',
    e2eEncrypted: true,
    bandwidthKbps: 2000,
    abrEnabled: true,
    autoReconnect: true,
  });

  // Warm up past 4-frame encoder delay
  for (let i = 0; i < 8; i++) {
    engine.step();
  }
  let snap = engine.snapshot();
  assert.equal(snap.holochainFrameCalls, 0);
  assert.equal(snap.relay.publisherUploadStreams, 1);
  assert.equal(snap.relay.relayFanoutSessions, 2);
  assert.equal(snap.relay.relayInspectedMediaBytes, 0);
  assert.ok(snap.publishedAudioFrames > 0);

  // Drop bandwidth to 300 kbps -> ABR switches cleanly to video-180p at next group boundary
  engine.updateConfig({ bandwidthKbps: 300 });
  for (let i = 0; i < 14; i++) {
    engine.step();
  }
  snap = engine.snapshot();
  assert.equal(snap.activeRendition, 'video-180p');
  assert.equal(snap.subscribers[0].activeRendition, 'video-180p');
  assert.ok(snap.subscribers[0].audioDecodedFrames > 20);

  // Simulate link drop on Subscriber B -> enters Reconnecting with exponential backoff and resumes cleanly
  engine.simulateLinkDrop('sub-b');
  snap = engine.snapshot();
  const subBDropped = snap.subscribers.find((s) => s.id === 'sub-b')!;
  assert.equal(subBDropped.terminationStatus, 'Reconnecting');
  assert.equal(subBDropped.reconnectAttempts, 1);

  for (let i = 0; i < 8; i++) {
    engine.step();
  }
  snap = engine.snapshot();
  const subBReconnected = snap.subscribers.find((s) => s.id === 'sub-b')!;
  assert.equal(subBReconnected.connected, true);
  assert.equal(subBReconnected.reconnectionsCompleted, 1);

  // Hostile-peer attacks all blocked with 0 Holochain calls and honest peers intact
  engine.simulateOversizedControlAttack(65536);
  engine.simulateKeyframeFloodAttack(8);
  engine.simulateStreamPileupAttack(16);
  snap = engine.snapshot();
  assert.equal(snap.hardening.rejectedControlFrames, 1);
  assert.ok(snap.hardening.rateLimitedRequests >= 3);
  assert.equal(snap.hardening.streamQuotaViolations, 1);
  assert.equal(snap.hardening.evictedHostileSessions, 3);
  assert.equal(snap.holochainFrameCalls, 0);
  assert.equal(snap.activeSessionCount, 2);
});
