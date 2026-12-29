import assert from 'node:assert/strict';
import { test, type TestContext } from 'node:test';
import { playWatchVideo } from './watchVideo';

function fixture(t: TestContext) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const connections: FakeSocket[] = [];
  const decoders: FakeDecoder[] = [];
  const paints: VideoFrame[] = [];
  const statuses: string[] = [];
  let ownsWatch = true;
  const token = 'a'.repeat(64);

  class FakeSocket {
    static readonly OPEN = 1;
    readyState = FakeSocket.OPEN;
    onclose?: (event: { code: number }) => void;
    onmessage?: (event: { data: ArrayBuffer }) => void;
    closed = false;

    constructor(readonly url: string, readonly protocols: string[]) {
      connections.push(this);
    }

    close() {
      this.closed = true;
      this.onclose?.({ code: 1000 });
    }

    sendFrame(key: boolean) {
      const data = new ArrayBuffer(15);
      const view = new DataView(data);
      view.setUint8(0, 1);
      view.setUint8(1, key ? 1 : 0);
      this.onmessage?.({ data });
    }
  }

  class FakeDecoder {
    state: CodecState = 'unconfigured';
    decoded = 0;

    constructor(readonly callbacks: VideoDecoderInit) {
      decoders.push(this);
    }

    configure() { this.state = 'configured'; }
    decode() { this.decoded++; }
    close() { this.state = 'closed'; }
  }

  function replaceGlobal(name: string, value: unknown) {
    const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
    Object.defineProperty(globalThis, name, { configurable: true, value });
    t.after(() => {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else Reflect.deleteProperty(globalThis, name);
    });
  }

  replaceGlobal('WebSocket', FakeSocket);
  replaceGlobal('VideoDecoder', FakeDecoder);
  replaceGlobal('EncodedVideoChunk', class {});
  const stop = playWatchVideo({
    url: 'ws://localhost/api/watch/video',
    token,
    ownsWatch: () => ownsWatch,
    drawFrame: (frame) => { paints.push(frame); },
    setStatus: (status) => { statuses.push(status); },
  });
  t.after(stop);
  return { token, connections, decoders, paints, statuses, stop, relinquish: () => { ownsWatch = false; } };
}

test('the same grant reconnects and starts a fresh decoder on a keyframe', (t) => {
  const { token, connections, decoders, paints } = fixture(t);
  const first = connections[0];
  first.sendFrame(true);
  assert.equal(decoders[0].decoded, 1);

  first.onclose?.({ code: 1006 });
  assert.equal(decoders[0].state, 'closed');
  t.mock.timers.tick(250);
  const second = connections[1];
  assert.equal(second.url, first.url);
  assert.deepEqual(second.protocols, ['moq-watch.v1', `moq-watch-token.${token}`]);

  let staleFrameClosed = false;
  decoders[0].callbacks.output({ close: () => { staleFrameClosed = true; } } as VideoFrame);
  assert.equal(staleFrameClosed, true);
  assert.equal(paints.length, 0);
  second.sendFrame(false);
  assert.equal(decoders.length, 1);
  second.sendFrame(true);
  assert.equal(decoders[1].decoded, 1);

  let frameClosed = false;
  decoders[1].callbacks.output({ close: () => { frameClosed = true; } } as VideoFrame);
  assert.equal(paints.length, 1);
  assert.equal(frameClosed, true);
  second.onclose?.({ code: 1006 });
  t.mock.timers.tick(250);
  assert.equal(connections.length, 3, 'decoded frames reset the retry budget');
});

test('ended, unavailable and superseded watches do not retry', async (t) => {
  for (const code of [1000, 1005, 1008, 4001, 4004, 4009]) {
    await t.test(String(code), (caseContext) => {
      const { connections } = fixture(caseContext);
      connections[0].onclose?.({ code });
      caseContext.mock.timers.tick(30_000);
      assert.equal(connections.length, 1);
    });
  }
});

test('disposing or relinquishing a watch cancels its pending retry', async (t) => {
  for (const action of ['stop', 'relinquish'] as const) {
    await t.test(action, (caseContext) => {
      const state = fixture(caseContext);
      state.connections[0].onclose?.({ code: 1006 });
      state[action]();
      caseContext.mock.timers.tick(30_000);
      assert.equal(state.connections.length, 1);
    });
  }
});

test('consecutive failures that produce no frames exhaust the retry budget', (t) => {
  const { connections, statuses } = fixture(t);
  for (const delay of [250, 500, 1000, 2000, 4000]) {
    connections.at(-1)?.onclose?.({ code: 1006 });
    t.mock.timers.tick(delay);
  }
  assert.equal(connections.length, 6);
  connections.at(-1)?.onclose?.({ code: 1006 });
  t.mock.timers.tick(30_000);
  assert.equal(connections.length, 6);
  assert.equal(statuses.at(-1), 'Video socket closed (1006)');
});
