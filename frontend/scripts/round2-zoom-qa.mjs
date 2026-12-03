import fs from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || '/home/sf/.npm/_npx/e41f203b7505f1fb/node_modules/playwright/index.mjs');
const root = path.resolve(import.meta.dirname, '../..');
const artifactDir = path.resolve(process.env.QA_ARTIFACT_DIR ?? path.join(root, 'docs/round2'));
fs.mkdirSync(path.join(artifactDir, 'screenshots'), { recursive: true });
const temp = fs.mkdtempSync('/tmp/moq-ui-zoom-');
const extension = path.join(temp, 'extension');
fs.mkdirSync(extension);
fs.writeFileSync(path.join(extension, 'manifest.json'), JSON.stringify({ manifest_version: 3, name: 'Disposable zoom QA', version: '1.0', permissions: ['tabs'], background: { service_worker: 'background.js' } }));
fs.writeFileSync(path.join(extension, 'background.js'), 'chrome.runtime.onInstalled.addListener(() => {});');
const log = fs.openSync(path.join(temp, 'vite.log'), 'w');
const vite = spawn(process.execPath, [path.join(root, 'frontend/node_modules/vite/bin/vite.js'), '--port', '4290', '--host', '127.0.0.1', '--strictPort', '--bypass-lock'], { cwd: path.join(root, 'frontend'), detached: true, stdio: ['ignore', log, log] });
let context;
try {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch('http://127.0.0.1:4290')).ok) break; } catch {}
    await new Promise(r => setTimeout(r, 100));
  }
  context = await chromium.launchPersistentContext(path.join(temp, 'profile'), {
    executablePath: process.env.QA_BROWSER_BIN || '/home/sf/.cache/ms-playwright/chromium-1254/chrome-linux64/chrome',
    headless: true, viewport: null, ignoreDefaultArgs: ['--disable-extensions'],
    args: ['--no-sandbox', '--window-size=1440,1000', `--disable-extensions-except=${extension}`, `--load-extension=${extension}`],
  });
  const page = await context.newPage();
  await page.goto('http://127.0.0.1:4290/settings?backend=simulation', { waitUntil: 'domcontentloaded' });
  await page.getByRole('heading', { name: 'Settings', exact: true }).waitFor();
  const worker = context.serviceWorkers()[0] ?? await context.waitForEvent('serviceworker', { timeout: 15000 });
  const before = await page.evaluate(() => ({ width: innerWidth, ratio: devicePixelRatio }));
  const zoom = await worker.evaluate(async () => {
    const tabs = await chrome.tabs.query({});
    const tab = tabs.find(t => t.url?.includes('/settings'));
    await chrome.tabs.setZoom(tab.id, 2);
    return chrome.tabs.getZoom(tab.id);
  });
  await page.waitForTimeout(500);
  const after = await page.evaluate(() => ({ width: innerWidth, ratio: devicePixelRatio, overflow: document.documentElement.scrollWidth > innerWidth + 1 }));
  assert.equal(zoom, 2);
  assert.ok(after.width < before.width && after.ratio > before.ratio);
  assert.equal(after.overflow, false);
  await page.screenshot({ path: path.join(artifactDir, 'screenshots/settings-browser-zoom-200.png'), fullPage: true });
  fs.writeFileSync(path.join(artifactDir, 'zoom-results.json'), JSON.stringify({ zoom, before, after }, null, 2));
  console.log('PASS: native Chromium tab zoom at 200%, responsive reflow without overflow', { before, after });
} finally {
  await context?.close();
  if (vite.pid) process.kill(-vite.pid, 'SIGTERM');
}
