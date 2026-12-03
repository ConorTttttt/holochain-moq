import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  CODEC_PREFERENCE_ORDER,
  classifyMediaPermissionError,
  negotiateVideoEncoderConfig,
  normalizeEvenDimensions,
  packMediaObjectWirePacket,
  unpackMediaObjectWirePacket,
} from './webcodecs';
import { LivePipelineEngine, MediaObject } from './simulation';
import { MEDIA_OBJECT_HEADER_BYTES, encodeMediaObjectHeader } from './wire';

describe('WebCodecs codec negotiation & 26-byte wire framing', () => {
  it('prefers AV1 -> VP9 -> VP8 in strict priority order', async () => {
    const tried: string[] = [];
    const vp9Result = await negotiateVideoEncoderConfig(
      { width: 640, height: 360, bitrate: 1_200_000, framerate: 15 },
      async (cfg) => {
        tried.push(cfg.codec);
        return { supported: cfg.codec === 'vp09.00.10.08', config: cfg };
      }
    );
    assert.deepEqual(tried, ['av01.0.04M.08', 'vp09.00.10.08']);
    assert.equal(vp9Result?.codec, 'vp09.00.10.08');

    const av1Result = await negotiateVideoEncoderConfig(
      { width: 641, height: 361, bitrate: 1_800_000, framerate: 24 },
      async (cfg) => ({ supported: cfg.codec === CODEC_PREFERENCE_ORDER[0], config: cfg })
    );
    assert.equal(av1Result?.codec, 'av01.0.04M.08');
    // Normalizes odd dimensions down to even
    assert.equal((av1Result?.config.width ?? 0) % 2, 0);
    assert.equal((av1Result?.config.height ?? 0) % 2, 0);

    const vp8Fallback = await negotiateVideoEncoderConfig(
      { width: 320, height: 180, bitrate: 650_000, framerate: 12 },
      async (cfg) => ({ supported: cfg.codec === 'vp8', config: cfg })
    );
    assert.equal(vp8Fallback?.codec, 'vp8');

    const noneSupported = await negotiateVideoEncoderConfig(
      { width: 320, height: 180, bitrate: 650_000, framerate: 12 },
      async () => ({ supported: false })
    );
    assert.equal(noneSupported, null);
  });

  it('packs and unpacks real encoded chunk payloads in the 26-byte MediaObject wire packet', () => {
    const headerBytes = encodeMediaObjectHeader({
      version: 1,
      randomAccess: true,
      isAudio: false,
      e2eEncrypted: false,
      group: 3,
      sequence: 42,
      timestampMs: 3500,
    });
    const fakeAv1Obu = new Uint8Array([0x12, 0x00, 0x0a, 0xaa, 0xbb, 0xcc, 0xdd]);
    const packet = packMediaObjectWirePacket(headerBytes, fakeAv1Obu);

    assert.equal(packet.byteLength, MEDIA_OBJECT_HEADER_BYTES + fakeAv1Obu.byteLength);

    const unpacked = unpackMediaObjectWirePacket(packet);
    assert.equal(unpacked.header.randomAccess, true);
    assert.equal(unpacked.header.group, 3);
    assert.equal(unpacked.header.sequence, 42);
    assert.equal(unpacked.header.timestampMs, 3500);
    assert.deepEqual(Array.from(unpacked.payload), Array.from(fakeAv1Obu));
  });

  it('normalizes odd/oversized dimensions to even real-time bounds', () => {
    const dims = normalizeEvenDimensions(1920, 1080, 640, 360);
    assert.equal(dims.width, 640);
    assert.equal(dims.height, 360);
    const odd = normalizeEvenDimensions(321, 181, 640, 360);
    assert.equal(odd.width % 2, 0);
    assert.equal(odd.height % 2, 0);
  });

  it('classifies camera and screen share permission errors cleanly', () => {
    const denied = classifyMediaPermissionError(
      { name: 'NotAllowedError', message: 'Permission denied' },
      'webcam'
    );
    assert.match(denied, /Webcam permission was denied/i);

    const screenCancel = classifyMediaPermissionError(
      { name: 'AbortError', message: 'Cancelled' },
      'screen'
    );
    assert.match(screenCancel, /Screen Share selection was cancelled/i);

    const noDevice = classifyMediaPermissionError(
      { name: 'NotFoundError', message: 'No camera' },
      'webcam'
    );
    assert.match(noDevice, /No webcam device was found/i);
  });
});

