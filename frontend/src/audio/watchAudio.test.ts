import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  AUDIO_RETRY_DELAYS_MS,
  MAX_CONSECUTIVE_DECODER_ERRORS,
  MAX_DECODE_QUEUE_PACKETS,
  WatchAudioController,
  type AudioContextLike,
  type AudioDataLike,
  type AudioDecoderLike,
  type AudioWebSocketLike,
  type AudioWorkletNodeLike,
} from './watchAudio';
import { audioTimestampUsFor, encodeAudioConfig, encodeAudioPacket } from './wire';
import type { AudioCapabilityEnv } from './capabilities';
import { DEFAULT_WORKLET_CREDITS } from './workletProcessor';

const TEST_TOKEN = 'a'.repeat(64);

class FakeWebSocket implements AudioWebSocketLike {
  binaryType = 'blob';
  readyState = 1;
  onopen: ((ev?: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onerror: ((ev?: unknown) => void) | null = null;
  onclose: ((ev: { code?: number; reason?: string }) => void) | null = null;
  closedWith: { code?: number; reason?: string } | null = null;

  constructor(
    public readonly url: string,
    public readonly protocols: string[]
  ) {}

  close(code?: number, reason?: string): void {
    this.readyState = 3;
    this.closedWith = { code, reason };
  }

  emitBinary(bytes: Uint8Array): void {
    const ab = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
    this.onmessage?.({ data: ab });
  }

  emitClose(code: number, reason = ''): void {
    this.readyState = 3;
    this.onclose?.({ code, reason });
  }
}

class FakeAudioData implements AudioDataLike {
  closed = false;
  readonly format = 'f32-planar';

  constructor(
    public readonly numberOfFrames: number,
    public readonly numberOfChannels: number,
    public readonly sampleRate: number,
    public readonly timestamp: number,
    private readonly value = 0.25
  ) {}

  copyTo(destination: ArrayBufferView): void {
    const f32 = destination as Float32Array;
    f32.fill(this.value);
  }

  close(): void {
    this.closed = true;
  }
}

class FakeAudioDecoder implements AudioDecoderLike {
  state = 'unconfigured';
  decodeQueueSize = 0;
  configuredWith: AudioDecoderConfig | null = null;
  decodedChunks: unknown[] = [];
  closed = false;

  constructor(
    public readonly output: (data: AudioDataLike) => void,
    public readonly error: (err: unknown) => void
  ) {}

  configure(config: AudioDecoderConfig): void {
    this.configuredWith = config;
    this.state = 'configured';
  }

  decode(chunk: unknown): void {
    this.decodedChunks.push(chunk);
    this.decodeQueueSize++;
  }

  emitDecoded(timestamp: number, frames = 960, channels = 2, rate = 48000): FakeAudioData {
    this.decodeQueueSize = Math.max(0, this.decodeQueueSize - 1);
    const data = new FakeAudioData(frames, channels, rate, timestamp);
    this.output(data);
    return data;
  }

  close(): void {
    this.state = 'closed';
    this.closed = true;
  }
}

class FakeWorkletNode implements AudioWorkletNodeLike {
  posted: Array<{ message: unknown; transfer?: Transferable[] }> = [];
  disconnected = false;
  portClosed = false;
  connectedTo: unknown = null;

  readonly port = {
    onmessage: null as ((ev: { data: unknown }) => void) | null,
    postMessage: (message: unknown, transfer?: Transferable[]) => {
      this.posted.push({ message, transfer });
    },
    close: () => {
      this.portClosed = true;
    },
  };

  connect(destination: unknown): void {
    this.connectedTo = destination;
  }

  disconnect(): void {
    this.disconnected = true;
  }

  returnCredits(count: number): void {
    this.port.onmessage?.({ data: { type: 'credit', count } });
  }

  emitAnchor(anchor: Record<string, unknown>): void {
    this.port.onmessage?.({ data: { type: 'anchor', ...anchor } });
  }
}

class FakeAudioContext implements AudioContextLike {
  state: AudioContextState = 'suspended';
  sampleRate = 48000;
  currentTime = 1.0;
  baseLatency = 0.01;
  outputLatency = 0.02;
  destination = { kind: 'destination' };
  closed = false;
  resumeSucceeds = true;
  modulesAdded: string[] = [];
  gainNodes: FakeGainNode[] = [];

  createGain(): FakeGainNode {
    const node = new FakeGainNode();
    this.gainNodes.push(node);
    return node;
  }

  readonly audioWorklet = {
    addModule: async (url: string) => {
      this.modulesAdded.push(url);
    },
  };

  getOutputTimestamp() {
    return { contextTime: this.currentTime - 0.02, performanceTime: 1000 };
  }

  async resume(): Promise<void> {
    if (this.resumeSucceeds) {
      this.state = 'running';
    }
  }

  async close(): Promise<void> {
    this.state = 'closed';
    this.closed = true;
  }
}

class FakeGainNode {
  gain = { value: 1 };
  connectedTo: unknown = null;
  disconnected = false;

  connect(destination: unknown): void {
    this.connectedTo = destination;
  }

  disconnect(): void {
    this.disconnected = true;
  }
}

function makeSupportedEnv(): AudioCapabilityEnv {
  class FakeCtxCtor {
    get audioWorklet() {
      return {};
    }
  }
  return {
    isSecureContext: true,
    crossOriginIsolated: false,
    WebSocket: FakeWebSocket,
    AudioDecoder: Object.assign(function () {}, {
      isConfigSupported: async () => ({ supported: true }),
    }),
    EncodedAudioChunk: function () {},
    AudioContext: FakeCtxCtor as unknown as AudioCapabilityEnv['AudioContext'],
    AudioWorkletNode: function () {},
  };
}

function createHarness(overrides?: {
  env?: AudioCapabilityEnv;
  ownsWatch?: () => boolean;
  resumeSucceeds?: boolean;
}) {
  const sockets: FakeWebSocket[] = [];
  const decoders: FakeAudioDecoder[] = [];
  const worklets: FakeWorkletNode[] = [];
  const timers: Array<{ id: number; fn: () => void; ms: number; cleared: boolean }> = [];
  let nextTimerId = 1;
  const ctx = new FakeAudioContext();
  if (overrides?.resumeSucceeds === false) ctx.resumeSucceeds = false;
  const revokedUrls: string[] = [];

  const controller = new WatchAudioController({
    url: 'ws://127.0.0.1:14460/api/watch/audio',
    token: TEST_TOKEN,
    ownsWatch: overrides?.ownsWatch ?? (() => true),
    env: overrides?.env ?? makeSupportedEnv(),
    createWebSocket: (url, protocols) => {
      const ws = new FakeWebSocket(url, protocols);
      sockets.push(ws);
      return ws;
    },
    createAudioDecoder: ({ output, error }) => {
      const dec = new FakeAudioDecoder(output, error);
      decoders.push(dec);
      return dec;
    },
    createEncodedAudioChunk: (init) => init,
    createAudioContext: () => ctx,
    createWorkletNode: () => {
      const node = new FakeWorkletNode();
      worklets.push(node);
      return node;
    },
    createWorkletUrl: () => 'blob:fake-worklet',
    revokeWorkletUrl: (u) => revokedUrls.push(u),
    setTimer: (fn, ms) => {
      const entry = { id: nextTimerId++, fn, ms, cleared: false };
      timers.push(entry);
      return entry.id;
    },
    clearTimer: (id) => {
      const found = timers.find((t) => t.id === id);
      if (found) found.cleared = true;
    },
  });

  return { controller, sockets, decoders, worklets, timers, ctx, revokedUrls };
}

function validConfig(epoch = 0, gen = 1n, aligned = true): Uint8Array {
  return encodeAudioConfig({
    epoch,
    audioGeneration: gen,
    sampleRate: 48000,
    channels: 2,
    frameDurationUs: 20000,
    hasAvAlignment: aligned,
    alignAudioStartSample: aligned ? 96000n : 0n,
    alignVideoTimestampMs: aligned ? 1500n : 0n,
  });
}

function validPacket(epoch: number, seq: bigint, startSample: bigint): Uint8Array {
  return encodeAudioPacket({
    epoch,
    sequence: seq,
    startSample,
    timestampUs: audioTimestampUsFor(startSample, 48000),
    samplesPerChannel: 960,
    opusPacket: new Uint8Array([0xfc, 0x01, 0x02, 0x03]),
  });
}

describe('WatchAudioController lifecycle, auth, backpressure, and teardown', () => {
  it('controls local output gain without activating playback and restores volume on unmute', async () => {
    const h = createHarness();
    assert.equal(h.controller.setVolume(0.25), 0.25);
    assert.equal(h.sockets.length, 0);
    await h.controller.unmute();
    h.sockets[0].emitBinary(validConfig(1, 2n, true));
    await new Promise((r) => setImmediate(r));

    const firstGain = h.ctx.gainNodes[0];
    assert.equal(h.worklets[0].connectedTo, firstGain);
    assert.equal(firstGain.connectedTo, h.ctx.destination);
    assert.equal(firstGain.gain.value, 0.25);
    assert.equal(h.controller.setVolume(2), 1);
    assert.equal(h.controller.setVolume(-1), 0);
    assert.equal(h.controller.setVolume(Number.NaN), 0);

    h.controller.setVolume(0.5);
    h.controller.mute();
    assert.equal(firstGain.gain.value, 0);
    h.controller.setVolume(0.75);
    assert.equal(firstGain.gain.value, 0);
    assert.equal(h.sockets.length, 1);

    await h.controller.unmute();
    h.sockets[1].emitBinary(validConfig(2, 3n, true));
    await new Promise((r) => setImmediate(r));

    const secondGain = h.ctx.gainNodes[1];
    assert.equal(firstGain.disconnected, true);
    assert.equal(secondGain.gain.value, 0.75);
    h.controller.dispose();
    assert.equal(secondGain.disconnected, true);
  });

  it('shares a pending worklet module load and connects only the latest audio configuration', async () => {
    const h = createHarness();
    let resolveLoad!: () => void;
    const pending = new Promise<void>((resolve) => { resolveLoad = resolve; });
    h.ctx.audioWorklet.addModule = (url: string) => {
      h.ctx.modulesAdded.push(url);
      return pending;
    };
    await h.controller.unmute();
    h.sockets[0].emitBinary(validConfig(1, 2n, false));
    await new Promise((r) => setImmediate(r));
    h.sockets[0].emitBinary(validConfig(2, 3n, true));
    await new Promise((r) => setImmediate(r));
    assert.equal(h.worklets.length, 0);
    assert.equal(h.ctx.modulesAdded.length, 1);

    resolveLoad();
    await new Promise((r) => setImmediate(r));
    assert.equal(h.worklets.length, 1);
    assert.equal(h.decoders.length, 1);
    assert.equal(h.controller.getTelemetry().audio_generation, 3);
    h.controller.dispose();
  });

  it('ignores a superseded resume result across mute and a newer unmute', async () => {
    for (const rejectOldResume of [false, true]) {
      const h = createHarness();
      let finishOldResume!: () => void;
      const pending = new Promise<void>((resolve, reject) => {
        finishOldResume = rejectOldResume ? () => reject(new Error('old gesture')) : resolve;
      });
      const resume = h.ctx.resume.bind(h.ctx);
      h.ctx.resume = () => pending;
      const oldAttempt = h.controller.unmute();
      await new Promise((r) => setImmediate(r));
      h.controller.mute();

      h.ctx.resume = resume;
      await h.controller.unmute();
      assert.equal(h.sockets.length, 1);
      finishOldResume();
      await oldAttempt;

      assert.equal(h.sockets.length, 1);
      assert.equal(h.controller.isMuted(), false);
      assert.equal(h.controller.getState(), 'connecting');
      h.controller.dispose();
    }
  });

  it('handles an audio context rejection while capability probing is still pending', async () => {
    const env = makeSupportedEnv();
    let finishProbe!: () => void;
    const probe = new Promise<{ supported: boolean }>((resolve) => {
      finishProbe = () => resolve({ supported: true });
    });
    env.AudioDecoder!.isConfigSupported = () => probe;
    const h = createHarness({ env });
    h.ctx.resume = async () => { throw new Error('gesture required'); };
    const attempt = h.controller.unmute();
    await new Promise((r) => setImmediate(r));
    finishProbe();
    await attempt;
    assert.equal(h.controller.getState(), 'autoplay_suspended');
    assert.equal(h.sockets.length, 0);
    h.controller.dispose();
  });

  it('starts muted, offers moq-watch.v1 + token subprotocol on unmute, and configures raw Opus without description', async () => {
    const h = createHarness();
    assert.equal(h.controller.getState(), 'muted');
    assert.equal(h.sockets.length, 0);

    await h.controller.unmute();
    assert.equal(h.sockets.length, 1);
    assert.deepEqual(h.sockets[0].protocols, ['moq-watch.v1', `moq-watch-token.${TEST_TOKEN}`]);
    assert.equal(h.sockets[0].url.includes(TEST_TOKEN), false);

    h.sockets[0].emitBinary(validConfig(1, 2n, true));
    await new Promise((r) => setImmediate(r));

    assert.equal(h.controller.getState(), 'buffering');
    assert.equal(h.decoders.length, 1);
    assert.deepEqual(h.decoders[0].configuredWith, {
      codec: 'opus',
      sampleRate: 48000,
      numberOfChannels: 2,
    });
    assert.equal('description' in (h.decoders[0].configuredWith ?? {}), false);

    // Deliver a valid packet and verify AudioData is always closed after copy
    h.sockets[0].emitBinary(validPacket(1, 1n, 0n));
    assert.equal(h.decoders[0].decodedChunks.length, 1);
    const data = h.decoders[0].emitDecoded(0);
    assert.equal(data.closed, true);

    const pcmMsgs = h.worklets[0].posted.filter(
      (p) => (p.message as { type?: string }).type === 'pcm'
    );
    assert.equal(pcmMsgs.length, 1);

    // Telemetry must never contain the bearer token
    const telJson = JSON.stringify(h.controller.getTelemetry());
    assert.equal(telJson.includes(TEST_TOKEN), false);
    assert.equal(h.controller.getTelemetry().audio_generation, 2);

    h.controller.dispose();
  });

  it('surfaces retryable autoplay_suspended when AudioContext stays suspended and recovers on retry', async () => {
    const h = createHarness({ resumeSucceeds: false });
    await h.controller.unmute();
    assert.equal(h.controller.getState(), 'autoplay_suspended');
    assert.equal(h.sockets.length, 0);

    // User clicks Unmute again and browser allows resume
    h.ctx.resumeSucceeds = true;
    await h.controller.unmute();
    assert.equal(h.controller.getState(), 'connecting');
    assert.equal(h.sockets.length, 1);
    h.controller.dispose();
  });

  it('surfaces video-only capability failures (insecure_context, codec_unsupported, worklet_unavailable)', async () => {
    const insecure = createHarness({
      env: { isSecureContext: false, WebSocket: FakeWebSocket },
    });
    await insecure.controller.unmute();
    assert.equal(insecure.controller.getState(), 'insecure_context');

    const unsupportedCodec = createHarness({
      env: {
        ...makeSupportedEnv(),
        AudioDecoder: Object.assign(function () {}, {
          isConfigSupported: async () => ({ supported: false }),
        }),
      },
    });
    await unsupportedCodec.controller.unmute();
    assert.equal(unsupportedCodec.controller.getState(), 'codec_unsupported');

    const noWorklet = createHarness({
      env: {
        isSecureContext: true,
        WebSocket: FakeWebSocket,
        AudioDecoder: Object.assign(function () {}, {
          isConfigSupported: async () => ({ supported: true }),
        }),
        EncodedAudioChunk: function () {},
      },
    });
    await noWorklet.controller.unmute();
    assert.equal(noWorklet.controller.getState(), 'worklet_unavailable');
  });

  it('rejects malformed packets & bad timestamps before AudioDecoder and ignores late callbacks from closed decoders', async () => {
    const h = createHarness();
    await h.controller.unmute();
    h.sockets[0].emitBinary(validConfig(1, 1n, false));
    await new Promise((r) => setImmediate(r));

    const firstDecoder = h.decoders[0];

    // Bad timestamp (off by 1 us)
    const badTs = encodeAudioPacket({
      epoch: 1,
      sequence: 1n,
      startSample: 960n,
      timestampUs: 20001n,
      samplesPerChannel: 960,
      opusPacket: new Uint8Array([0xfc, 0x01]),
    });
    h.sockets[0].emitBinary(badTs);
    assert.equal(firstDecoder.decodedChunks.length, 0);
    assert.equal(h.controller.getTelemetry().packets_dropped_invalid, 1);

    // Trigger epoch 2 config reset
    h.sockets[0].emitBinary(validConfig(2, 1n, false));
    await new Promise((r) => setImmediate(r));
    assert.equal(firstDecoder.closed, true);
    assert.equal(h.decoders.length, 2);

    // Late output callback from the CLOSED epoch-1 decoder must be ignored AND closed
    const lateData = firstDecoder.emitDecoded(20000);
    assert.equal(lateData.closed, true);
    assert.equal(h.controller.getTelemetry().packets_decoded, 0);

    // Late error callback from old decoder must NOT reset the new decoder
    firstDecoder.error(new Error('stale decode error'));
    assert.equal(h.decoders[1].closed, false);
    assert.equal(h.controller.getTelemetry().decoder_errors, 0);

    h.controller.dispose();
  });

  it('enforces bounded decode submit queue and worklet credit backpressure', async () => {
    const h = createHarness();
    await h.controller.unmute();
    h.sockets[0].emitBinary(validConfig(0, 1n, false));
    await new Promise((r) => setImmediate(r));

    const dec = h.decoders[0];

    // Flood MAX_DECODE_QUEUE_PACKETS + 3 without draining decoder -> extras dropped as overflow
    for (let i = 0; i < MAX_DECODE_QUEUE_PACKETS + 3; i++) {
      h.sockets[0].emitBinary(validPacket(0, BigInt(i + 1), BigInt(i * 960)));
    }
    assert.equal(dec.decodedChunks.length, MAX_DECODE_QUEUE_PACKETS);
    assert.equal(h.controller.getTelemetry().packets_dropped_overflow, 3);

    // Drain all 8 decoded frames -> consumes all 8 worklet credits
    for (let i = 0; i < DEFAULT_WORKLET_CREDITS; i++) {
      dec.emitDecoded(i * 20000);
    }
    // Now credits == 0: decode one more packet -> dropped on credit exhaustion, AudioData still closed
    h.sockets[0].emitBinary(validPacket(0, 100n, BigInt(100 * 960)));
    const droppedData = dec.emitDecoded(100 * 20000);
    assert.equal(droppedData.closed, true);
    assert.equal(h.controller.getTelemetry().packets_dropped_overflow, 4);

    // Return 1 credit -> next decoded block is posted to worklet
    h.worklets[0].returnCredits(1);
    h.sockets[0].emitBinary(validPacket(0, 101n, BigInt(101 * 960)));
    dec.emitDecoded(101 * 20000);
    const pcmCount = h.worklets[0].posted.filter(
      (p) => (p.message as { type?: string }).type === 'pcm'
    ).length;
    assert.equal(pcmCount, DEFAULT_WORKLET_CREDITS + 1);

    h.controller.dispose();
  });

  it('takes a new alignment without interrupting the sound', async () => {
    const h = createHarness();
    await h.controller.unmute();
    h.sockets[0].emitBinary(validConfig(0, 1n, false));
    await new Promise((r) => setImmediate(r));
    h.worklets[0].posted = [];
    const resets = h.controller.getTelemetry().decoder_resets;
    h.worklets[0].emitAnchor({ sourceSamplePos: 0, contextFrameIndex: 47040, playing: true });
    assert.equal(h.controller.getTelemetry().sync_mode, 'unaligned');

    h.sockets[0].emitBinary(validConfig(0, 1n, true));
    await new Promise((r) => setImmediate(r));
    assert.equal(h.controller.getTelemetry().sync_mode, 'audio_master');
    assert.equal(h.controller.getState(), 'playing');
    assert.equal(h.controller.getTelemetry().decoder_resets, resets);
    assert.equal(h.decoders.length, 1);
    assert.equal(h.worklets.length, 1);
    assert.deepEqual(h.worklets[0].posted, []);

    // Another epoch is another stream.
    h.sockets[0].emitBinary(validConfig(1, 1n, true));
    await new Promise((r) => setImmediate(r));
    assert.equal(h.decoders.length, 2);
    h.controller.dispose();
  });

  it('plays the sound later when the picture is always late, up to a limit', async () => {
    const h = createHarness();
    await h.controller.unmute();
    h.sockets[0].emitBinary(validConfig(0, 1n, true)); // video 1500 ms is audio 2000 ms
    await new Promise((r) => setImmediate(r));
    const worklet = h.worklets[0];
    const moves = () => worklet.posted
      .map((p) => p.message as { type: string; prebufferMs: number })
      .filter((m) => m.type === 'prebuffer')
      .map((m) => m.prebufferMs);
    // The context clock says 0.98 s: audio 3000 ms is audible now, which is video 2500 ms.
    const audible = (bufferFillMs: number) => worklet.emitAnchor({
      sourceSamplePos: 144000, contextFrameIndex: 47040, bufferFillMs, playing: true,
    });
    const lateFrames = () => {
      for (let i = 0; i < 30; i++) h.controller.evaluateVideoFrame(2300, 0);
    };

    audible(60);
    lateFrames();
    assert.deepEqual(moves(), [260]);
    // Paused: there is no audio clock, so the picture is shown as it comes.
    assert.deepEqual(h.controller.evaluateVideoFrame(2300, 0), { action: 'present', skewMs: null });
    worklet.emitAnchor({ playing: false });
    assert.equal(h.controller.getState(), 'buffering');

    audible(260);
    lateFrames();
    assert.deepEqual(moves(), [260, 400]);
    audible(380);
    lateFrames();
    assert.deepEqual(moves(), [260, 400], 'no more pauses at the limit');
    h.controller.dispose();
  });

  it('handles terminal close codes without retrying and uses bounded backoff for 4012', async () => {
    // 4010 -> no_audio_track (terminal)
    const h1 = createHarness();
    await h1.controller.unmute();
    h1.sockets[0].emitClose(4010, 'no_audio_track');
    assert.equal(h1.controller.getState(), 'no_audio_track');
    assert.equal(h1.timers.length, 0);

    // 4011 -> missing_metadata (terminal)
    const h2 = createHarness();
    await h2.controller.unmute();
    h2.sockets[0].emitClose(4011, 'missing_audio_metadata');
    assert.equal(h2.controller.getState(), 'missing_metadata');
    assert.equal(h2.timers.length, 0);

    // 4009 -> superseded (terminal)
    const h3 = createHarness();
    await h3.controller.unmute();
    h3.sockets[0].emitClose(4009, 'superseded');
    assert.equal(h3.controller.getState(), 'superseded');
    assert.equal(h3.timers.length, 0);

    // 4012 -> retryable with exact AUDIO_RETRY_DELAYS_MS until exhausted
    const h4 = createHarness();
    await h4.controller.unmute();
    for (let i = 0; i < AUDIO_RETRY_DELAYS_MS.length; i++) {
      h4.sockets[i].emitClose(4012, 'audio_temporarily_unavailable');
      assert.equal(h4.timers.length, i + 1);
      assert.equal(h4.timers[i].ms, AUDIO_RETRY_DELAYS_MS[i]);
      h4.timers[i].fn();
    }
    // Final close after retries exhausted -> temporarily_unavailable
    h4.sockets[AUDIO_RETRY_DELAYS_MS.length].emitClose(4012, 'audio_temporarily_unavailable');
    assert.equal(h4.controller.getState(), 'temporarily_unavailable');
    assert.equal(h4.timers.length, AUDIO_RETRY_DELAYS_MS.length);
  });

  it('stops retrying after MAX_CONSECUTIVE_DECODER_ERRORS and releases all resources on dispose', async () => {
    const h = createHarness();
    await h.controller.unmute();
    h.sockets[0].emitBinary(validConfig(0, 1n, false));
    await new Promise((r) => setImmediate(r));

    for (let i = 0; i < MAX_CONSECUTIVE_DECODER_ERRORS; i++) {
      h.decoders[i].error(new Error(`decode failure ${i}`));
    }
    assert.equal(h.controller.getState(), 'decoder_error');
    assert.equal(h.controller.getTelemetry().decoder_errors, MAX_CONSECUTIVE_DECODER_ERRORS);

    h.controller.dispose();
    assert.equal(h.worklets[0].disconnected, true);
    assert.equal(h.worklets[0].portClosed, true);
    assert.equal(h.ctx.closed, true);
    assert.deepEqual(h.revokedUrls, ['blob:fake-worklet']);
  });
});
