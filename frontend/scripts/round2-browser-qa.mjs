import assert from 'node:assert/strict';
import { execSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const REPO = process.env.MOQ_INTEGRATION_REPO || '/mnt/holochain/moq-ai-studio-integration';
const UI_REPO = path.resolve(import.meta.dirname, '../..');
const QA_DIR = fs.mkdtempSync('/tmp/moq-ui-round2-');
const SANDBOX = path.join(QA_DIR, 'conductors');
const CHROME_BIN = process.env.QA_BROWSER_BIN || '/home/sf/.cache/ms-playwright/chromium-1254/chrome-linux64/chrome';
const ARTIFACT_DIR = path.resolve(process.env.QA_ARTIFACT_DIR ?? path.join(UI_REPO, 'docs/round2'));
fs.mkdirSync(path.join(ARTIFACT_DIR, 'screenshots'), { recursive: true });
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || '/home/sf/.npm/_npx/e41f203b7505f1fb/node_modules/playwright/index.mjs');
const axePath = process.env.AXE_PATH || '/tmp/moq-ui-qa-tools/node_modules/axe-core/axe.min.js';

const children = [];
function track(child) {
  children.push(child);
  return child;
}

function cleanup() {
  for (const c of children) {
    try {
      if (c.pid) process.kill(-c.pid, 'SIGTERM');
    } catch {}
  }

}

process.on('exit', cleanup);
process.on('SIGINT', () => {
  cleanup();
  process.exit(1);
});

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitForHttp(url, timeoutMs = 30000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const r = await fetch(url);
      if (r.ok) return r;
    } catch {}
    await sleep(300);
  }
  throw new Error(`Timed out waiting for ${url}`);
}

async function apiJson(base, p, init = {}) {
  const r = await fetch(`${base}${p}`, {
    ...init,
    headers: {
      Accept: 'application/json',
      ...(init.body ? { 'Content-Type': 'application/json' } : {}),
      ...(init.headers || {}),
    },
  });
  const text = await r.text();
  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {}
  return { status: r.status, json, text };
}

