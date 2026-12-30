// Pure measurements on a recording from `sound-tap.mjs`.

/** Amplitude of `hz` in `samples[from, from + length)` (Goertzel). */
export function amplitude(samples, sampleRate, hz, from, length) {
  const k = 2 * Math.cos(2 * Math.PI * hz / sampleRate);
  let a = 0;
  let b = 0;
  for (let i = from; i < from + length; i++) [a, b] = [samples[i] + k * a - b, a];
  return 2 * Math.sqrt(Math.max(0, a * a + b * b - k * a * b)) / length;
}

export function samplesOf({ text }) {
  const samples = new Float32Array(text.length);
  for (let i = 0; i < text.length; i++) samples[i] = ((text.charCodeAt(i) << 16) >> 16) / 32767;
  return samples;
}

/** The page times at which a tone of `hz` started, to within about 5 ms. */
export function onsets(recording, hz) {
  const samples = samplesOf(recording);
  const { sampleRate, startMs } = recording;
  const window = Math.round(sampleRate / 100);
  const step = window >> 1;
  const found = [];
  let on = false;
  for (let at = 0; at + window <= samples.length; at += step) {
    const level = amplitude(samples, sampleRate, hz, at, window);
    // Half of the window is in the tone when it crosses half of the tone's level (0.4).
    if (!on && level > 0.2) found.push(startMs + (at + window / 2) * 1000 / sampleRate);
    if (level > 0.2) on = true;
    else if (level < 0.05) on = false;
  }
  return found;
}

/** The usual level of a constant tone of `hz` between two page times, and for how long it was missing. */
export function toneReport(recording, hz, fromMs, toMs = Infinity) {
  const samples = samplesOf(recording);
  const { sampleRate, startMs } = recording;
  const window = Math.round(sampleRate / 50);
  const levels = [];
  const index = ms => Math.max(0, Math.round((ms - startMs) * sampleRate / 1000));
  const end = Math.min(samples.length, index(toMs));
  for (let at = index(fromMs); at + window <= end; at += window) {
    levels.push(amplitude(samples, sampleRate, hz, at, window));
  }
  const level = levels.toSorted((a, b) => a - b)[levels.length >> 1] ?? 0;
  const missing = levels.flatMap((l, i) => (l < level * 0.6 ? [i * 20] : []));
  return {
    level,
    checkedMs: levels.length * 20,
    gapMs: missing.length * 20,
    firstGapAtMs: missing[0] ?? null,
  };
}
