import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import net from 'node:net';
import { createServer as createViteServer } from 'vite';
import { isLoopbackHost, validateDevProxyRequest } from './devProxyGuard';

describe('devProxyGuard unit validation', () => {
  it('accepts loopback hosts and rejects external or spoofed hosts', () => {
    for (const h of ['127.0.0.1', '127.0.0.2', 'localhost', 'LOCALHOST', 'a.localhost', '::1']) {
      assert.equal(isLoopbackHost(h), true, `expected loopback: ${h}`);
    }
    for (const h of [
      'evil.example',
      '127.0.0.1.evil.example',
      '192.168.1.5',
      '10.0.0.1',
      '2001:db8::1',
      '',
    ]) {
      assert.equal(isLoopbackHost(h), false, `expected non-loopback: ${h}`);
    }
  });

  it('validates same-origin Origin == Host and rejects null/cross-origin/malformed headers', () => {
    assert.deepEqual(
      validateDevProxyRequest('127.0.0.1:3000', 'http://127.0.0.1:3000'),
      { ok: true }
    );
    assert.deepEqual(
      validateDevProxyRequest('localhost:3000', 'http://localhost:3000'),
      { ok: true }
    );
    assert.deepEqual(
      validateDevProxyRequest('[::1]:3000', 'http://[::1]:3000'),
      { ok: true }
    );
    assert.deepEqual(validateDevProxyRequest('127.0.0.1:3000', undefined), { ok: true });

    for (const badOrigin of [
      'http://evil.example',
      'https://evil.example',
      'http://127.0.0.1:9999',
      'http://127.0.0.1:3000/extra',
      'null',
      'file://',
      'http://127.0.0.1:3000x',
    ]) {
      const res = validateDevProxyRequest('127.0.0.1:3000', badOrigin);
      assert.equal(res.ok, false, `expected reject for origin=${badOrigin}`);
    }

    assert.equal(
      validateDevProxyRequest('evil.example:3000', 'http://evil.example:3000').ok,
      false
    );
    assert.equal(validateDevProxyRequest(undefined, 'http://127.0.0.1:3000').ok, false);
    assert.equal(
      validateDevProxyRequest('127.0.0.1:3000', ['http://127.0.0.1:3000']).ok,
      false
    );
  });
});

function rawHttpRequest(
  port: number,
  rawRequest: string
): Promise<string> {
  return new Promise((resolve, reject) => {
    const sock = net.createConnection({ host: '127.0.0.1', port }, () => {
      sock.write(rawRequest);
    });
    let data = '';
    sock.on('data', (chunk) => {
      data += chunk.toString('utf8');
      if (data.includes('\r\n\r\n')) {
        sock.end();
      }
    });
    sock.on('end', () => resolve(data));
    sock.on('close', () => resolve(data));
    sock.on('error', reject);
  });
}

