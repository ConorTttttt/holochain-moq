// Linux benchmark. Run with a Vite server (DISABLE_HMR=true) and an FFmpeg AV1 IVF fixture.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import { chromium, firefox } from 'playwright-core';

const browserName = process.env.BROWSER ?? 'chromium';
const base = process.env.BROWSER_VIDEO_URL ?? 'http://127.0.0.1:3000';
const worker = process.argv.includes('--worker');
const test = process.argv.includes('--test');
const blocked = process.argv.includes('--blocked');
const audio = process.argv.includes('--audio');
const fixturePath = process.argv[2];
const fixture = readFileSync(fixturePath);
const packetFlags = execFileSync('ffprobe', ['-v', 'error', '-show_packets', '-select_streams', 'v:0',
  '-show_entries', 'packet=flags', '-of', 'csv=p=0', fixturePath], { encoding: 'utf8' }).trim().split(/\r?\n/);
const fps = fixture.readUInt32LE(16) / fixture.readUInt32LE(20);
assert.equal(fixture.toString('ascii', 0, 4), 'DKIF');
assert.equal(fixture.toString('ascii', 8, 12), 'AV01');
assert.ok(Number.isInteger(fps) && fps > 0, 'Use a positive integer frame rate');
const frames = [];
for (let offset = 32; offset < fixture.length;) {
  const length = fixture.readUInt32LE(offset);
  offset += 12;
  frames.push(fixture.subarray(offset, offset + length));
  offset += length;
}
assert.ok(frames.length >= fps * 2);
assert.equal(packetFlags.length, frames.length);
if (test && !blocked) assert.ok(frames.length >= 100, 'Lifecycle test requires at least 100 frames');

function packet(index, epoch = 1, time = index, key = packetFlags[index].includes('K')) {
  const chunk = frames[index];
  const data = Buffer.alloc(14 + chunk.length);
  data[0] = 1;
  data[1] = Number(key);
  data.writeUInt32BE(epoch, 2);
  data.writeBigUInt64BE(BigInt(Math.round(time * 1000 / fps)), 6);
  chunk.copy(data, 14);
  return data;
}

function epochPacket(epoch) {
  const data = Buffer.alloc(5);
  data[0] = 2;
  data.writeUInt32BE(epoch, 1);
  return data;
}

function audioConfig() {
  const data = Buffer.alloc(39);
  data[0] = 2;
  data.writeUInt32BE(1, 2);
  data.writeBigUInt64BE(1n, 6);
  data.writeUInt32BE(48_000, 14);
  data[18] = 1;
  data.writeUInt32BE(20_000, 19);
  return data;
}

function audioPacket(index) {
  const data = Buffer.alloc(38);
  data[0] = 1;
  data.writeUInt32BE(1, 2);
  data.writeBigUInt64BE(BigInt(index), 6);
  data[14] = 1;
  data.writeBigUInt64BE(BigInt(index * 960), 15);
  data.writeBigUInt64BE(BigInt(index * 20_000), 23);
  data.writeUInt32BE(960, 31);
  data.set([0xf8, 0xff, 0xfe], 35); // One 20 ms Opus silence packet.
  return data;
}

const linuxTicks = Number(execFileSync('getconf', ['CLK_TCK']));
function procStat(path) {
  const stat = readFileSync(path, 'utf8');
  const command = stat.slice(stat.indexOf('(') + 1, stat.lastIndexOf(')'));
  const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
  return { command, parent: Number(fields[1]), cpu: Number(fields[11]) + Number(fields[12]) };
}