describe('LivePipelineEngine real WebCodecs chunk ingestion & forced keyframe recovery', () => {
  it('applies 26-byte wire framing, loss freeze, 10-byte reverse keyframe request, forced keyframe recovery, and late join on real encoded chunks', () => {
    const engine = new LivePipelineEngine({
      fps: 12,
      keyframeInterval: 100, // Keep periodic keyframes far away so recovery MUST use forced keyframe
      hubMinIntervalMs: 100,
      sessionMinIntervalMs: 50,
    });

    const delivered: Record<string, MediaObject[]> = { 'sub-a': [], 'sub-b': [] };
    engine.setSubscriberDeliveryListener((subId, obj) => {
      if (!delivered[subId]) delivered[subId] = [];
      delivered[subId].push(obj);
    });

    const encodeAndFeed = (forceType?: 'key' | 'delta') => {
      engine.advanceMediaClock(84);
      const decision = engine.prepareRealFrameForEncode();
      const chunkType: 'key' | 'delta' =
        forceType ??
        (decision.shouldForceKeyframe || decision.isPeriodic ? 'key' : 'delta');
      const payload =
        chunkType === 'key'
          ? new Uint8Array([0x01, 0x02, 0x03, 0x04, 0x05, 0x06])
          : new Uint8Array([0x10, 0x20, 0x30]);

      const obj = engine.ingestRealEncodedChunk({
        data: payload,
        type: chunkType,
        timestampUs: decision.timestampMs * 1000,
        durationUs: 84_000,
        codec: 'av01.0.04M.08',
        width: 320,
        height: 180,
        captureSeq: decision.captureSeq,
        timestampMs: decision.timestampMs,
        isForcedKeyframe: decision.shouldForceKeyframe,
        decoderConfig: { codec: 'av01.0.04M.08', codedWidth: 320, codedHeight: 180 },
      });
      return { decision, obj };
    };

    // Frame 0: initial keyframe
    const f0 = encodeAndFeed();
    assert.equal(f0.obj?.randomAccess, true);
    assert.equal(f0.obj?.wirePacket?.byteLength, MEDIA_OBJECT_HEADER_BYTES + 6);
    assert.equal(delivered['sub-a'].length, 1);
    assert.equal(delivered['sub-b'].length, 1);

    // Frame 1: normal delta
    const f1 = encodeAndFeed();
    assert.equal(f1.obj?.randomAccess, false);
    assert.equal(delivered['sub-b'].length, 2);

    // Inject 2-object loss on sub-b
    engine.injectLoss('sub-b', 2);

    // Frames 2 & 3 are dropped for sub-b, delivered to sub-a
    encodeAndFeed();
    encodeAndFeed();
    assert.equal(delivered['sub-a'].length, 4);
    assert.equal(delivered['sub-b'].length, 2);

    // Frame 4 (delta) arrives at sub-b with a sequence gap -> discarded (frozen!) & 10B reverse keyframe request sent!
    encodeAndFeed();
    let snap = engine.snapshot();
    let subB = snap.subscribers.find((s) => s.id === 'sub-b')!;
    assert.equal(subB.decoderState, 'Waiting');
    assert.equal(subB.discardedDeltas, 1);
    assert.equal(subB.requestsSent, 1);
    assert.equal(delivered['sub-b'].length, 2); // Still frozen — delta NOT delivered to VideoDecoder!

    // Frame 5: engine instructs real VideoEncoder to encode { keyFrame: true }!
    const f5 = encodeAndFeed();
    assert.equal(f5.decision.shouldForceKeyframe, true);
    assert.equal(f5.obj?.randomAccess, true);
    assert.equal(f5.obj?.isForcedKeyframe, true);

    snap = engine.snapshot();
    subB = snap.subscribers.find((s) => s.id === 'sub-b')!;
    assert.equal(subB.decoderState, 'Normal');
    assert.equal(subB.recoveryCount, 1);
    assert.equal(snap.forcedKeyframes, 1);
    assert.equal(delivered['sub-b'].length, 3); // Unfrozen on real forced keyframe!
    assert.equal(delivered['sub-b'][2].randomAccess, true);

    // Late subscriber joins cleanly on the latest group's real keyframe
    const late = engine.joinLateSubscriber();
    assert.ok(late);
    assert.equal(late.firstObjectRandomAccess, true);
    assert.equal(delivered[late.id]?.length, 1);
    assert.equal(delivered[late.id][0].randomAccess, true);
    assert.equal(delivered[late.id][0].codec, 'av01.0.04M.08');

    // Dual-plane invariant preserved strictly
    assert.equal(snap.holochainFrameCalls, 0);
  });
});