describe('Vite dev proxy HTTP & WebSocket origin guard integration', () => {
  it('blocks cross-origin, null-origin, and DNS-rebinding HTTP/WS requests before reaching backend', async () => {
    let backendHttpHits = 0;
    let backendWsHits = 0;
    let lastBackendOrigin: string | undefined;

    const backend = http.createServer((req, res) => {
      backendHttpHits++;
      lastBackendOrigin = req.headers.origin;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ok: true }));
    });
    backend.on('upgrade', (req, socket) => {
      backendWsHits++;
      lastBackendOrigin = req.headers.origin;
      socket.write(
        'HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n'
      );
      socket.end();
    });

    await new Promise<void>((resolve) => backend.listen(0, '127.0.0.1', resolve));
    const backendPort = (backend.address() as net.AddressInfo).port;
    const prevTarget = process.env.VITE_API_TARGET;
    process.env.VITE_API_TARGET = `http://127.0.0.1:${backendPort}`;

    const vite = await createViteServer({
      root: import.meta.dirname,
      configFile: `${import.meta.dirname}/vite.config.ts`,
      server: { port: 0, host: '127.0.0.1', hmr: false },
      logLevel: 'silent',
    });
    await vite.listen();
    const vitePort = (vite.httpServer!.address() as net.AddressInfo).port;

    try {
      // 1. Cross-origin HTTP POST -> 403, backend untouched
      const crossHttp = await rawHttpRequest(
        vitePort,
        `POST /api/share HTTP/1.1\r\nHost: 127.0.0.1:${vitePort}\r\nOrigin: http://evil.example\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}`
      );
      assert.ok(crossHttp.startsWith('HTTP/1.1 403'), `got: ${crossHttp}`);
      assert.equal(backendHttpHits, 0);

      // 2. Null-origin HTTP POST -> 403, backend untouched
      const nullHttp = await rawHttpRequest(
        vitePort,
        `POST /api/share HTTP/1.1\r\nHost: 127.0.0.1:${vitePort}\r\nOrigin: null\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}`
      );
      assert.ok(nullHttp.startsWith('HTTP/1.1 403'), `got: ${nullHttp}`);
      assert.equal(backendHttpHits, 0);

      // 3. DNS-rebinding Host HTTP GET -> 403, backend untouched
      const rebindHttp = await rawHttpRequest(
        vitePort,
        `GET /api/state HTTP/1.1\r\nHost: evil.example:${vitePort}\r\nOrigin: http://evil.example:${vitePort}\r\nConnection: close\r\n\r\n`
      );
      assert.ok(rebindHttp.startsWith('HTTP/1.1 403'), `got: ${rebindHttp}`);
      assert.equal(backendHttpHits, 0);

      // 4. Cross-origin WebSocket upgrade -> 403, backend WS untouched
      const crossWs = await rawHttpRequest(
        vitePort,
        `GET /api/watch/video HTTP/1.1\r\nHost: 127.0.0.1:${vitePort}\r\nOrigin: http://evil.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n`
      );
      assert.ok(crossWs.startsWith('HTTP/1.1 403'), `got: ${crossWs}`);
      assert.equal(backendWsHits, 0);

      // 5. Null-origin WebSocket upgrade -> 403, backend WS untouched
      const nullWs = await rawHttpRequest(
        vitePort,
        `GET /api/watch/video HTTP/1.1\r\nHost: 127.0.0.1:${vitePort}\r\nOrigin: null\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n`
      );
      assert.ok(nullWs.startsWith('HTTP/1.1 403'), `got: ${nullWs}`);
      assert.equal(backendWsHits, 0);

      // 6. Legitimate same-origin HTTP POST -> 200 OK, forwarded to backend with apiTarget Origin
      const validHttp = await rawHttpRequest(
        vitePort,
        `POST /api/share HTTP/1.1\r\nHost: 127.0.0.1:${vitePort}\r\nOrigin: http://127.0.0.1:${vitePort}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}`
      );
      assert.ok(validHttp.startsWith('HTTP/1.1 200'), `got: ${validHttp}`);
      assert.equal(backendHttpHits, 1);
      assert.equal(lastBackendOrigin, `http://127.0.0.1:${backendPort}`);

      // 7. Legitimate same-origin WebSocket upgrade -> 101 Switching Protocols
      const validWs = await rawHttpRequest(
        vitePort,
        `GET /api/watch/video HTTP/1.1\r\nHost: 127.0.0.1:${vitePort}\r\nOrigin: http://127.0.0.1:${vitePort}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n`
      );
      assert.ok(validWs.startsWith('HTTP/1.1 101'), `got: ${validWs}`);
      assert.equal(backendWsHits, 1);
      assert.equal(lastBackendOrigin, `http://127.0.0.1:${backendPort}`);
    } finally {
      await vite.close();
      await new Promise<void>((resolve) => backend.close(() => resolve()));
      if (prevTarget === undefined) delete process.env.VITE_API_TARGET;
      else process.env.VITE_API_TARGET = prevTarget;
    }
  });
});
