import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import fs from 'node:fs';
import { request } from 'node:http';
import { createSocket } from 'node:dgram';
import { randomBytes } from 'node:crypto';
import { createServer } from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { promisify } from 'node:util';
import { chromium, firefox } from 'playwright-core';
import { toneReport } from './sound-analysis.mjs';
import { recordSound } from './sound-tap.mjs';

const repo = path.resolve(import.meta.dirname, '../..');
const checkout = path.resolve(process.env.QA_CHECKOUT ?? repo);
const engine = process.env.QA_BROWSER ?? 'chromium';
const syntheticProfile = process.env.QA_SYNTHETIC_PROFILE ?? 'compact';
assert.ok(['standard', 'compact'].includes(syntheticProfile), 'QA_SYNTHETIC_PROFILE must be standard or compact');
assert.ok(['chromium', 'firefox'].includes(engine), 'QA_BROWSER must be chromium or firefox');
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'moq-qa-'));
const artifacts = fs.mkdtempSync(path.join(path.resolve(process.env.QA_ARTIFACT_ROOT ?? os.tmpdir()), 'moq-evidence-'));
const groups = [];
const ports = new Set();
const results = [];
const consoles = [];
const writes = [];
const appId = 'holochain_moq';
const abort = new AbortController();
// The app looks for a microphone here and then runs `arecord`, which the runner replaces by a tone.
const hasMicrophone = fs.existsSync('/dev/snd') &&
  fs.readdirSync('/dev/snd').some(name => /^pcmC\d+D\d+c$/.test(name));

