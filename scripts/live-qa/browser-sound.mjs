// Plays beeps and flashes through the real players in a real browser, records what comes out of
// the page, and measures how clean the sound is and how far it is from the picture.
// Needs FFmpeg with libopus and an AV1 encoder. See docs/LIVE-QA.md.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { chromium, firefox } from 'playwright-core';
import { recordSound } from './sound-tap.mjs';
import { onsets, toneReport } from './sound-analysis.mjs';

const engine = process.env.QA_BROWSER ?? 'chromium';
const only = process.argv[2];
const frontend = path.resolve(import.meta.dirname, '../../frontend');
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'moq-sound-'));

const FPS = 30;
const RATE = 48_000;
const PACKET = 960;
const SECONDS = 10;
const HUM_HZ = 300; // Always on, so that every gap shows.
const BEEP_HZ = 1_500; // The first 100 ms of every second, together with a white picture.
// One moment at the publisher: this sample was heard while this picture was seen.
const ALIGN_SAMPLE = 4_800;
const ALIGN_VIDEO_MS = 320;

/** What each case does to the arrival of the media, in ms, and how far off it may end up. */
const cases = {
  'picture 150 ms after the sound': { videoLate: 150 },
  'picture 400 ms after the sound': { videoLate: 400 },
  'sound 120 ms after the picture': { audioLate: 120 },
  'uneven network': { videoLate: 120, jitter: 40 },
  'relation to the picture known a second late': { videoLate: 200, alignmentLate: 1_000 },
};

function ffmpeg(...args) {
  execFileSync('ffmpeg', ['-v', 'error', '-y', ...args], { cwd: work });
}

function videoChunks() {
  ffmpeg('-f', 'lavfi', '-i', `color=black:s=320x180:r=${FPS}:d=${SECONDS}`,
    '-vf', "drawbox=c=white:t=fill:enable='lt(mod(t+0.001,1),0.1)'", '-pix_fmt', 'yuv420p',
    '-c:v', 'libaom-av1', '-cpu-used', '8', '-usage', 'realtime', '-lag-in-frames', '0', '-g', String(FPS), 'video.ivf');
  const flags = execFileSync('ffprobe', ['-v', 'error', '-show_entries', 'packet=flags', '-of', 'csv=p=0', 'video.ivf'],
    { cwd: work, encoding: 'utf8' }).trim().split(/\r?\n/);
  const file = fs.readFileSync(path.join(work, 'video.ivf'));
  const chunks = [];
  for (let at = 32; at < file.length;) {
    const length = file.readUInt32LE(at);
    chunks.push(file.subarray(at + 12, at + 12 + length));
    at += 12 + length;
  }
  assert.equal(chunks.length, flags.length);
  return chunks.map((data, i) => ({ data, key: flags[i].includes('K') }));
}

function opusPackets() {
  ffmpeg('-f', 'lavfi', '-i',
    `aevalsrc='0.1*sin(2*PI*${HUM_HZ}*t)+0.4*sin(2*PI*${BEEP_HZ}*t)*lt(mod(t,1),0.1)':s=${RATE}:d=${SECONDS}`,
    '-c:a', 'libopus', '-b:a', '64k', '-frame_duration', '20', '-application', 'lowdelay', 'sound.ogg');
  const file = fs.readFileSync(path.join(work, 'sound.ogg'));
  const packets = [];
  let parts = [];
  for (let at = 0; at < file.length;) {
    assert.equal(file.toString('latin1', at, at + 4), 'OggS');
    const count = file[at + 26];
    let data = at + 27 + count;
    for (const size of file.subarray(at + 27, at + 27 + count)) {
      parts.push(file.subarray(data, data + size));
      data += size;
      if (size < 255) {
        packets.push(Buffer.concat(parts));
        parts = [];
      }
    }
    at = data;
  }
  return packets.slice(2); // Without the two header packets.
}

function videoMessage({ data, key }, index) {
  const head = Buffer.alloc(14);
  head[0] = 1;
  head[1] = Number(key);
  head.writeUInt32BE(1, 2);
  head.writeBigUInt64BE(BigInt(ALIGN_VIDEO_MS + Math.round(index * 1000 / FPS)), 6);
  return Buffer.concat([head, data]);
}

