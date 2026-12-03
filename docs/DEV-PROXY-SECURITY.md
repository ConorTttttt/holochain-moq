# Development Proxy Security Model (`frontend/vite.config.ts`)

## Threat Model

`crates/app-web` is an unauthenticated loopback control surface (`127.0.0.1:4480`) protected by `crates/app-web/src/guard.rs`, which enforces two invariants on every HTTP request and WebSocket upgrade:

1. **Loopback `Host`:** `Host` must be `localhost`, `*.localhost`, `127.0.0.0/8`, or `::1` (blocks DNS rebinding).
2. **Same-Origin `Origin`:** Whenever `Origin` is present, its `http(s)://` authority must equal `Host` case-insensitively (blocks cross-site fetches, `Origin: null` sandboxed iframes, and cross-site WebSocket hijacking).

During frontend development (`npm run dev` on `127.0.0.1:3000`), Vite proxies `/api/*` and `/api/watch/video` to `http://127.0.0.1:4480` (`VITE_API_TARGET`). If a proxy blindly rewrites `Host` (`changeOrigin: true`) and `Origin` to `apiTarget`, it conceals malicious cross-origin or DNS-rebinding requests from `guard.rs` — turning the dev proxy into an origin-validation bypass.

## Defense-in-Depth Controls

1. **Loopback-only binding by default:** Both `server.host` and `preview.host` in `frontend/vite.config.ts` are bound to `127.0.0.1`.
2. **Pre-proxy HTTP & WebSocket guard (`devProxyOriginGuardPlugin`):**
   - HTTP middleware runs **before** Vite's proxy middleware on every `/api*` request and calls `validateDevProxyRequest(req.headers.host, req.headers.origin)` from `frontend/devProxyGuard.ts`.
   - WebSocket `upgrade` listener is **prepended** (`prependListener`) on `server.httpServer` so it runs **before** Vite's proxy upgrade handler.
   - Any non-loopback `Host`, missing `Host`, malformed/duplicate header, `Origin: null`, `file://`, or `Origin` whose authority does not strictly match `Host` receives `403 Forbidden` and is terminated immediately — **never forwarded to `app-web`**.
3. **Second-layer proxy hook validation:** `proxyReq` and `proxyReqWs` re-run `validateDevProxyRequest(req.headers.host, req.headers.origin)` on the original incoming headers before rewriting `Origin` to `apiTarget` (which is required only so legitimate same-origin requests from `127.0.0.1:3000` satisfy `guard.rs`'s `Origin == Host` check on `127.0.0.1:4480`).
4. **No Rust guard weakening, no unrestricted CORS:** `crates/app-web/src/guard.rs` remains 100% unchanged and strict.

## Regression Verification

`frontend/devProxyGuard.test.ts` runs both unit tests and an end-to-end Vite dev server + mock backend integration test proving that cross-origin, null-origin, and DNS-rebinding HTTP and WebSocket requests receive `403 Forbidden` with **zero** requests reaching the backend, while legitimate same-origin HTTP (`200 OK`) and WebSocket (`101 Switching Protocols`) requests succeed.