function sanitize(value) {
  return String(value)
    .replace(/\x1b\[[0-9;]*m/g, '')
    .replace(/(?<=\?k=)[\w-]+/g, '[redacted]')
    .replace(/\b[0-9a-f]{64}\b/gi, '[redacted]')
    .replace(/uhCAk[\w-]+/g, '[qa-agent]')
    .replaceAll(os.homedir(), '~')
    .replaceAll(checkout, '[checkout]')
    .replaceAll(work, '[sandbox]');
}

function writeEvidence(name, value) {
  fs.writeFileSync(path.join(artifacts, name), sanitize(value), { mode: 0o600 });
}

function start(name, executable, args, options = {}) {
  const { stdin, env, cwd = work } = options;
  // A detached POSIX group includes hc's own conductor/keystore descendants.
  const child = spawn(executable, args, { cwd, env, detached: true, stdio: ['pipe', 'pipe', 'pipe'] });
  const service = { child, log: '', done: false };
  groups.push(service);
  for (const stream of [child.stdout, child.stderr]) {
    stream.on('data', chunk => {
      // Limit retained diagnostics even when a tool emits repeated errors.
      service.log = (service.log + chunk).slice(-512_000);
    });
  }
  child.stdin.on('error', () => {});
  child.stdin.end(stdin);
  const closed = new Promise(resolve => {
    child.on('error', error => { service.log += error.message; });
    child.on('close', (code, signal) => {
      service.done = true;
      service.code = code;
      service.signal = signal;
      resolve();
    });
  });
  writes.push(() => writeEvidence(`${name}.log`, service.log));
  return { service, closed };
}

function signalGroups(signal) {
  for (const { child } of groups) {
    if (!child.pid) continue;
    try {
      process.kill(-child.pid, signal);
    } catch (error) {
      if (error.code !== 'ESRCH') throw error;
    }
  }
}

for (const signal of ['SIGINT', 'SIGTERM']) {
  process.once(signal, () => {
    abort.abort(new Error(signal));
    signalGroups('SIGTERM');
  });
}

async function command(name, exe, args, options) {
  const { service, closed } = start(name, exe, args, options);
  const timer = setTimeout(() => signalGroups('SIGTERM'), 120_000);
  try {
    await closed;
    assert.equal(service.code, 0, `${name} failed (${service.code ?? service.signal})`);
  } finally {
    clearTimeout(timer);
  }
}

async function until(description, probe, timeout = 45_000) {
  const deadline = Date.now() + timeout;
  do {
    abort.signal.throwIfAborted();
    try {
      const result = await probe();
      if (result) return result;
    } catch (error) {
      if (error.name !== 'TimeoutError') throw error;
    }
    await sleep(300, undefined, { signal: abort.signal });
  } while (Date.now() < deadline);
  throw new Error(`Timed out waiting for ${description}`);
}

async function port() {
  while (true) {
    const server = createServer();
    const value = await new Promise((resolve, reject) => {
      server.once('error', reject);
      server.listen(0, '127.0.0.1', () => resolve(server.address().port));
    });
    await new Promise(resolve => server.close(resolve));
    if (!ports.has(value)) {
      ports.add(value);
      return value;
    }
  }
}

const local = port => `http://127.0.0.1:${port}`;

async function api(base, route, { method = 'GET', body, token } = {}) {
  const response = await fetch(base + '/api' + route, {
    method,
    headers: {
      ...(token && { Authorization: `Bearer ${token}` }),
      ...(body && { 'Content-Type': 'application/json' }),
    },
    body: body && JSON.stringify(body),
    // A detached Share operation can wait for Holochain's network deadline.
    // Keep read probes short while allowing that operation to report its result.
    signal: AbortSignal.any([abort.signal, AbortSignal.timeout(method === 'GET' ? 12_000 : 75_000)]),
  });
  const json = await response.json().catch(() => null);
  return { status: response.status, json };
}

// CI logs are public: print only event names, times and fixed outcome names from the
// app's recorder. Free-form details are dropped, except a bare retry counter.
async function printWatchEvents(name, base) {
  try {
    const { status, json } = await api(base, '/diagnostics');
    const watch = json?.recent?.find(op => op.kind === 'watch');
    if (!watch) {
      console.error(`  ${name}: no watch recorded (diagnostics HTTP ${status})`);
      return;
    }
    console.error(sanitize(`  ${name}: watch at ${watch.phase} for ${watch.phase_age_ms} ms, ` +
      `outcome ${watch.terminal ?? 'none yet'}, failure ${watch.failure_kind ?? 'none'}`));
    for (const event of watch.events) {
      const attempt = /^attempt \d+$/.test(event.detail ?? '') ? ` (${event.detail})` : '';
      console.error(sanitize(`    ${event.at_ms} ms ${event.name}${attempt}`));
    }
  } catch (error) {
    // Never replace the timeout being explained.
    console.error(`  ${name}: watch events unavailable (${error.name})`);
  }
}

// `until` for a viewer's video: a timeout also prints what each viewer's watch did.
async function untilVideo(description, viewers, probe, timeout) {
  try {
    return await until(description, probe, timeout);
  } catch (error) {
    if (error.message.startsWith('Timed out waiting for ')) {
      console.error(`${error.message}; watch events:`);
      for (const [name, base] of Object.entries(viewers)) await printWatchEvents(name, base);
    }
    throw error;
  }
}

async function expectStatus(base, route, status, options) {
  const result = await api(base, route, options);
  assert.equal(result.status, status, `${options?.method ?? 'GET'} ${route.split('/').slice(0, 2).join('/')}`);
  return result.json;
}

async function check(name, run) {
  try {
    await run();
    results.push({ check: name, result: 'PASS' });
    console.log(`PASS ${name}`);
    return true;
  } catch (error) {
    results.push({ check: name, result: 'FAIL', detail: sanitize(error.message) });
    console.error(`FAIL ${name} — ${sanitize(error.message)}`);
    return false;
  } finally {
    writeEvidence('results.json', JSON.stringify(results, null, 2));
    writeEvidence('browser-console.json', JSON.stringify(consoles, null, 2));
    for (const write of writes) write();
  }
}

async function mediaPort() {
  const socket = createSocket('udp4');
  const selected = await new Promise((resolve, reject) => {
    socket.once('error', reject);
    socket.bind(0, '127.0.0.1', () => resolve(socket.address().port));
  });
  await new Promise(resolve => socket.close(resolve));
  return selected;
}

async function startApp(name, admin, extra = []) {
  const { service } = start(name, process.env.QA_APP_WEB ?? path.join(repo, 'target/debug/holochain-moq-app-web'),
    ['--admin', `127.0.0.1:${admin}`, '--app-id', appId, '--port', '0', ...extra],
    { env: { ...process.env, PATH: `${path.join(work, 'bin')}:${process.env.PATH}`,
      RUST_LOG: 'info,quinn=warn', NO_COLOR: '1' } });
  return until(`${name} to bind`, () => {
    assert.ok(!service.done, `${name} exited before listening`);
    return service.log.match(/listening on (http:\/\/127\.0\.0\.1:\d+)/)?.[1];
  });
}

function openVideo(base, token) {
  const protocols = token ? ['moq-watch.v1', `moq-watch-token.${token}`] : ['moq-watch.v1'];
  const ws = new WebSocket(base.replace('http:', 'ws:') + '/api/watch/video', protocols);
  ws.binaryType = 'arraybuffer';
  const state = { opened: false, closed: false, frames: 0, keys: 0 };
  ws.onopen = () => { state.opened = ws.protocol === 'moq-watch.v1'; };
  ws.onclose = () => { state.closed = true; };
  ws.onmessage = ({ data }) => {
    const frame = new Uint8Array(data);
    if (frame.length > 14 && frame[0] === 1) {
      state.frames++;
      if (frame[1] & 1) state.keys++;
    }
  };
  sockets.push(ws);
  return state;
}

function videoUpgradeStatus(base, token) {
  return new Promise((resolve, reject) => {
    const req = request(base + '/api/watch/video', {
      signal: AbortSignal.any([abort.signal, AbortSignal.timeout(5000)]),
      headers: {
        Connection: 'Upgrade',
        Upgrade: 'websocket',
        'Sec-WebSocket-Version': '13',
        'Sec-WebSocket-Key': randomBytes(16).toString('base64'),
        'Sec-WebSocket-Protocol': token ? `moq-watch.v1, moq-watch-token.${token}` : 'moq-watch.v1',
      },
    }, response => {
      response.resume();
      resolve(response.statusCode);
    });
    req.on('upgrade', (response, socket) => {
      socket.destroy();
      resolve(response.statusCode);
    });
    req.on('error', reject);
    req.end();
  });
}

const sockets = [];
let browser;

async function main() {
  // Never a real microphone: the publisher's recorder is a constant tone.
  fs.mkdirSync(path.join(work, 'bin'));
  fs.symlinkSync(path.join(repo, 'scripts/live-qa/arecord-tone.mjs'), path.join(work, 'bin/arecord'));
  const { service: bootstrapService } = start('bootstrap', 'kitsune2-bootstrap-srv',
    ['--listen', '127.0.0.1:0', '--quic-bind-addr', '127.0.0.1:0']);
  const bootstrap = await until('local bootstrap', () => {
    assert.ok(!bootstrapService.done, 'bootstrap exited');
    const ready = bootstrapService.log.match(/#listening#127\.0\.0\.1:(\d+)#/);
    return ready && local(ready[1]);
  });
  const combine = path.join(repo, 'dnas/moq_social/workdir');
  const manifest = fs.readFileSync(path.join(combine, 'happ-combined.yaml'), 'utf8')
    .replaceAll(/path: (\S+\.dna)/g, (_, file) => `path: ${JSON.stringify(path.resolve(combine, file))}`);
  fs.writeFileSync(path.join(work, 'happ.yaml'), manifest);
  await command('pack', 'hc', ['app', 'pack', work]);
  const passphrase = 'disposable-qa\n';
  await command('generate', 'hc', ['sandbox', '--piped', 'generate', path.join(work, appId + '.happ'),
    '-a', appId, '-n', '2', '--root', work, '--in-process-lair',
    'network', '--bootstrap', bootstrap, 'quic', bootstrap], { stdin: passphrase });
  // A follow written before peer discovery may need a later gossip round.
  // Give these two disposable sandboxes several rounds within the existing
  // discovery deadlines. Preserve hc 0.7's irohTransport and other settings.
  const configs = fs.readdirSync(work, { recursive: true })
    .filter(file => path.basename(file) === 'conductor-config.yaml');
  assert.equal(configs.length, 2, 'expected two generated conductor configs');
  for (const file of configs) {
    const config = path.join(work, file);
    const yaml = fs.readFileSync(config, 'utf8');
    assert.match(yaml, /^  advanced:$/m, 'unexpected hc network configuration');
    assert.doesNotMatch(yaml, /^    (?:coreBootstrap|k2Gossip):/m, 'hc already configured bootstrap or gossip');
    fs.writeFileSync(config, yaml.replace(/^  advanced:$/m, `  advanced:
    coreBootstrap:
      backoffMinMs: 500
      backoffMaxMs: 2000
    k2Gossip:
      initiateIntervalMs: 3000
      initiateJitterMs: 500
      minInitiateIntervalMs: 2000`));
  }
  const { service: conductors } = start('conductors', 'hc',
    ['sandbox', '--piped', 'run', '--all', '-p=0,0'], { stdin: passphrase });
  const admins = await until('two conductor admin ports', () => {
    assert.ok(!conductors.done, 'conductors exited');
    const matches = [...conductors.log.matchAll(/Conductor launched #!([01]) \{"admin_port":(\d+)/g)];
    if (matches.length === 2) return matches.sort((a, b) => a[1].localeCompare(b[1])).map(m => Number(m[2]));
  });
  // Keep one isolated publisher endpoint across broadcasts. The directory may
  // return an earlier advertisement for the same publisher while gossip settles.
  const publisher = await startApp('publisher', admins[0], [
    '--media-port', String(await mediaPort()), '--synthetic-profile', syntheticProfile,
  ]);
  writeEvidence('synthetic-profile.txt', `${syntheticProfile}
`);
  const viewer = await startApp('viewer', admins[1]);
  const second = await startApp('second-viewer', admins[1], ['--social-role', 'qa_missing_role']);
  const alice = (await expectStatus(publisher, '/state', 200)).agent;
  const bob = (await expectStatus(viewer, '/state', 200)).agent;
  assert.ok(alice && bob && alice !== bob, 'publisher and viewer must have distinct conductor agents');

  await check('social service unavailable (503), directory still ready', async () => {
    await expectStatus(second, `/social/profiles/${alice}`, 503);
    assert.equal((await expectStatus(second, '/state', 200)).state, 'ready');
    assert.ok(Array.isArray(await expectStatus(second, '/sessions', 200)));
  });
  async function verifyFollow() {
    await expectStatus(viewer, `/social/follow/${alice}`, 204, { method: 'POST' });
    // Preserve enough bounded evidence to distinguish a missing local follow
    // from DHT propagation that has not reached the publisher conductor. The
    // assertion remains strict: a successful POST is not proof of a verified
    // cross-conductor relationship.
    const evidence = {
      publisher: { responses: {}, verified: 0, absent: 0, timeouts: 0 },
      viewer: { responses: {}, following: 0, absent: 0, timeouts: 0 },
    };
    const sample = async (base, side, route, predicate, presentKey, absentKey) => {
      try {
        const result = await api(base, route);
        evidence[side].responses[result.status] = (evidence[side].responses[result.status] ?? 0) + 1;
        if (result.status !== 200 || !Array.isArray(result.json?.[presentKey])) return false;
        const present = result.json[presentKey].includes(side === 'publisher' ? bob : alice);
        const observation = present
          ? (presentKey === 'followers' ? 'verified' : 'following')
          : absentKey;
        evidence[side][observation]++;
        return predicate(result, present);
      } catch (error) {
        if (error.name !== 'TimeoutError') throw error;
        evidence[side].timeouts++;
        return false;
      }
    };
    try {
      await until('verified follower', async () => {
        const publisherHasViewer = await sample(
          publisher, 'publisher', `/social/follows/${alice}`,
          (_result, present) => present, 'followers', 'absent');
        // Read the viewer's local outgoing link only when the publisher has not
        // verified it yet; this keeps the additional QA DHT traffic bounded.
        if (publisherHasViewer) return true;
        await sample(viewer, 'viewer', `/social/follows/${bob}`,
          () => false, 'following', 'absent');
        return false;
      }, 75_000);
    } catch (error) {
      if (!/^Timed out waiting for verified follower$/.test(error.message)) throw error;
      assert.fail(`cross-conductor follow was not verified: ${JSON.stringify(evidence)}`);
    }
  }

  async function share(access, title, allowed_agents = [], sound = 'none') {
    const grant = await expectStatus(publisher, '/share', 200, {
      method: 'POST', body: { source: 'synthetic', access, title, allowed_agents, sound },
    });
    assert.ok(grant.share?.session_id, 'share must have a session ID');
    return grant.share.session_id;
  }
  async function discover(base, id, present = true) {
    const description = present ? 'session discovery' : 'session removal';
    const samples = { withSession: 0, withoutSession: 0, requestTimeouts: 0, otherResponses: {} };
    try {
      return await until(description, async () => {
        let result;
        try {
          result = await api(base, '/sessions');
        } catch (error) {
          if (error.name === 'TimeoutError') samples.requestTimeouts++;
          throw error;
        }
        if (result.status !== 200 || !Array.isArray(result.json)) {
          samples.otherResponses[result.status] = (samples.otherResponses[result.status] ?? 0) + 1;
          return false;
        }
        const visible = result.json.some(s => s.session_id === id);
        samples[visible ? 'withSession' : 'withoutSession']++;
        return visible === present;
      }, 75_000);
    } catch (error) {
      throw new Error(`${description}: ${error.message}; read outcomes ${JSON.stringify(samples)}`, { cause: error });
    }
  }
  async function watch(base, session_id) {
    const result = await expectStatus(base, '/watch', 200, { method: 'POST', body: { session_id } });
    assert.ok(result.watch?.watch_id && /^[0-9a-f]{64}$/.test(result.watch_token), 'watch grant missing');
    return { id: result.watch.watch_id, token: result.watch_token };
  }
  const stop = (base, grant, status = 200, token = grant.token) =>
    expectStatus(base, `/watch/${grant.id}/stop`, status, { method: 'POST', token });
  async function stopShare(id) {
    const result = await expectStatus(publisher, '/share/stop', 200, { method: 'POST' });
    assert.equal(result.state, 'ready');
    assert.equal(result.last_error, null);
    await discover(viewer, id, false);
  }

  // A listening app does not imply that both DNA peer stores have converged.
  // Wait for both live agents' addresses on both conductors before the first
  // write. Only compare the records in memory, keeping peer data out of CI logs.
  const listAgents = async port => {
    const { stdout } = await promisify(execFile)('hc',
      ['client', 'call', '--port', String(port), 'list-agents'],
      { cwd: work, timeout: 5000, signal: abort.signal });
    return JSON.parse(stdout.replace(/^Initialising log output formatting with option Log\r?\n/, ''));
  };
  await check('mutual peer discovery on both DNAs', () => until('both peer stores', async () => {
    const peers = await Promise.all(admins.map(listAgents));
    return [alice, bob].every((agent, index) => {
      const own = peers[index].filter(record => record.agent_pub_key === agent && record.url);
      return new Set(own.map(record => record.dna_hash)).size === 2 &&
        own.every(local => peers[1 - index].some(remote =>
          remote.dna_hash === local.dna_hash && remote.url === local.url));
    });
  }));

  // Exercise both conductors on the social DNA before starting public media QA.
  // The separate directory DNA still has its own discovery assertion and deadline.
  const displayName = 'Alice Live QA';
  let profileAction;
  await check('publisher local profile write', async () => {
    const profile = await expectStatus(publisher, '/social/profile', 200, {
      method: 'POST', body: { display_name: displayName, bio: 'Synthetic two-conductor QA', avatar_url: null },
    });
    assert.ok(profile?.agent === alice && profile?.display_name === displayName && profile?.action_hash,
      'publisher did not return the authored profile');
    profileAction = profile.action_hash;
  });
  await check('cross-conductor profile discovery', async () => {
    assert.ok(profileAction, 'publisher profile write did not return an action');
    const samples = { missing: 0, nonmatching: 0, requestTimeouts: 0, otherResponses: {} };
    try {
      await until('published profile on the viewer conductor', async () => {
        let result;
        try {
          result = await api(viewer, `/social/profiles/${alice}`);
        } catch (error) {
          if (error.name !== 'TimeoutError') throw error;
          samples.requestTimeouts++;
          return false;
        }
        if (result.status !== 200) {
          samples.otherResponses[result.status] = (samples.otherResponses[result.status] ?? 0) + 1;
          return false;
        }
        if (!result.json) {
          samples.missing++;
          return false;
        }
        const profile = result.json;
        const matches = profile.agent === alice && profile.action_hash === profileAction && profile.display_name === displayName;
        if (!matches) samples.nonmatching++;
        return matches;
      }, 75_000);
    } finally {
      writeEvidence('profile-discovery.json', JSON.stringify(samples, null, 2));
    }
  });

  // Match the social DNA E2E ordering. First establish that the viewer can
  // read the publisher's exact profile action, then verify the reverse path.
  await check('cross-conductor verified follow', verifyFollow);

  const title = 'Live QA Public AV1';
  const publicId = await share('public', title);
  const subscribersCheck = 'public admission and independent simultaneous subscribers';
  const ownershipCheck = 'watch token ownership and isolation';
  async function verifyPublicSubscribers() {
    const firstGrant = await watch(viewer, publicId);
    let secondGrant;
    try {
      secondGrant = await watch(second, publicId);
      const firstVideo = openVideo(viewer, firstGrant.token);
      const secondVideo = openVideo(second, secondGrant.token);
      await untilVideo('both subscribers receive AV1 keyframes and media', { viewer, 'second-viewer': second }, () =>
        [firstVideo, secondVideo].every(s => s.opened && s.frames >= 3 && s.keys > 0));
      await check(ownershipCheck, async () => {
        assert.ok(firstGrant.token !== secondGrant.token, 'independent watches must have distinct credentials');
        assert.ok(!Object.hasOwn(await expectStatus(viewer, '/state', 200), 'watch_token'));
        await stop(viewer, firstGrant, 401, '');
        await stop(viewer, firstGrant, 403, secondGrant.token);
        assert.equal(await videoUpgradeStatus(viewer), 401);
        assert.equal(await videoUpgradeStatus(viewer, secondGrant.token), 403);
        await stop(viewer, firstGrant);
        const before = secondVideo.frames;
        await untilVideo('second subscriber remains live after first stops', { 'second-viewer': second }, () => secondVideo.frames > before + 2);
      });
    } finally {
      await stop(viewer, firstGrant);
      if (secondGrant) await stop(second, secondGrant);
    }
  }
  const discovered = await check('cross-conductor session discovery', () => discover(viewer, publicId));
  if (discovered) {
    await check(subscribersCheck, verifyPublicSubscribers);
  } else {
    results.push({ check: subscribersCheck, result: 'SKIP', detail: 'Public session discovery failed' });
  }
  if (!results.some(result => result.check === ownershipCheck)) {
    results.push({ check: ownershipCheck, result: 'SKIP', detail: 'Public subscribers did not reach live media' });
  }

  const vitePort = await port();
  const ui = local(vitePort);
  const frontend = path.join(checkout, 'frontend');
  const { service: vite } = start('vite', process.execPath, [path.join(frontend, 'node_modules/vite/bin/vite.js'),
    '--host', '127.0.0.1', '--port', String(vitePort), '--strictPort', '--bypass-lock'], {
    cwd: frontend, env: { ...process.env, VITE_API_TARGET: viewer, DISABLE_HMR: 'true' },
  });
  await check(`${engine} browser launch`, async () => {
    await until('Vite', () => {
      assert.ok(!vite.done, 'Vite exited before listening (see vite.log)');
      return fetch(ui, { signal: AbortSignal.timeout(1500) }).then(r => r.ok, () => false);
    });
    browser = await ({ chromium, firefox })[engine].launch({
      executablePath: process.env.QA_BROWSER_BIN || undefined,
      ...(engine === 'chromium' && { chromiumSandbox: process.env.QA_CHROMIUM_NO_SANDBOX !== '1' }),
      timeout: 20_000,
    });
    console.log(`Browser ${engine} ${browser.version()}`);
    writeEvidence('browser-version.txt', `${engine} ${browser.version()}\n`);
  });

  if (browser) {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const exceptions = [];
    let phase = 'browse';
    context.on('page', page => {
      page.on('console', message => {
        if (message.type() === 'error') consoles.push({ phase, type: 'console', text: sanitize(message.text()), url: sanitize(message.location().url) });
      });
      page.on('pageerror', error => {
        exceptions.push(error);
        consoles.push({ phase, type: 'pageerror', text: sanitize(error.message) });
      });
    });
    // Observe real paints and count only draws from a decoded VideoFrame.
    await context.addInitScript(() => {
      const original = CanvasRenderingContext2D.prototype.drawImage;
      window.qaVideoPaints = 0;
      CanvasRenderingContext2D.prototype.drawImage = function (source, ...args) {
        original.call(this, source, ...args);
        if (typeof VideoFrame !== 'undefined' && source instanceof VideoFrame && this.canvas.isConnected) {
          window.qaVideoPaints++;
        }
      };
    });
    const page = await context.newPage();
    await page.addInitScript(() => {
      const OriginalWebSocket = window.WebSocket;
      window.qaVideoSockets = 0;
      window.qaVideoSocketStats = [];
      window.WebSocket = class extends OriginalWebSocket {
        constructor(url, protocols) {
          super(url, protocols);
          if (new URL(url).pathname === '/api/watch/video') {
            window.qaVideoSockets++;
            const counters = { opened: false, protocol: null, media: 0, firstMediaKeyframe: null, keyframes: 0, closeCode: null };
            window.qaVideoSocketStats.push(counters);
            this.addEventListener('open', () => {
              counters.opened = true;
              counters.protocol = this.protocol;
            });
            this.addEventListener('message', ({ data }) => {
              if (!(data instanceof ArrayBuffer) || data.byteLength <= 14) return;
              const bytes = new Uint8Array(data);
              if (bytes[0] !== 1) return;
              const keyframe = Boolean(bytes[1] & 1);
              counters.firstMediaKeyframe ??= keyframe;
              counters.media++;
              if (keyframe) counters.keyframes++;
            });
            this.addEventListener('close', ({ code }) => { counters.closeCode = code; });
            window.qaInterruptVideo = () => {
              const previous = window.qaVideoPaints;
              this.close(4000, 'QA interruption');
              return previous;
            };
          }
        }
      };
    });
    const browse = async () => {
      await page.getByText(title, { exact: true }).first().waitFor({ timeout: 20_000 });
    };
    const clickWatch = async () => {
      await page.getByRole('button', { name: /^(watch( live)?|watch Live QA Public AV1 by .+)$/i }).last().click({ timeout: 20_000 });
    };
    const paints = () => page.evaluate(() => window.qaVideoPaints);
    const decode = () => untilVideo('decoded AV1 frames painted to the canvas', { viewer }, async () => (await paints()) >= 3, 20_000);
    const playback = await check('browser real Browse and AV1 canvas playback', async () => {
      await page.goto(ui + '/?backend=real');
      const support = await page.evaluate(async () => ({
        video: typeof VideoDecoder === 'function',
        av1: typeof VideoDecoder === 'function' &&
          (await VideoDecoder.isConfigSupported({ codec: 'av01.0.08M.08' })).supported,
        audio: typeof AudioDecoder === 'function',
      }));
      writeEvidence('browser-capabilities.json', JSON.stringify(support, null, 2));
      assert.ok(support.av1, 'browser lacks the AV1 WebCodecs preset');
      await browse();
      await clickWatch();
      await decode();
      const resolution = await page.locator('canvas').evaluateAll(canvases =>
        canvases.map(canvas => [canvas.width, canvas.height]));
      const expected = syntheticProfile === 'compact' ? [320, 180] : [1280, 720];
      assert.ok(resolution.some(([width, height]) => width === expected[0] && height === expected[1]),
        `decoded canvas does not match the ${syntheticProfile} profile`);
    });
    if (playback) {
      phase = 'interruption';
      await check('browser WebSocket interruption and automatic playback recovery', async () => {
        const before = await expectStatus(viewer, '/state', 200);
        assert.ok(before.watch?.watch_id, 'no backend watch to recover');
        const interruption = await page.evaluate(() => window.qaInterruptVideo && ({
          paints: window.qaInterruptVideo(),
          connections: window.qaVideoSockets,
        }));
        assert.ok(interruption, 'no live browser media socket to interrupt');
        try {
          await until('replacement video socket', async () =>
            (await page.evaluate(() => window.qaVideoSockets)) > interruption.connections, 12_000);
          await untilVideo('new decoded frames on the replacement socket', { viewer }, async () =>
            (await paints()) >= interruption.paints + 3, 15_000);
          const after = await expectStatus(viewer, '/state', 200);
          assert.equal(after.watch?.watch_id, before.watch.watch_id, 'recovery must reuse the original watch');
        } finally {
          writeEvidence('browser-video-recovery.json', JSON.stringify(await page.evaluate(() => ({
            connections: window.qaVideoSocketStats,
            paints: window.qaVideoPaints,
          })), null, 2));
        }
      });
      phase = 'refresh';
      await check('active browser refresh resumes the same watch and decodes fresh video', async () => {
        const before = await expectStatus(viewer, '/state', 200);
        assert.ok(before.watch?.watch_id, 'no backend watch to refresh');
        const started = performance.now();
        await page.reload({ waitUntil: 'domcontentloaded', timeout: 8_000 });
        assert.equal(new URL(page.url()).searchParams.get('backend'), 'real');
        await untilVideo('decoded AV1 frames after reload', { viewer }, async () => (await paints()) >= 3, 8_000);
        const after = await expectStatus(viewer, '/state', 200);
        assert.equal(after.watch?.watch_id, before.watch.watch_id, 'refresh must reuse the original watch');
        const connections = await page.evaluate(() => window.qaVideoSocketStats);
        assert.equal(connections.length, 1, 'the refreshed document opens one video socket');
        assert.equal(connections[0].protocol, 'moq-watch.v1');
        assert.equal(connections[0].firstMediaKeyframe, true);
        const elapsedMs = performance.now() - started;
        assert.ok(elapsedMs < 20_000, `refresh exceeded the recovery budget: ${elapsedMs} ms`);
        writeEvidence('browser-refresh.json', JSON.stringify({ connections, elapsedMs }, null, 2));
      });
      phase = 'tab isolation';
      await check('an independent browser tab cannot attach to the running watch', async () => {
        const watchId = (await expectStatus(viewer, '/state', 200)).watch?.watch_id;
        assert.ok(watchId, 'no watch to isolate');
        const other = await context.newPage();
        try {
          const sockets = [];
          other.on('websocket', socket => sockets.push(new URL(socket.url()).pathname));
          const [state] = await Promise.all([
            other.waitForResponse(response => new URL(response.url()).pathname === '/api/state', { timeout: 8_000 }),
            other.goto(page.url()),
          ]);
          assert.equal(state.status(), 200);
          assert.ok(!(await state.request().headerValue('authorization')), 'the other tab sent an attendance credential');
          const unowned = await state.json();
          assert.ok(unowned.watch?.watch_id === watchId, 'the other tab did not observe the running watch');
          assert.ok(!unowned.watch_owned && !Object.hasOwn(unowned, 'watch_token'), 'the other tab received ownership');
          await other.getByText(`Session ${publicId} · Idle`, { exact: true }).waitFor({ timeout: 8_000 });
          assert.equal(await other.getByRole('button', { name: 'Leave Stream' }).count(), 0);
          await page.bringToFront();
          const before = await paints();
          await untilVideo('the original tab still receives video', { viewer }, async () => (await paints()) >= before + 3, 8_000);
          assert.ok((await expectStatus(viewer, '/state', 200)).watch?.watch_id === watchId, 'the original watch was replaced');
          assert.equal(await other.evaluate(() => window.qaVideoPaints), 0);
          assert.ok(!sockets.some(url => url === '/api/watch/video' || url === '/api/watch/audio'),
            'a tab without the grant tried to attach to media');
        } finally {
          await other.close();
        }
      });
    }
    await check('browser console and uncaught errors', () => {
      assert.equal(consoles.length, 0, 'browser errors during live QA (see browser-console.json)');
      assert.equal(exceptions.length, 0, 'uncaught exception during browser QA');
    });
    await context.close();
  }
  for (const name of [
    'browser real Browse and AV1 canvas playback',
    'active browser refresh resumes the same watch and decodes fresh video',
    'an independent browser tab cannot attach to the running watch',
    'browser WebSocket interruption and automatic playback recovery',
    'browser console and uncaught errors',
  ]) {
    if (!results.some(result => result.check === name)) {
      results.push({ check: name, result: 'SKIP', detail: 'Browser launch, playback or refresh prerequisite failed' });
    }
  }

  await check('broadcast stops and disappears from viewer directory', () => stopShare(publicId));
  await until('viewer ready for invite-only tests', async () =>
    (await api(viewer, '/state')).json?.state === 'ready', 60_000);

  const soundCheck = 'browser plays the sound of a share, and both sides can mute it';
  async function verifySound() {
    const soundTitle = 'Live QA Sound';
    const id = await share('public', soundTitle, [], 'microphone');
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    await context.addInitScript(recordSound);
    const page = await context.newPage();
    const evidence = {};
    try {
      const exceptions = [];
      page.on('pageerror', error => exceptions.push(sanitize(error.message)));
      await discover(viewer, id);
      await page.goto(ui + '/?backend=real');
      await page.getByText(soundTitle, { exact: true }).first().waitFor({ timeout: 20_000 });
      await page.getByRole('button', { name: /^(watch( live)?|watch Live QA Sound by .+)$/i }).last().click({ timeout: 20_000 });
      const button = page.getByRole('button', { name: /^(un)?mute audio/i });
      const soundIs = (name, timeout = 20_000) =>
        page.getByRole('button', { name, exact: true }).waitFor({ timeout }).catch(async () => {
          throw new Error(`the page does not say "${name}", it says "${await button.getAttribute('aria-label').catch(() => null)}"`);
        });
      // What was heard in the next seconds, after a moment for what is already on its way.
      const listen = async (ms = 5_000) => {
        for (let attempt = 1; ; attempt++) {
          await sleep(1_500, undefined, { signal: abort.signal });
          const from = await page.evaluate(() => {
            window.qaSound.clear();
            return performance.now();
          });
          await sleep(ms, undefined, { signal: abort.signal });
          const { recording, picture, moved } = await page.evaluate(([from, to]) => ({
            recording: window.qaSound.take(),
            picture: window.qaSound.picture(from, to),
            moved: window.qaSound.events.some(({ at, what }) => what === 'wait before playing' && at > from - 500),
          }), [from, from + ms]);
          assert.ok(recording, 'the page has no audio output');
          // The page may pause the sound once, to let the picture catch up. That is not a fault.
          if (moved && attempt < 3) continue;
          return { from: Math.round(from), ...toneReport(recording, 440, from, from + ms), ...picture };
        }
      };
      const setMuted = muted => expectStatus(publisher, '/share/sound', 200, { method: 'POST', body: { session_id: id, muted } });
      const heard = ({ level, gapMs, checkedMs }, what) => {
        assert.ok(level > 0.15 && level < 0.35, `${what}: the tone has the wrong level: ${level.toFixed(3)}`);
        assert.ok(gapMs <= checkedMs * 0.05, `${what}: ${gapMs} of ${checkedMs} ms are missing`);
      };

      await until('the page to offer the sound', () => button.isEnabled(), 30_000);
      await button.click();
      await soundIs('Mute audio (Opus live)');
      evidence.playing = await listen();
      heard(evidence.playing, 'playing');

      await setMuted(true);
      evidence.sharerMuted = await listen(2_000);
      assert.ok(evidence.sharerMuted.level < 0.005, 'the sharer is muted but still heard');
      await setMuted(false);
      evidence.sharerUnmuted = await listen(2_000);
      heard(evidence.sharerUnmuted, 'after the sharer unmuted');

      await button.click();
      await soundIs('Unmute audio (Audio muted)');
      evidence.viewerMuted = await listen(2_000);
      assert.ok(evidence.viewerMuted.level < 0.005, 'the viewer muted the sound but still hears it');
      await button.click();
      await soundIs('Mute audio (Opus live)');
      evidence.viewerUnmuted = await listen(2_000);
      heard(evidence.viewerUnmuted, 'after the viewer unmuted');

      assert.ok(Math.abs(evidence.viewerUnmuted.lateMs ?? Infinity) <= 100,
        `the picture is ${evidence.viewerUnmuted.lateMs} ms later than the sound`);

      const state = await expectStatus(publisher, '/state', 200);
      assert.equal(state.share?.sound?.state, 'live');
      assert.deepEqual(exceptions, []);
      await page.getByRole('button', { name: 'Leave Stream' }).click();
    } finally {
      Object.assign(evidence, await page.evaluate(() => ({
        events: window.qaSound.events, lateMsBySecond: window.qaSound.history(),
        lastPictures: window.qaSound.lastPictures(),
      })).catch(() => null));
      writeEvidence('browser-sound.json', JSON.stringify(evidence, null, 2));
      const media = (await api(publisher, '/diagnostics').catch(() => null))?.json?.media?.publisher;
      evidence.encoder = media && { fps: media.output_fps, encodeMs: media.encode_avg_ms, waitMs: media.queue_wait_avg_ms };
      console.log(`Sound: ${JSON.stringify(evidence)}`);
      await context.close();
      await stopShare(id);
    }
  }
  if (browser && hasMicrophone) {
    await check(soundCheck, verifySound);
    await until('viewer ready after the sound test', async () =>
      (await api(viewer, '/state')).json?.state === 'ready', 60_000);
  } else {
    results.push({ check: soundCheck, result: process.env.QA_REQUIRE_SOUND === '1' ? 'FAIL' : 'SKIP',
      detail: browser ? 'No capture device in /dev/snd (see docs/LIVE-QA.md)' : 'Browser launch failed' });
  }

  await check('invite-only rejects unauthorised remote agent', async () => {
    const id = await share('allowed', 'Live QA Denied');
    try {
      await discover(viewer, id);
      const grant = await watch(viewer, id);
      const video = openVideo(viewer, grant.token);
      await until('admission attempt finishes', async () =>
        (await expectStatus(viewer, '/state', 200, { token: grant.token })).watch?.finished);
      const result = await stop(viewer, grant);
      assert.equal(result.last_error_kind, 'unauthorized');
      assert.equal(video.frames, 0, 'unauthorised viewer received media');
    } finally {
      await check('remove denied invite-only broadcast', () => stopShare(id));
    }
  });
  await check('invite-only admits explicitly authorised remote agent', async () => {
    const id = await share('allowed', 'Live QA Invited', [bob]);
    try {
      await discover(viewer, id);
      const grant = await watch(viewer, id);
      try {
        const video = openVideo(viewer, grant.token);
        await untilVideo('authorised viewer receives AV1 media', { viewer }, () => video.opened && video.frames >= 3 && video.keys > 0);
      } finally {
        await stop(viewer, grant);
      }
    } finally {
      await check('remove admitted invite-only broadcast', () => stopShare(id));
    }
  });
}

console.log(`Live QA evidence: ${artifacts}`);
try {
  await main();
} catch (error) {
  results.push({ check: 'runner', result: 'FAIL', detail: sanitize(error.message) });
  console.error(sanitize(error.stack ?? error));
} finally {
  for (const ws of sockets) ws.close();
  await browser?.close().catch(error => {
    results.push({ check: 'browser cleanup', result: 'FAIL', detail: sanitize(error.message) });
  });
  signalGroups('SIGTERM');
  await sleep(800);
  signalGroups('SIGKILL');
  for (const write of writes) write();
  writeEvidence('results.json', JSON.stringify(results, null, 2));
  writeEvidence('browser-console.json', JSON.stringify(consoles, null, 2));
  fs.rmSync(work, { recursive: true, force: true });
  if (results.some(entry => entry.result === 'FAIL')) process.exitCode = 1;
}