function processSample(rootPid) {
  const processes = new Map();
  for (const pid of readdirSync('/proc').filter((entry) => /^\d+$/.test(entry)).map(Number)) {
    try { processes.set(pid, procStat(`/proc/${pid}/stat`)); } catch { /* Process exited. */ }
  }
  const tree = new Set([rootPid]);
  for (const pid of tree) {
    for (const [child, stat] of processes) if (stat.parent === pid) tree.add(child);
  }
  const main = new Map();
  let pssKiB = 0;
  let unreadable = 0;
  for (const pid of tree) {
    try {
      pssKiB += Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/smaps_rollup`, 'utf8'))[1]);
    } catch { unreadable++; }
    try {
      const stat = processes.get(pid);
      const cmdline = readFileSync(`/proc/${pid}/cmdline`, 'utf8');
      const isRenderer = browserName === 'firefox'
        ? /^(Web Content|Isolated Web Co)/.test(stat.command)
        : cmdline.includes('--type=renderer');
      if (isRenderer) main.set(pid, procStat(`/proc/${pid}/task/${pid}/stat`).cpu);
    } catch { /* Process exited. */ }
  }
  return { main, pssKiB, unreadable };
}

const type = browserName === 'firefox' ? firefox : chromium;
const server = await type.launchServer({
  executablePath: process.env.BROWSER_EXECUTABLE,
  args: browserName === 'chromium' ? ['--no-sandbox'] : [],
});
try {
  const browser = await type.connect(server.wsEndpoint());
  const page = await browser.newPage();
  await page.route('**/browser-video-harness', (route) => route.fulfill({
    contentType: 'text/html',
    body: '<!doctype html><title>Browser video benchmark</title><main><canvas></canvas></main>',
  }));
  const sockets = [];
  await page.routeWebSocket('**/video-fixture', (socket) => sockets.push(socket));
  const audioSockets = [];
  if (audio) await page.routeWebSocket('**/audio-fixture', (socket) => audioSockets.push(socket));
  await page.goto(`${base}/browser-video-harness`);
  await page.evaluate(async ({ worker, test, blocked, audio }) => {
    const { playWatchVideo } = await import('/src/api/watchVideo.ts');
    const { AvSynchronizer } = await import('/src/audio/avSync.ts');
    const sync = new AvSynchronizer();
    if (audio) {
      const { WatchAudioController } = await import('/src/audio/watchAudio.ts');
      window.audioController = new WatchAudioController({
        url: `ws://${location.host}/audio-fixture`,
        token: 'test-fixture',
        ownsWatch: () => true,
      });
      const unmute = document.createElement('button');
      unmute.textContent = 'Enable audio';
      unmute.onclick = () => void window.audioController.unmute();
      document.body.append(unmute);
    }
    const canvas = document.querySelector('canvas');
    if (blocked) canvas.transferControlToOffscreen = undefined;
    if (test) {
      const NativeWorker = window.Worker;
      window.Worker = class extends NativeWorker {
        constructor(...args) {
          super(...args);
          window.videoWorker = this;
        }
      };
    }
    const ctx = canvas.getContext('2d');
    const measurements = { presented: [], status: '', telemetry: null, decisions: [], capabilities: null, fallback: null };
    window.measurements = measurements;
    window.stopVideo = playWatchVideo({
      url: `ws://${location.host}/video-fixture`,
      token: 'test-fixture',
      ownsWatch: () => true,
      ...(worker && {
        experimentalWorker: {
          canvas,
          evaluateVideoFrame(timestampMs, epoch) {
            if (audio) return window.audioController.evaluateVideoFrame(timestampMs, epoch);
            if (!test) return { action: 'present', skewMs: null };
            const firstDecision = !measurements.decisions.some((d) => d.epoch === epoch && d.timestampMs === timestampMs);
            sync.configure({ epoch, hasAvAlignment: true, sampleRate: 48000,
              alignAudioStartSample: 0n, alignVideoTimestampMs: 0n });
            const offsetMs = timestampMs === 0 && firstDecision ? -60 : timestampMs === 1000 ? 70 : 0;
            sync.updateAudioClock({ active: true, clockSource: 'output_timestamp',
              audibleMediaUs: (timestampMs + offsetMs) * 1000 });
            const decision = sync.evaluateVideoFrame(timestampMs, epoch);
            measurements.decisions.push({ timestampMs, epoch, action: decision.action });
            return decision;
          },
          onFallback(reason) { measurements.fallback = reason; },
          onCapabilities(caps) { measurements.capabilities = caps; },
          onPresented(timestampMs, epoch, drawnAt) {
            measurements.presented.push({ timestampMs, epoch, drawnAt });
          },
        },
      }),
      drawFrame(frame) {
        if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
          canvas.width = frame.displayWidth;
          canvas.height = frame.displayHeight;
        }
        ctx.drawImage(frame, 0, 0, canvas.width, canvas.height);
        measurements.presented.push({ timestampMs: frame.timestamp / 1000, drawnAt: performance.timeOrigin + performance.now() });
      },
      setStatus(status) { measurements.status = status; },
      onTelemetry(report) { measurements.telemetry = report; },
    });
  }, { worker, test, blocked, audio });
  async function waitForSocket(list, index) {
    for (let i = 0; i < 100 && !list[index]; i++) await sleep(50);
    assert.ok(list[index], 'Playback did not connect');
    return list[index];
  }
  const socket = await waitForSocket(sockets, 0);

  async function waitForFrame(timestampMs, epoch) {
    await page.waitForFunction(({ timestampMs, epoch }) => window.measurements.presented.some(
      (frame) => frame.timestampMs === timestampMs && frame.epoch === epoch), { timestampMs, epoch }, { timeout: 5000 })
      .catch(async (error) => {
        throw new Error(`Waiting for frame ${timestampMs}, epoch ${epoch}: ${JSON.stringify(await page.evaluate(() => window.measurements))}`, { cause: error });
      });
  }

  if (audio) {
    assert.ok(worker, 'Audio smoke test requires --worker');
    await page.getByRole('button', { name: 'Enable audio' }).click();
    const sound = await waitForSocket(audioSockets, 0);
    sound.send(audioConfig());
    socket.send(epochPacket(1));
    const start = performance.now();
    let videoIndex = 0;
    for (let i = 0; i < 75; i++) {
      await sleep(Math.max(0, start + i * 20 - performance.now()));
      sound.send(audioPacket(i));
      if (videoIndex * 1000 / fps <= i * 20) socket.send(packet(videoIndex++));
    }
    const audioReport = await page.evaluate(() => window.audioController.getTelemetry());
    assert.ok(audioReport.packets_decoded >= 20, JSON.stringify(audioReport));
    assert.equal(audioReport.state, 'playing');
    assert.equal(audioReport.sync_mode, 'unaligned');
    assert.ok(await page.evaluate(() => window.measurements.presented.some((f) => f.epoch === 1 && f.timestampMs > 750)));
    await page.evaluate(() => {
      window.stopVideo();
      window.audioController.dispose();
    });
    console.log(JSON.stringify({ engine: browserName, audioWithWorker: 'pass', audioReport }));
  } else if (test && !blocked) {
    assert.ok(worker, 'Worker lifecycle tests require --worker');
    socket.send(epochPacket(1));
    socket.send(packet(0));
    await waitForFrame(0, 1);
    assert.deepEqual(await page.evaluate(() => window.measurements.decisions.slice(0, 2).map((d) => d.action)),
      ['hold', 'present']);
    assert.deepEqual(await page.locator('canvas').evaluateAll((canvases) => canvases.map((c) => c.hidden)), [false, true]);

    socket.send(packet(0, 1, fps, true));
    await page.waitForFunction(() => window.measurements.decisions.some((d) => d.action === 'drop_late'));
    socket.send(epochPacket(2));
    socket.send(packet(0, 1, fps * 2, true));
    socket.send(packet(1, 2, fps * 3, false));
    socket.send(packet(0, 2, fps * 4, true));
    await waitForFrame(4000, 2);

    // A burst must cause loss without growing the mailbox indefinitely. Recovery requires a key.
    for (let i = 1; i < 100; i++) socket.send(packet(i, 2, 120 + i, false));
    await page.waitForFunction(() => window.measurements.telemetry?.chunks_received >= 104);
    assert.ok(await page.evaluate(() => window.measurements.telemetry.frames_rendered < 100));
    socket.send(epochPacket(3));
    socket.send(packet(0, 3, fps * 9, true));
    await waitForFrame(9000, 3);

    socket.close({ code: 1011, reason: 'fixture reconnect' });
    const nextSocket = await waitForSocket(sockets, 1);
    nextSocket.send(epochPacket(4));
    nextSocket.send(packet(0, 4, fps * 10, true));
    await waitForFrame(10000, 4);
    const capabilities = await page.evaluate(() => window.measurements.capabilities);
    let webGpuAdapter = null;
    if (capabilities.webGpuExposed) {
      const [videoWorker] = page.workers();
      if (videoWorker) {
        webGpuAdapter = await videoWorker.evaluate(async () => {
          try {
            return await Promise.race([
              navigator.gpu.requestAdapter().then(Boolean),
              new Promise((resolve) => setTimeout(() => resolve(null), 1000)),
            ]);
          } catch {
            return false;
          }
        });
      }
    }

    await page.evaluate(() => window.videoWorker.dispatchEvent(new ErrorEvent('error', { cancelable: true })));
    nextSocket.send(packet(0, 4, fps * 11, true));
    await waitForFrame(11000, undefined);
    await page.evaluate(() => window.stopVideo());
    assert.deepEqual(await page.locator('canvas').evaluateAll((canvases) => canvases.map((c) => c.hidden)), [false]);
    assert.deepEqual(await page.evaluate(() => window.measurements.presented
      .filter(({ timestampMs }) => [1000, 2000, 3000].includes(timestampMs))), []);
    assert.equal(sockets.length, 2, 'Fallback reuses the current socket');
    console.log(JSON.stringify({ engine: browserName, lifecycle: 'pass', capabilities, webGpuAdapter }));
  } else if (test && blocked) {
    socket.send(epochPacket(1));
    socket.send(packet(0));
    await waitForFrame(0, undefined);
    assert.equal(await page.locator('canvas').count(), 1);
    assert.equal(await page.evaluate(() => window.measurements.status), 'Decoding live AV1');
    await page.evaluate(() => window.stopVideo());
    console.log(JSON.stringify({ engine: browserName, unavailableTransferFallback: 'pass' }));
  } else {
    // Let startup settle before the timed run. The first keyframe remains part of playback time.
    await sleep(500);
    const initial = processSample(server.process().pid);
    const samples = [initial];
    const sends = new Map();
    const start = performance.now();
    socket.send(epochPacket(1));
    for (let i = 0; i < frames.length; i++) {
      await sleep(Math.max(0, start + i * 1000 / fps - performance.now()));
      sends.set(Math.round(i * 1000 / fps), performance.timeOrigin + performance.now());
      socket.send(packet(i));
      if (i % fps === 0) samples.push(processSample(server.process().pid));
    }
    await sleep(Math.max(0, start + frames.length * 1000 / fps - performance.now()));
    const end = performance.now();
    const final = processSample(server.process().pid);
    samples.push(final);
    await sleep(500);
    const result = await page.evaluate(() => window.measurements);
    if (worker) assert.ok(result.capabilities && !result.fallback, JSON.stringify(result.fallback));
    assert.ok(result.presented.length > 0, JSON.stringify(result));
    const latency = result.presented.map(({ timestampMs, drawnAt }) => drawnAt - sends.get(timestampMs))
      .sort((a, b) => a - b);
    const cpuTicks = [...final.main].reduce((total, [pid, ticks]) =>
      total + ticks - (initial.main.get(pid) ?? ticks), 0);
    console.log(JSON.stringify({
      engine: browserName, version: browser.version(), mode: worker ? 'worker' : 'main', fps,
      sent: frames.length, rendered: result.presented.length, dropped: frames.length - result.presented.length,
      deliveredFps: result.presented.length / (frames.length / fps),
      fixtureSendToDrawMs: { p50: latency[Math.floor(latency.length * .50)], p95: latency[Math.floor(latency.length * .95)] },
      rendererMainCpuPercent: initial.main.size && final.main.size ? cpuTicks * 100_000 / linuxTicks / (end - start) : null,
      browserTreePssMiB: { initial: initial.pssKiB / 1024, peak: Math.max(...samples.map((s) => s.pssKiB)) / 1024,
        peakUnreadableProcesses: Math.max(...samples.map((s) => s.unreadable)) },
      capabilities: result.capabilities,
      fallback: result.fallback,
      telemetry: result.telemetry,
    }));
    await page.evaluate(() => window.stopVideo());
  }
} finally {
  await server.close();
}