function soundConfig(aligned) {
  const data = Buffer.alloc(39);
  data[0] = 2;
  data[1] = Number(aligned);
  data.writeUInt32BE(1, 2);
  data.writeBigUInt64BE(1n, 6);
  data.writeUInt32BE(RATE, 14);
  data[18] = 1;
  data.writeUInt32BE(20_000, 19);
  if (aligned) {
    data.writeBigUInt64BE(BigInt(ALIGN_SAMPLE), 23);
    data.writeBigUInt64BE(BigInt(ALIGN_VIDEO_MS), 31);
  }
  return data;
}

function soundMessage(data, index) {
  const head = Buffer.alloc(35);
  const start = ALIGN_SAMPLE + index * PACKET;
  head[0] = 1;
  head.writeUInt32BE(1, 2);
  head.writeBigUInt64BE(BigInt(index), 6);
  head[14] = 1;
  head.writeBigUInt64BE(BigInt(start), 15);
  head.writeBigUInt64BE(BigInt(start) * 1_000_000n / BigInt(RATE), 23);
  head.writeUInt32BE(PACKET, 31);
  return Buffer.concat([head, data]);
}

/** Sends every message at its time; jitter delays messages but never reorders them. */
async function deliver(messages) {
  messages.sort((a, b) => a.at - b.at);
  const start = performance.now();
  for (const { at, send } of messages) {
    const wait = start + at - performance.now();
    if (wait > 0) await sleep(wait);
    send();
  }
}

function jittered(late, jitter) {
  let last = 0;
  let seed = 1;
  return at => {
    seed = seed * 16_807 % 2_147_483_647;
    last = Math.max(last, at + late + jitter * (seed / 2_147_483_647));
    return last;
  };
}

async function runCase(browser, base, media, { videoLate = 0, audioLate = 0, jitter = 0, alignmentLate = 0 }) {
  const context = await browser.newContext();
  try {
    await context.addInitScript(recordSound);
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.route('**/sound-harness', route => route.fulfill({
      contentType: 'text/html', body: '<!doctype html><title>Sound harness</title><canvas></canvas><button>Listen</button>',
    }));
    const sockets = {};
    const opened = kind => new Promise(resolve => { sockets[kind] = resolve; });
    const ready = [opened('video'), opened('sound')];
    await page.routeWebSocket('**/fixture-video', socket => sockets.video(socket));
    await page.routeWebSocket('**/fixture-sound', socket => sockets.sound(socket));
    await page.goto(`${base}/sound-harness`);
    await page.evaluate(async () => {
      const { playWatchVideo } = await import('/src/api/watchVideo.ts');
      const { WatchAudioController } = await import('/src/audio/watchAudio.ts');
      const options = { token: 'fixture', ownsWatch: () => true };
      const sound = new WatchAudioController({ ...options, url: `ws://${location.host}/fixture-sound` });
      const canvas = document.querySelector('canvas');
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      window.sound = sound;
      window.flashes = [];
      window.paints = [];
      let white = false;
      playWatchVideo({
        ...options,
        url: `ws://${location.host}/fixture-video`,
        evaluateVideoFrame: (timestampMs, epoch) => sound.evaluateVideoFrame(timestampMs, epoch),
        drawFrame(frame) {
          ctx.drawImage(frame, 0, 0, canvas.width, canvas.height);
          const now = performance.now();
          window.paints.push(now);
          const bright = ctx.getImageData(10, 10, 1, 1).data[0] > 128;
          if (bright && !white) window.flashes.push(now);
          white = bright;
        },
        setStatus() {},
      });
      document.querySelector('button').onclick = () => void sound.unmute();
    });
    await page.getByRole('button').click();
    const connected = await Promise.race([Promise.all(ready), sleep(15_000)]);
    assert.ok(connected, `the players did not connect; sound: ${await page.evaluate(() => window.sound.getState())}`);
    const [video, sound] = connected;
    const epoch = Buffer.alloc(5);
    epoch[0] = 2;
    epoch.writeUInt32BE(1, 1);
    video.send(epoch);
    sound.send(soundConfig(alignmentLate === 0));
    // Playwright's sockets replace the ones that the recorder reads this from.
    await page.evaluate(moment => window.qaSound.relate(moment),
      { rate: RATE, sample: ALIGN_SAMPLE, videoMs: ALIGN_VIDEO_MS });
    await page.waitForFunction(() => window.sound.getState() === 'buffering');
    const videoAt = jittered(videoLate, jitter);
    const soundAt = jittered(audioLate, jitter);
    await deliver([
      ...media.video.map((data, i) => ({ at: videoAt(i * 1000 / FPS), send: () => video.send(data) })),
      ...media.sound.map((data, i) => ({ at: soundAt((i + 1) * PACKET * 1000 / RATE), send: () => sound.send(data) })),
      ...(alignmentLate ? [{ at: alignmentLate, send: () => sound.send(soundConfig(true)) }] : []),
    ]);
    const result = await page.evaluate(() => ({
      flashes: window.flashes, paints: window.paints, recording: window.qaSound.take(),
      report: window.sound.getTelemetry(), events: window.qaSound.events,
      picture: window.qaSound.picture(performance.now() - 3_000, performance.now()),
    }));
    assert.deepEqual(errors, []);
    return result;
  } finally {
    await context.close();
  }
}