async function main() {
  fs.mkdirSync(QA_DIR, { recursive: true });
  fs.mkdirSync(SANDBOX, { recursive: true });

  // 1. Pack combined hApp into /tmp/moq-r3-qa/holochain_moq.happ
  const happYaml = `---
manifest_version: "0"
name: holochain_moq
description: Combined QA hApp
roles:
  - name: moq_directory
    provisioning:
      strategy: create
      deferred: false
    dna:
      path: ${REPO}/dna/workdir/moq_directory.dna
      modifiers:
        network_seed: ${JSON.stringify(path.basename(QA_DIR))}
        properties: ~
      installed_hash: ~
      clone_limit: 0
  - name: moq_social
    provisioning:
      strategy: create
      deferred: false
    dna:
      path: ${REPO}/dnas/moq_social/workdir/moq_social.dna
      modifiers:
        network_seed: ${JSON.stringify(path.basename(QA_DIR))}
        properties: ~
      installed_hash: ~
      clone_limit: 0
`;
  fs.writeFileSync(path.join(QA_DIR, 'happ.yaml'), happYaml);
  execSync(`hc app pack ${QA_DIR}`, { stdio: 'inherit' });
  const happPath = path.join(QA_DIR, 'holochain_moq.happ');
  assert.ok(fs.existsSync(happPath), 'holochain_moq.happ packed');

  // 2. Isolated DNA network seed and two genuine agents on one disposable conductor.
  // Avoid external peer discovery so browser verification is reproducible without a public relay.
  execSync(
    `echo pass | hc sandbox --piped generate "${happPath}" -a holochain_moq -n 1 --root "${SANDBOX}" network mem`,
    { cwd: QA_DIR, stdio: 'pipe' }
  );

  const runLogPath = path.join(QA_DIR, 'conductors.log');
  const runLog = fs.openSync(runLogPath, 'w');
  const hcRun = track(
    spawn('hc', ['sandbox', '--piped', 'run', '--all', '-p', '4801'], {
      cwd: QA_DIR, detached: true,
      stdio: ['pipe', runLog, runLog],
    })
  );
  hcRun.stdin.write('pass\n');

  let adminA = null;
  let adminB = null;
  for (let i = 0; i < 90; i++) {
    const txt = fs.readFileSync(runLogPath, 'utf8').replace(/\x1b\[[0-9;]*m/g, '');
    const mA = txt.match(/Conductor launched #!0 \{"admin_port":(\d+)/);
    const mB = mA;
    if (mA && mB) {
      adminA = Number(mA[1]);
      adminB = Number(mB[1]);
      break;
    }
    await sleep(500);
  }
  assert.ok(adminA && adminB, `Conductors failed to start:\n${fs.readFileSync(runLogPath, 'utf8')}`);
  console.log(`Disposable conductor up: admin=${adminA}`);
  const { AdminWebsocket } = await import(process.env.HOLOCHAIN_CLIENT_MODULE || '/tmp/moq-ui-qa-tools/node_modules/@holochain/client/lib/index.js');
  const admin = await AdminWebsocket.connect({ url: new URL(`ws://127.0.0.1:${adminA}`), wsClientOptions: { origin: 'http://localhost' } });
  try {
    await admin.installApp({ source: { type: 'path', value: happPath }, installed_app_id: 'moq_ui_viewer' });
    await admin.enableApp({ installed_app_id: 'moq_ui_viewer' });
  } finally { await admin.client.close(); }


  // 3. Launch Publisher app-web (:4780), Viewer app-web (:4781), and Social-Unavailable app-web (:4782)
  const appBin = path.join(REPO, 'target/debug/holochain-moq-app-web');
  const startAppWeb = (adminPort, port, extraArgs = []) => {
    const log = fs.openSync(path.join(QA_DIR, `app-web-${port}.log`), 'w');
    return track(
      spawn(
        appBin,
        ['--admin', `127.0.0.1:${adminPort}`, '--app-id', port === 4780 ? 'holochain_moq' : 'moq_ui_viewer', '--port', String(port), '--media-port', '0', ...(process.env.QA_SYNTHETIC_PROFILE ? ['--synthetic-profile', process.env.QA_SYNTHETIC_PROFILE] : []), ...extraArgs],
        { detached: true, stdio: ['ignore', log, log] }
      )
    );
  };
  startAppWeb(adminA, 4780);
  await waitForHttp('http://127.0.0.1:4780/api/state');
  startAppWeb(adminB, 4781);
  await waitForHttp('http://127.0.0.1:4781/api/state');
  startAppWeb(adminB, 4782, ['--social-role', 'nonexistent_role']);
  await waitForHttp('http://127.0.0.1:4782/api/state');
  console.log('All 3 app-web instances ready');

  const pubBase = 'http://127.0.0.1:4780';
  const viewBase = 'http://127.0.0.1:4781';
  const noSocBase = 'http://127.0.0.1:4782';

  const pubState = (await apiJson(pubBase, '/api/state')).json;
  const viewState = (await apiJson(viewBase, '/api/state')).json;
  assert.ok(pubState.agent && viewState.agent && pubState.agent !== viewState.agent);
  console.log(`Publisher agent: ${pubState.agent}`);
  console.log(`Viewer agent:    ${viewState.agent}`);

  const api = async (base, url, init) => {
    const r = await apiJson(base, url, init);
    assert.ok(r.status >= 200 && r.status < 300, `${url}: ${r.status} ${r.text}`);
    return r.json;
  };
  const post = (body) => ({ method: 'POST', body: JSON.stringify(body) });
  const report = { checks: [], layouts: [], axe: [], errors: [] };
  const pass = name => { report.checks.push(name); console.log(`PASS: ${name}`); };
  const eventually = async (fn, message, timeout = 60000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) { if (await fn()) return; await sleep(300); }
    throw new Error(message);
  };
  for (const [port, target] of [[4280, 4780], [4281, 4781], [4282, 4782]]) {
    const log = fs.openSync(path.join(QA_DIR, `vite-${port}.log`), 'w');
    track(spawn(process.execPath, [path.join(UI_REPO, 'frontend/node_modules/vite/bin/vite.js'), '--port', String(port), '--host', '127.0.0.1', '--strictPort', '--bypass-lock'], {
      cwd: path.join(UI_REPO, 'frontend'), detached: true,
      env: { ...process.env, VITE_API_TARGET: `http://127.0.0.1:${target}`, DISABLE_HMR: 'true' }, stdio: ['ignore', log, log],
    }));
    await waitForHttp(`http://127.0.0.1:${port}/`);
  }
  const browser = await chromium.launch({ executablePath: CHROME_BIN, headless: true, args: ['--no-sandbox', '--disable-gpu'] });
  try {
    const context = await browser.newContext({ viewport: { width: 1440, height: 1000 }, reducedMotion: 'reduce' });
    const page = await context.newPage();
    page.setDefaultTimeout(12000);
    await page.addInitScript(() => {
      const draw = CanvasRenderingContext2D.prototype.drawImage;
      const Socket = window.WebSocket;
      window.qaWatch = { paints: 0, sockets: 0 };
      CanvasRenderingContext2D.prototype.drawImage = function (source, ...args) {
        draw.call(this, source, ...args);
        if (typeof VideoFrame !== 'undefined' && source instanceof VideoFrame && this.canvas.isConnected) {
          window.qaWatch.paints++;
        }
      };
      window.WebSocket = class extends Socket {
        constructor(url, protocols) {
          super(url, protocols);
          if (new URL(url).pathname === '/api/watch/video') {
            window.qaWatch.sockets++;
            window.qaWatch.interrupt = () => this.close(4000, 'QA interruption');
          }
        }
      };
    });
    globalThis.qaPage = page;
    page.on('pageerror', e => report.errors.push(e.message));
    let ownerAuth = null;
    page.on('request', r => { if (r.url().endsWith('/api/state') && r.headers().authorization) ownerAuth = r.headers().authorization; });
    const goto = async (route, port = 4281, mode = 'real') => {
      await page.goto(`http://127.0.0.1:${port}${route}${route.includes('?') ? '&' : '?'}backend=${mode}`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(350);
      if (mode === 'real' && port === 4281 && /^\/(categories|profile|studio)/.test(route)) {
        await page.getByRole('button', { name: 'Open REAL VIEWER BOB channel profile', exact: true }).waitFor({ timeout: 30000 });
      }
    };
    const capture = name => page.screenshot({ path: path.join(ARTIFACT_DIR, 'screenshots', `${name}.png`), fullPage: true, timeout: 10000 });
    const audit = async name => {
      if (!fs.existsSync(axePath)) return;
      await page.addScriptTag({ path: axePath });
      const result = await page.evaluate(async () => {
        const r = await window.axe.run(document, { runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa'] } });
        return { violations: r.violations.map(v => ({ id: v.id, impact: v.impact, description: v.description, nodes: v.nodes.map(n => ({ target: n.target, summary: n.failureSummary })) })), incomplete: r.incomplete.map(v => v.id), passes: r.passes.length };
      });
      report.axe.push({ name, ...result });
    };
    const verifyBackendErrors = async () => {
      await goto('/', 4282);
      await page.getByText(/Durable Social DNA unavailable:/).waitFor();
      assert.ok(!(await page.locator('body').innerText()).includes('SIMULATION ONLY ALICE'));
      pass('Missing social DNA is shown as unavailable without simulated relationships');
      // Stop only the viewer app-web process created above, then verify disconnection UI.
      const viewer = children.find(c => c.spawnargs?.includes('4781'));
      process.kill(-viewer.pid, 'SIGTERM');
      await goto('/');
      await page.getByTestId('real-backend-unavailable').waitFor({ timeout: 15000 });
      await capture('real-backend-disconnected');
      assert.ok(!(await page.locator('body').innerText()).includes('REAL VIEWER BOB'));
      pass('Backend disconnection clears real identity and shows actionable error state');
    };
    if (process.env.QA_BACKEND_ERRORS_ONLY === '1') {
      await api(viewBase, '/api/social/profile', post({
        display_name: 'REAL VIEWER BOB', bio: 'Disposable disconnection fixture', avatar_url: null,
      }));
      await goto('/');
      await page.getByRole('button', { name: 'Open REAL VIEWER BOB channel profile', exact: true }).waitFor();
      await verifyBackendErrors();
      return;
    }
    if (process.env.QA_AUDIT_ONLY === '1') {
      await api(viewBase, '/api/social/profile', post({ display_name: 'REAL VIEWER BOB', bio: 'Disposable profile for the accessibility audit', avatar_url: null }));
      await api(viewBase, '/api/social/categories/rust-dev', { method: 'POST' });
      for (const width of [320, 390, 768, 1024, 1440, 1920]) {
        await page.setViewportSize({ width, height: 1000 });
        for (const name of ['categories', 'diagnostics', 'workbench']) {
          await goto(`/${name}`);
          if (name === 'categories') {
            await page.getByRole('button', { name: 'Query Category' }).click();
            await page.getByText(/Channels in rust-dev/).waitFor();
          }
          await capture(`${name}-${width}`);
          const layout = await page.evaluate(() => ({ width: innerWidth, scroll: document.documentElement.scrollWidth }));
          report.layouts.push({ name, ...layout, overflow: layout.scroll > layout.width + 1 });
          if (width === 390 || width === 1440) await audit(`${name}-${width}`);
        }
      }
      return;
    }
    // Start with a deliberately different simulated identity; switch inside the same App.
    await goto('/settings', 4281, 'simulation');
    await page.getByRole('button', { name: 'Edit Profile', exact: true }).click();
    const dialog = page.getByRole('dialog');
    await dialog.getByLabel('Display Name').fill('SIMULATION ONLY ALICE');
    await dialog.getByRole('button', { name: /Save/ }).click();
    await page.getByRole('button', { name: /^Real Backend Mode/ }).click();
    await eventually(async () => (await page.locator('body').innerText()).includes('Real Backend Mode'), 'Switch to real');
    assert.ok(!(await page.locator('body').innerText()).includes('SIMULATION ONLY ALICE'));
    await page.getByRole('button', { name: 'Edit Profile', exact: true }).click();
    await page.getByLabel('Display Name (max 64 bytes)', { exact: true }).fill('REAL VIEWER BOB');
    await page.getByLabel('Biography (max 512 bytes)', { exact: true }).fill('Real durable viewer profile');
    await page.getByRole('button', { name: 'Publish Profile to DHT' }).click();
    await eventually(async () => (await api(viewBase, `/api/social/profiles/${encodeURIComponent(viewState.agent)}`))?.display_name === 'REAL VIEWER BOB', 'Real profile publish');
    await eventually(async () => (await page.getByRole('button', { name: 'Open REAL VIEWER BOB channel profile', exact: true }).count()) > 0, 'Shell real profile update');
    assert.ok(!(await page.locator('body').innerText()).includes('SIMULATION ONLY ALICE'));
    assert.equal(await page.getByRole('dialog').count(), 0);
    pass('Different simulated and real identities: shell, Settings and durable profile publishing stay isolated');
    await page.reload();
    await page.getByRole('button', { name: 'Open REAL VIEWER BOB channel profile', exact: true }).waitFor();
    assert.ok(page.url().includes('backend=real'));
    pass('Refresh retains real backend and durable identity');

    const pubContext = await browser.newContext({ viewport: { width: 1440, height: 1000 } });
    const publisher = await pubContext.newPage();
    await publisher.goto('http://127.0.0.1:4280/settings?backend=real');
    await publisher.getByRole('button', { name: 'Edit Profile', exact: true }).click();
    await publisher.getByLabel('Display Name (max 64 bytes)', { exact: true }).fill('REAL PUBLISHER CAROL');
    await publisher.getByRole('button', { name: 'Publish Profile to DHT' }).click();
    await eventually(async () => (await api(pubBase, `/api/social/profiles/${encodeURIComponent(pubState.agent)}`))?.display_name === 'REAL PUBLISHER CAROL', 'Publisher profile');
    await publisher.getByRole('button', { name: 'Broadcaster Studio', exact: true }).click();
    await publisher.getByLabel('Stream Title', { exact: true }).fill('Round 2 real AV1 broadcast');
    await publisher.getByRole('button', { name: /Start.*Broadcast/ }).click();
    await eventually(async () => (await api(pubBase, '/api/state')).share?.state === 'live', 'Broadcast live');
    await publisher.getByRole('button', { name: 'On Air', exact: true }).waitFor();
    pass('Real frontend broadcast start and shell live status');
    await goto('/');
    await page.getByRole('button', { name: /Watch Round 2 real AV1 broadcast/ }).waitFor({ timeout: 60000 });
    await page.getByRole('button', { name: 'Follow Channel', exact: true }).click();
    await eventually(async () => (await api(viewBase, `/api/social/follows/${encodeURIComponent(viewState.agent)}`)).following.includes(pubState.agent), 'Real follows');
    pass('Genuine session discovery, remote durable profile and real follow');
    await api(pubBase, '/api/social/categories/rust-dev', { method: 'POST' });
    await eventually(async () => (await api(viewBase, '/api/social/categories/rust-dev')).includes(pubState.agent), 'Real category discovery');
    pass('Real durable category membership discovery');

    await page.getByRole('button', { name: /Watch Round 2 real AV1 broadcast/ }).click();
    await eventually(async () => (await page.locator('body').innerText()).includes('Decoding live AV1'), 'AV1 decoder did not start');
    const pixels = await page.locator('canvas').evaluate(c => ({ width: c.width, height: c.height, nonzero: c.getContext('2d').getImageData(0, 0, c.width, c.height).data.some(v => v !== 0) }));
    assert.ok(pixels.width > 0 && pixels.height > 0 && pixels.nonzero);
    pass('Real WebSocket AV1 WebCodecs canvas playback with nonzero pixels');
    if (process.env.QA_VERIFY_RECOVERY === '1' || process.env.QA_RECOVERY_ONLY === '1') {
      const beforeWatch = (await api(viewBase, '/api/state')).watch?.watch_id;
      assert.ok(beforeWatch);
      const beforeVideo = await page.evaluate(() => {
        const { paints, sockets, interrupt } = window.qaWatch;
        interrupt();
        return { paints, sockets };
      });
      await eventually(() => page.evaluate(({ paints, sockets }) =>
        window.qaWatch.sockets > sockets && window.qaWatch.paints > paints + 2, beforeVideo),
      'Replacement socket must paint new decoded frames', 20000);
      assert.equal((await api(viewBase, '/api/state')).watch?.watch_id, beforeWatch);
      pass('Forced video socket close recovers with fresh frames on the same watch');
      if (process.env.QA_RECOVERY_ONLY === '1') return;
    }
    assert.ok(await page.getByRole('button', { name: 'Audio playback is not yet wired into the browser interface', exact: true }).isDisabled());
    assert.ok((await page.locator('body').innerText()).includes('Realtime live chat and viewer presence are deferred'));
    pass('Audio control disabled; realtime chat and presence explicitly unavailable');
    for (const width of [320, 390, 768, 1024, 1440, 1920]) {
      await page.setViewportSize({ width, height: 1000 });
      await page.waitForTimeout(200);
      await capture(`watch-${width}`);
      const layout = await page.evaluate(() => ({ width: innerWidth, scroll: document.documentElement.scrollWidth }));
      report.layouts.push({ name: 'watch', ...layout, overflow: layout.scroll > layout.width + 1 });
      if (width === 390 || width === 1440) await audit(`watch-${width}`);
    }
    await page.setViewportSize({ width: 1440, height: 1000 });

    const foreign = await apiJson(viewBase, '/api/state');
    assert.ok(!foreign.json.watch_token);
    assert.ok(ownerAuth);
    const ownWatch = await api(viewBase, '/api/state', { headers: { Authorization: ownerAuth } });
    assert.ok(ownWatch.watch?.watch_id);
    const foreignStop = await apiJson(viewBase, `/api/watch/${encodeURIComponent(ownWatch.watch.watch_id)}/stop`, { method: 'POST' });
    assert.ok([401, 403].includes(foreignStop.status));

    // Use route buttons by visible label; avoid a browser reload while checking ownership.
    await page.getByRole('button', { name: 'Settings', exact: true }).first().click();
    await page.getByRole('button', { name: 'Home', exact: true }).first().click();
    // The panel retains its in-memory watch token across settings and diagnostics navigation.
    await page.getByRole('button', { name: 'Network Diagnostics', exact: true }).first().click();
    assert.ok(ownerAuth);
    const owned = await api(viewBase, '/api/state', { headers: { Authorization: ownerAuth } });
    assert.ok(owned.watch?.watch_id);
    await page.getByRole('button', { name: 'Home', exact: true }).first().click();
    await page.getByRole('button', { name: 'Resume Watching', exact: true }).click();
    await eventually(async () => (await page.locator('body').innerText()).includes('Decoding live AV1'), 'Playback resumes after navigation');
    pass('Owner token remains private from unauthenticated state across Settings and Diagnostics navigation');

    await page.getByRole('button', { name: 'Leave Stream', exact: true }).click();
    await eventually(async () => (await api(viewBase, '/api/state')).state === 'ready', 'Owner leaves stream');
    pass('Owner can stop the active watch');

    const routes = [['home','/'], ['following','/following'], ['categories','/categories'], ['search','/search'], ['studio','/studio'], ['profile','/profile/self'], ['settings','/settings'], ['diagnostics','/diagnostics'], ['moderation','/studio'], ['workbench','/workbench']];
    for (const width of [320, 390, 768, 1024, 1440, 1920]) {
      await page.setViewportSize({ width, height: 1000 });
      for (const [name, route] of routes) {
        await goto(route);
        console.log(`Capture ${name} at ${width}px`);
        if (name === 'categories') {
          const query = page.getByRole('button', { name: 'Query Category' });
          if (await query.isVisible()) await query.click();
        }
        if (name === 'moderation') {
          const panel = page.getByRole('heading', { name: 'Durable Moderators & Bans' }).locator('xpath=../..');
          await panel.screenshot({ path: path.join(ARTIFACT_DIR, 'screenshots', `${name}-${width}.png`), timeout: 30000 });
        } else {
          await capture(`${name}-${width}`);
        }
        const layout = await page.evaluate(() => ({ width: innerWidth, scroll: document.documentElement.scrollWidth }));
        report.layouts.push({ name, ...layout, overflow: layout.scroll > layout.width + 1 });
        if (width === 390 || width === 1440) await audit(`${name}-${width}`);
      }
    }
    pass('Captured eleven views at all six requested viewport widths');
    await page.setViewportSize({ width: 390, height: 844 });
    await goto('/settings', 4281, 'simulation');
    await page.getByRole('button', { name: 'Edit Profile', exact: true }).click();
    for (let i = 0; i < 20; i++) {
      await page.keyboard.press(i < 10 ? 'Tab' : 'Shift+Tab');
      assert.ok(await page.getByRole('dialog').evaluate(el => el.contains(document.activeElement)));
    }
    await page.keyboard.press('Escape');
    assert.equal(await page.getByRole('dialog').count(), 0);
    assert.equal(await page.evaluate(() => document.activeElement?.textContent?.trim()), 'Edit Profile');
    pass('Profile modal focus containment, Escape and focus restoration');
    await page.getByRole('button', { name: 'Open navigation menu', exact: true }).click();
    for (let i = 0; i < 30; i++) {
      await page.keyboard.press('Tab');
      assert.ok(await page.getByRole('dialog').evaluate(el => el.contains(document.activeElement)));
    }
    await page.keyboard.press('Escape');
    assert.equal(await page.getByRole('dialog').count(), 0);
    pass('Mobile drawer keyboard navigation, focus containment and Escape');
    assert.ok(await page.evaluate(() => matchMedia('(prefers-reduced-motion: reduce)').matches));
    const cdp = await context.newCDPSession(page);
    await cdp.send('Emulation.setPageScaleFactor', { pageScaleFactor: 2 });
    await capture('settings-390-pinch-zoom-200');
    await cdp.send('Emulation.setPageScaleFactor', { pageScaleFactor: 1 });
    // Browser CSS-pixel reflow equivalent to a 1440px window at 200% browser zoom.
    await page.setViewportSize({ width: 720, height: 500 });
    await capture('settings-200-percent-reflow');
    pass('Reduced motion, 200% visual scaling and CSS viewport reflow');
    await publisher.getByRole('button', { name: 'End Broadcast', exact: true }).click();
    await eventually(async () => (await api(pubBase, '/api/state')).state === 'ready', 'Stop broadcast');
    pass('Real frontend broadcast stop');

    // Release the public watch if it is still present before checking admission.
    const previous = await api(viewBase, '/api/state', { headers: { Authorization: ownerAuth } });
    if (previous.watch?.watch_id) await apiJson(viewBase, `/api/watch/${encodeURIComponent(previous.watch.watch_id)}/stop`, { method: 'POST', headers: { Authorization: ownerAuth } });
    for (const allow of [false, true]) {
      const share = await api(pubBase, '/api/share', post({ source: 'synthetic', access: 'allowed', allowed_agents: allow ? [viewState.agent] : [], title: `Admission ${allow}` }));
      const session = share.share.session_id;
      await eventually(async () => (await api(viewBase, '/api/sessions')).some(s => s.session_id === session), 'Admission discovery');
      const watch = await api(viewBase, '/api/watch', post({ session_id: session }));
      await eventually(async () => {
        const st = await api(viewBase, '/api/state', { headers: { Authorization: `Bearer ${watch.watch_token}` } });
        return allow ? st.watch?.state === 'live' : st.watch?.state === 'unauthorized' || st.watch?.finished;
      }, `Admission ${allow}`);
      const stopped = await api(viewBase, `/api/watch/${encodeURIComponent(watch.watch.watch_id)}/stop`, { method: 'POST', headers: { Authorization: `Bearer ${watch.watch_token}` } });
      if (!allow) assert.equal(stopped.last_error_kind, 'unauthorized');
      await api(pubBase, '/api/share/stop', { method: 'POST' });
    }
    pass('Invite-only backend admission rejects unlisted agent and accepts allowed real agent');
    await verifyBackendErrors();

  } catch (error) {
    if (globalThis.qaPage) {
      await globalThis.qaPage.screenshot({ path: path.join(ARTIFACT_DIR, 'failure.png'), fullPage: true }).catch(() => {});
      report.failureText = await globalThis.qaPage.locator('body').innerText().catch(() => 'unavailable');
    }
    throw error;
  } finally {
    fs.writeFileSync(path.join(ARTIFACT_DIR, process.env.QA_AUDIT_ONLY === '1' ? 'audit-recheck.json' : 'browser-results.json'), JSON.stringify(report, null, 2));
    await browser.close();
  }
  console.log(`Artifacts: ${ARTIFACT_DIR}; temporary backend logs: ${QA_DIR}`);
}
main().catch(e => { console.error(e); process.exitCode = 1; }).finally(cleanup);
