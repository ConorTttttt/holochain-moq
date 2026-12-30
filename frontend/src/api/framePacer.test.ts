import assert from 'node:assert/strict';
import { test, type TestContext } from 'node:test';
import { FramePacer } from './framePacer';

function fixture(t: TestContext) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let now = 0;
  const painted: number[] = [];
  const open = new Set<number>();
  let dropped = 0;
  const pacer = new FramePacer<{ id: number; close(): void }>(
    (frame) => painted.push(frame.id),
    () => dropped++,
    () => now
  );
  return {
    pacer, painted, open,
    dropped: () => dropped,
    push(id: number, holdMs: number) {
      open.add(id);
      pacer.push({ id, close: () => assert.ok(open.delete(id), `frame ${id} closed twice`) }, holdMs);
    },
    /** Time passes; `timers: false` is a busy page whose timers run late. */
    pass(ms: number, timers = true) {
      now += ms;
      if (timers) t.mock.timers.tick(ms);
    },
  };
}

test('frames without a hold are painted at once and closed', (t) => {
  const f = fixture(t);
  f.push(1, 0);
  f.push(2, 0);
  assert.deepEqual(f.painted, [1, 2]);
  assert.equal(f.open.size, 0);
});

test('held frames are painted in order when the sound reaches them', (t) => {
  const f = fixture(t);
  f.push(1, 80);
  f.pass(33);
  f.push(2, 80);
  f.pass(40);
  assert.deepEqual(f.painted, []);
  f.pass(7);
  assert.deepEqual(f.painted, [1]);
  f.pass(33);
  assert.deepEqual(f.painted, [1, 2]);
  assert.equal(f.open.size, 0);
  assert.equal(f.dropped(), 0);
});

test('after a late timer only the newest due frame is painted', (t) => {
  const f = fixture(t);
  f.push(1, 40);
  f.push(2, 60);
  f.push(3, 200);
  f.pass(100, false);
  f.pass(0);
  t.mock.timers.tick(40);
  assert.deepEqual(f.painted, [2]);
  assert.equal(f.dropped(), 1);
  assert.deepEqual([...f.open], [3]);
});

test('a frame that is due now replaces older held ones', (t) => {
  const f = fixture(t);
  f.push(1, 100);
  f.push(2, 120);
  f.push(3, 0);
  assert.deepEqual(f.painted, [3]);
  assert.equal(f.dropped(), 2);
  assert.equal(f.open.size, 0);
});

test('few frames are held, and clearing closes them without painting', (t) => {
  const f = fixture(t);
  for (let id = 1; id <= 8; id++) f.push(id, 100 + id);
  assert.equal(f.open.size, 6);
  assert.deepEqual(f.painted, [1, 2], 'the oldest are painted early');
  f.pacer.clear();
  f.pass(1000);
  assert.equal(f.open.size, 0);
  assert.deepEqual(f.painted, [1, 2]);
});
