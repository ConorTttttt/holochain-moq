import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import fs from 'fs';
import path from 'path';
import type { IncomingMessage, ServerResponse } from 'http';
import type { Socket } from 'net';
import { defineConfig, type Plugin } from 'vite';
import { validateDevProxyRequest } from './devProxyGuard.ts';

/**
 * Enforces loopback Host and same-origin Origin validation BEFORE Vite's proxy
 * middleware forwards any `/api` HTTP request or WebSocket upgrade to `app-web`.
 */
function devProxyOriginGuardPlugin(): Plugin {
  return {
    name: 'dev-proxy-origin-guard',
    configureServer(server) {
      // HTTP guard: runs before Vite's built-in proxy middleware.
      server.middlewares.use((req: IncomingMessage, res: ServerResponse, next: () => void) => {
        if (!req.url || !req.url.startsWith('/api')) {
          next();
          return;
        }
        const check = validateDevProxyRequest(req.headers.host, req.headers.origin);
        if (!check.ok) {
          res.statusCode = 403;
          res.setHeader('Content-Type', 'text/plain; charset=utf-8');
          res.end(check.reason);
          return;
        }
        next();
      });

      // WebSocket upgrade guard: prepended so it runs BEFORE Vite's proxy upgrade listener.
      server.httpServer?.prependListener(
        'upgrade',
        (req: IncomingMessage, socket: Socket) => {
          if (!req.url || !req.url.startsWith('/api')) {
            return;
          }
          const check = validateDevProxyRequest(req.headers.host, req.headers.origin);
          if (!check.ok) {
            socket.write(
              `HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\n${check.reason}`
            );
            socket.destroy();
          }
        }
      );
    },
  };
}

export default defineConfig(() => {
  const apiTarget = process.env.VITE_API_TARGET || 'http://127.0.0.1:4480';

  return {
    plugins: [
      devProxyOriginGuardPlugin(),
      react(),
      tailwindcss(),
      // Copies src/assets into dist/ so root-relative URLs like
      // "/src/assets/images/..." still resolve in production builds.
      {
        name: 'copy-unbundled-src-assets',
        apply: 'build',
        closeBundle(error?: Error): void {
          if (error) {
            return;
          }
          const distDir = path.resolve(import.meta.dirname, 'dist');
          const srcAssets = path.resolve(import.meta.dirname, 'src/assets');
          const distAssets = path.resolve(distDir, 'src/assets');
          if (fs.existsSync(distDir) && fs.existsSync(srcAssets)) {
            fs.cpSync(srcAssets, distAssets, { recursive: true, force: true });
          }
        },
      },
    ],
    resolve: {
      alias: {
        '@': path.resolve(import.meta.dirname, '.'),
      },
    },
    server: {
      host: '127.0.0.1',
      hmr: process.env.DISABLE_HMR !== 'true',
      watch: process.env.DISABLE_HMR === 'true' ? null : {},
      proxy: {
        '/api': {
          target: apiTarget,
          changeOrigin: true,
          ws: true,
          configure: (proxy) => {
            // Second layer of defense: re-validate original incoming Host/Origin
            // before rewriting Origin to match `apiTarget` for `crates/app-web/src/guard.rs`.
            proxy.on('proxyReq', (proxyReq, req) => {
              const check = validateDevProxyRequest(req.headers.host, req.headers.origin);
              if (!check.ok) {
                proxyReq.destroy(new Error(check.reason));
                return;
              }
              if (proxyReq.getHeader('origin')) {
                proxyReq.setHeader('origin', apiTarget);
              }
            });
            proxy.on('proxyReqWs', (proxyReq, req, socket) => {
              const check = validateDevProxyRequest(req.headers.host, req.headers.origin);
              if (!check.ok) {
                proxyReq.destroy(new Error(check.reason));
                socket.destroy();
                return;
              }
              if (proxyReq.getHeader('origin')) {
                proxyReq.setHeader('origin', apiTarget);
              }
            });
          },
        },
      },
    },
    preview: {
      host: '127.0.0.1',
    },
  };
});
