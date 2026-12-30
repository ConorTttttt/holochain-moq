import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import vm from 'node:vm';
import {
  DEFAULT_WORKLET_CREDITS,
  PcmPlayoutRing,
  WORKLET_PROCESSOR_SOURCE,
  maxBufferMsFor,
  workletCreditsFor,
} from './workletProcessor';

const RATE = 48000;
const BLOCK = 960; // 20 ms

interface Player {
  enqueue(index: number): void;
  setPrebuffer(ms: number): void;
  /** Renders 20 ms and returns the first sample, or 0 for silence. */
  render(): number;
}

function block(index: number) {
  return {
    sourceStartSample: index * BLOCK,
    sourceSamplesPerChannel: BLOCK,
    channels: [new Float32Array(BLOCK).fill(index + 1)],
  };
}

function ring(): Player {
  const playout = new PcmPlayoutRing({ outputSampleRate: RATE, sourceSampleRate: RATE, channels: 1 });
  return {
    enqueue: (index) => void playout.enqueue(block(index)),
    setPrebuffer: (ms) => playout.setPrebuffer(ms),
    render() {
      const out = [new Float32Array(BLOCK)];
      playout.renderQuantum(out, 0);
      return out[0][0];
    },
  };
}

/** The script a browser really runs, with the few globals it has there. */
function script() {
  type Processor = {
    port: { onmessage: (ev: { data: unknown }) => void };
    process(inputs: unknown[], outputs: Float32Array[][]): boolean;
  };
  const posted: Array<Record<string, unknown>> = [];
  let create: (new (options: unknown) => Processor) | undefined;
  vm.runInNewContext(WORKLET_PROCESSOR_SOURCE, {
    AudioWorkletProcessor: class {
      port = { postMessage: (message: Record<string, unknown>) => posted.push(message) };
    },
    registerProcessor: (_name: string, processor: typeof create) => { create = processor; },
    sampleRate: RATE,
    currentFrame: 0,
    Float32Array,
    Array,
  });
  const processor = new create!({ processorOptions: { sourceSampleRate: RATE, channels: 1 } });
  const send = (data: unknown) => processor.port.onmessage({ data });
  const player: Player = {
    enqueue: (index) => send({ type: 'pcm', ...block(index) }),
    setPrebuffer: (ms) => send({ type: 'prebuffer', prebufferMs: ms, maxBufferMs: maxBufferMsFor(ms) }),
    render() {
      const out = [new Float32Array(BLOCK)];
      processor.process([], [out]);
      return out[0][0];
    },
  };
  return { player, posted };
}

for (const [name, make] of [
  ['PcmPlayoutRing', ring],
  ['the worklet script', () => script().player],
] as const) {
  describe(`${name}: playing the sound later or earlier`, () => {
    it('pauses for a longer prebuffer and goes on without losing anything', () => {
      const p = make();
      for (let i = 0; i < 3; i++) p.enqueue(i);
      assert.equal(p.render(), 1);
      p.setPrebuffer(200);
      const heard: number[] = [];
      for (let i = 3; i < 16; i++) {
        p.enqueue(i);
        heard.push(p.render());
      }
      // 40 ms were left, so 8 more blocks make 200 ms; then every block in order.
      assert.deepEqual(heard, [0, 0, 0, 0, 0, 0, 0, 2, 3, 4, 5, 6, 7]);
    });

    it('skips the oldest sound for a shorter prebuffer', () => {
      const p = make();
      p.setPrebuffer(200);
      for (let i = 0; i < 10; i++) p.enqueue(i);
      assert.equal(p.render(), 1);
      p.setPrebuffer(60);
      assert.equal(p.render(), 8);
    });
  });
}

describe('worklet script messages', () => {
  it('returns the credits of skipped blocks and says when it stops being audible', () => {
    const { player, posted } = script();
    player.setPrebuffer(200);
    for (let i = 0; i < 10; i++) player.enqueue(i);
    posted.length = 0;
    player.setPrebuffer(60);
    assert.deepEqual({ ...posted[0] }, { type: 'credit', count: 7 });
    posted.length = 0;
    player.setPrebuffer(300);
    assert.equal(posted[0].type, 'anchor');
    assert.equal(posted[0].playing, false);
  });

  it('allows as many blocks as the buffer can hold', () => {
    assert.equal(workletCreditsFor(50, 20), DEFAULT_WORKLET_CREDITS);
    assert.ok(workletCreditsFor(400, 20) * 20 >= maxBufferMsFor(400));
    assert.ok(workletCreditsFor(400, 10) * 10 >= maxBufferMsFor(400));
  });
});
