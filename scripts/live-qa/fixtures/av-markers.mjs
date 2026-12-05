// Bounded synthetic source for a future authenticated native A/V browser run.
// Audio uses normalized mono PCM; video uses tightly packed I420.
export const fixture = Object.freeze({
  width: 160,
  height: 96,
  fps: 25,
  sampleRate: 48_000,
  samplesPerPacket: 960,
  durationMs: 2_400,
  alignment: Object.freeze({ audioStartSample: 4_800, videoTimestampMs: 320 }),
});

export const markers = Object.freeze([
  Object.freeze({ id: 1, startMs: 400, durationMs: 80, frequencyHz: 600 }),
  Object.freeze({ id: 2, startMs: 1_200, durationMs: 80, frequencyHz: 1_000 }),
  Object.freeze({ id: 3, startMs: 2_000, durationMs: 80, frequencyHz: 1_400 }),
]);

const samplesPerMs = fixture.sampleRate / 1_000;
const frameMs = 1_000 / fixture.fps;
const markerSize = 24;
const markerY = 36;
const markerX = [24, 68, 112]; // Pilot, least significant bit, most significant bit.

function checkIndex(index, count) {
  if (!Number.isInteger(index) || index < 0 || index >= count) {
    throw new RangeError('fixture index outside source duration');
  }
}

export function videoFrame(index) {
  checkIndex(index, fixture.durationMs / frameMs);
  const mediaMs = index * frameMs;
  const marker = markers.find(({ startMs, durationMs }) =>
    mediaMs >= startMs && mediaMs < startMs + durationMs);
  const lumaSize = fixture.width * fixture.height;
  const data = new Uint8Array(lumaSize * 3 / 2).fill(128);
  data.fill(24, 0, lumaSize);
  if (marker) {
    for (const [bit, x] of markerX.entries()) {
      if (bit > 0 && !(marker.id & (1 << (bit - 1)))) continue;
      for (let y = markerY; y < markerY + markerSize; y++) {
        const start = y * fixture.width + x;
        data.fill(220, start, start + markerSize);
      }
    }
  }
  return { timestampMs: fixture.alignment.videoTimestampMs + mediaMs, data };
}

export function audioPacketInput(index) {
  checkIndex(index, fixture.durationMs * samplesPerMs / fixture.samplesPerPacket);
  const mediaStartSample = index * fixture.samplesPerPacket;
  const startSample = fixture.alignment.audioStartSample + mediaStartSample;
  const samples = new Float32Array(fixture.samplesPerPacket);
  const marker = markers.find(({ startMs, durationMs }) =>
    mediaStartSample >= startMs * samplesPerMs &&
    mediaStartSample < (startMs + durationMs) * samplesPerMs);
  if (marker) {
    const offset = mediaStartSample - marker.startMs * samplesPerMs;
    const radiansPerSample = 2 * Math.PI * marker.frequencyHz / fixture.sampleRate;
    for (let sample = 0; sample < samples.length; sample++) {
      samples[sample] = 0.5 * Math.sin((offset + sample) * radiansPerSample);
    }
  }
  return {
    startSample,
    timestampUs: Math.floor(startSample * 1_000_000 / fixture.sampleRate),
    samples,
  };
}

// Use this on decoded luma or a normalized grayscale readback of the fixture.
export function videoMarkerId(luma, stride = fixture.width) {
  if (!Number.isInteger(stride) || stride < fixture.width || luma.length < stride * fixture.height) {
    throw new RangeError('undersized fixture luma plane');
  }
  const isBright = (x) => {
    let sum = 0;
    for (let y = markerY + 8; y < markerY + 16; y++) {
      for (let col = x + 8; col < x + 16; col++) sum += luma[y * stride + col];
    }
    return sum / 64 > 128;
  };
  if (!isBright(markerX[0])) return null;
  const id = Number(isBright(markerX[1])) + 2 * Number(isBright(markerX[2]));
  return id || null;
}

// A complete 20 ms observation window. The projected energy is insensitive to phase.
export function audioMarkerId(samples, sampleRate = fixture.sampleRate) {
  const length = sampleRate / 50;
  if (!Number.isInteger(length) || length <= 0 || samples.length !== length) {
    throw new RangeError('expected a complete 20 ms PCM window');
  }
  const energy = samples.reduce((sum, x) => sum + x * x, 0) / length;
  if (!(energy >= 0.0025)) return null;
  let winner = null;
  for (const { id, frequencyHz } of markers) {
    let sine = 0;
    let cosine = 0;
    const radiansPerSample = 2 * Math.PI * frequencyHz / sampleRate;
    for (let i = 0; i < length; i++) {
      sine += samples[i] * Math.sin(i * radiansPerSample);
      cosine += samples[i] * Math.cos(i * radiansPerSample);
    }
    const toneEnergy = 2 * (sine * sine + cosine * cosine) / (length * length);
    if (toneEnergy >= energy * 0.65) {
      if (winner !== null) return null;
      winner = id;
    }
  }
  return winner;
}
