import assert from 'node:assert/strict';
import test from 'node:test';
import { audioMarkerId, audioPacketInput, fixture, markers, videoFrame, videoMarkerId } from './av-markers.mjs';

const { alignment, durationMs, sampleRate, samplesPerPacket } = fixture;
const frameMs = 1_000 / fixture.fps;
const blockMs = samplesPerPacket * 1_000 / sampleRate;

test('identifies every paired marker on an explicit nonzero publisher timeline', () => {
  const firstVideoMs = new Map();
  const firstAudioMs = new Map();
  for (let i = 0; i < durationMs / frameMs; i++) {
    const frame = videoFrame(i);
    const id = videoMarkerId(frame.data);
    if (id !== null && !firstVideoMs.has(id)) {
      firstVideoMs.set(id, frame.timestampMs - alignment.videoTimestampMs);
    }
  }
  for (let i = 0; i < durationMs / blockMs; i++) {
    const packet = audioPacketInput(i);
    const id = audioMarkerId(packet.samples);
    if (id !== null && !firstAudioMs.has(id)) {
      firstAudioMs.set(id, (packet.startSample - alignment.audioStartSample) * 1_000 / sampleRate);
    }
  }
  const expected = markers.map(({ id, startMs }) => [id, startMs]);
  assert.deepEqual([...firstVideoMs], expected);
  assert.deepEqual([...firstAudioMs], expected);
  assert.notEqual(videoFrame(0).timestampMs, audioPacketInput(0).timestampUs / 1_000);
});

test('supply paths produce the exact markers and silence over their full duration', () => {
  for (let i = 0; i < durationMs / frameMs; i++) {
    const expected = markers.find(m => i * frameMs >= m.startMs && i * frameMs < m.startMs + m.durationMs);
    const frame = videoFrame(i);
    assert.equal(frame.timestampMs, alignment.videoTimestampMs + i * frameMs);
    assert.equal(frame.data.length, fixture.width * fixture.height * 1.5);
    assert.equal(videoMarkerId(frame.data), expected?.id ?? null);
  }
  for (let i = 0; i < durationMs / blockMs; i++) {
    const expected = markers.find(m => i * blockMs >= m.startMs && i * blockMs < m.startMs + m.durationMs);
    const input = audioPacketInput(i);
    assert.equal(input.startSample, alignment.audioStartSample + i * samplesPerPacket);
    assert.equal(input.timestampUs, input.startSample * 1_000_000 / sampleRate);
    assert.equal(audioMarkerId(input.samples), expected?.id ?? null);
  }
});

test('readback tolerates luma amplitude and stride changes and rejects blank frames', () => {
  const stride = fixture.width + 32;
  const { data } = videoFrame(markers[2].startMs / frameMs);
  const padded = new Uint8Array(stride * fixture.height);
  for (let y = 0; y < fixture.height; y++) {
    for (let x = 0; x < fixture.width; x++) {
      padded[y * stride + x] = 16 + Math.round(0.8 * data[y * fixture.width + x]);
    }
  }
  assert.equal(videoMarkerId(padded, stride), 3);
  assert.equal(videoMarkerId(padded.fill(0), stride), null);
});

test('PCM probe recognizes each marker with gain, phase, and sample-rate variation', () => {
  for (const rate of [44_100, 48_000, 96_000]) {
    for (const { id, frequencyHz } of markers) {
      const samples = Float32Array.from({ length: rate / 50 }, (_, i) =>
        0.2 * Math.cos(2 * Math.PI * i * frequencyHz / rate + 0.4));
      assert.equal(audioMarkerId(samples, rate), id);
    }
  }
  const wrongTone = Float32Array.from({ length: samplesPerPacket }, (_, i) =>
    0.5 * Math.sin(2 * Math.PI * i * 800 / sampleRate));
  assert.equal(audioMarkerId(wrongTone), null);
  assert.equal(audioMarkerId(new Float32Array(samplesPerPacket)), null);
});

test('fixture bounds reject incomplete observations and reads outside the source', () => {
  assert.throws(() => audioMarkerId(new Float32Array(120)), RangeError);
  assert.throws(() => videoMarkerId(new Uint8Array(1)), RangeError);
  assert.throws(() => videoFrame(-1), RangeError);
  assert.throws(() => videoFrame(durationMs / frameMs), RangeError);
  assert.throws(() => audioPacketInput(durationMs / blockMs), RangeError);
});