/** For each beep how much later its flash was painted, in ms. */
function offsets(flashes, beeps) {
  return beeps.map(beep => flashes.map(flash => flash - beep)
    .reduce((best, d) => (Math.abs(d) < Math.abs(best) ? d : best), Infinity));
}

const vitePort = 20_000 + process.pid % 20_000;
const vite = spawn(process.execPath, [path.join(frontend, 'node_modules/vite/bin/vite.js'),
  '--host', '127.0.0.1', '--port', String(vitePort), '--strictPort', '--bypass-lock'],
{ cwd: frontend, env: { ...process.env, DISABLE_HMR: 'true' }, stdio: 'ignore' });
let browser;
let failed = false;
try {
  const base = `http://127.0.0.1:${vitePort}`;
  for (let i = 0; !(await fetch(base).then(r => r.ok, () => false)); i++) {
    assert.ok(i < 100 && vite.exitCode === null, 'Vite did not start');
    await sleep(200);
  }
  const media = { video: videoChunks().map(videoMessage), sound: opusPackets().map(soundMessage) };
  browser = await ({ chromium, firefox })[engine].launch({
    executablePath: process.env.QA_BROWSER_BIN || undefined,
    ...(engine === 'chromium' && { chromiumSandbox: process.env.QA_CHROMIUM_NO_SANDBOX !== '1' }),
  });
  for (const [name, settings] of Object.entries(cases)) {
    if (only && !name.includes(only)) continue;
    const { flashes, paints, recording, report, events, picture } = await runCase(browser, base, media, settings);
    const settled = recording.startMs + 5_000;
    const ended = recording.startMs + recording.text.length * 1000 / recording.sampleRate - 500;
    const tone = toneReport(recording, HUM_HZ, settled, ended);
    const beeps = onsets(recording, BEEP_HZ).filter(at => at > settled);
    const off = offsets(flashes, beeps);
    const shown = paints.filter(at => at > settled);
    const fps = (shown.length - 1) * 1000 / (shown.at(-1) - shown[0]);
    const longestStill = Math.max(...shown.slice(1).map((at, i) => at - shown[i]));
    console.log(`${name}: beeps ${beeps.length}, picture minus sound ${off.map(Math.round).join(' ')} ms, ` +
      `hum ${tone.level.toFixed(3)}, gaps ${tone.gapMs.toFixed(0)} ms in ${tone.checkedMs.toFixed(0)}, ` +
      `${fps.toFixed(1)} fps, longest still ${longestStill.toFixed(0)} ms, ` +
      `breaks ${report.underrun_count}, page's own offset ${report.av_skew_ms} ms, by positions ${picture.lateMs} ms, ` +
      `output latency ${recording.latencyMs.toFixed(0)} ms`);
    console.log(`  ${JSON.stringify(events)}`);
    try {
      assert.ok(beeps.length >= 4, 'too few beeps were heard');
      assert.ok(off.every(ms => Math.abs(ms) <= 80), 'sound and picture are more than 80 ms apart');
      assert.ok(tone.gapMs <= 20, 'the sound has gaps');
      assert.ok(tone.level > 0.07 && tone.level < 0.13, 'the sound has the wrong level');
      assert.ok(fps > FPS * 0.9 && longestStill < 200, 'the picture is not smooth');
      console.log(`PASS ${engine}: ${name}`);
    } catch (error) {
      failed = true;
      console.error(`FAIL ${engine}: ${name}: ${error.message}`);
    }
  }
} finally {
  await browser?.close();
  vite.kill();
  fs.rmSync(work, { recursive: true, force: true });
}
if (failed) process.exitCode = 1;
