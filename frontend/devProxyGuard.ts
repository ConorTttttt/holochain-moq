/**
 * Strict loopback Host & same-origin Origin validation for the Vite development proxy.
 *
 * Mirrors `crates/app-web/src/guard.rs` so that unauthorized cross-origin, null-origin,
 * or DNS-rebinding requests are rejected BEFORE Vite rewrites Host/Origin and BEFORE
 * any HTTP request or WebSocket upgrade can reach the Rust backend.
 */

export type GuardResult =
  | { ok: true }
  | { ok: false; reason: string };

/** Extract the host portion (without port or IPv6 brackets) from an authority string. */
function hostOf(authority: string): string {
  if (authority.startsWith('[')) {
    const end = authority.indexOf(']');
    return end === -1 ? '' : authority.slice(1, end);
  }
  const colonIdx = authority.lastIndexOf(':');
  return colonIdx === -1 ? authority : authority.slice(0, colonIdx);
}

/** True iff `host` is a loopback hostname (`localhost`, `*.localhost`) or loopback IP (`127.0.0.0/8`, `::1`). */
export function isLoopbackHost(rawHost: string): boolean {
  const host = rawHost.replace(/\.+$/, '').toLowerCase();
  if (!host) return false;
  if (host === 'localhost' || host.endsWith('.localhost')) {
    return true;
  }
  if (host === '::1') {
    return true;
  }
  // Strict IPv4 127.0.0.0/8 check
  const ipv4Match = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  if (ipv4Match) {
    const octets = ipv4Match.slice(1).map(Number);
    if (octets.every((n) => n >= 0 && n <= 255) && octets[0] === 127) {
      return true;
    }
  }
  return false;
}

function hasControlChars(s: string): boolean {
  for (let i = 0; i < s.length; i++) {
    const code = s.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

/**
 * Validate incoming `Host` and `Origin` headers on a proxied `/api` HTTP or WebSocket request.
 *
 * Rules:
 * 1. `Host` must be a single valid string whose host portion is loopback.
 * 2. If `Origin` is present (always true for browser cross-site fetches and WebSocket upgrades),
 *    it must be a single `http://` or `https://` origin whose authority strictly equals `Host`
 *    (case-insensitively), with no path, query, fragment, or userinfo.
 *    `Origin: null`, `file://`, or any different host/port is rejected.
 */
export function validateDevProxyRequest(
  hostHeader: string | string[] | undefined,
  originHeader: string | string[] | undefined,
  options: { requireOrigin?: boolean } = {}
): GuardResult {
  if (Array.isArray(hostHeader) || Array.isArray(originHeader)) {
    return { ok: false, reason: 'malformed header' };
  }
  if (typeof hostHeader !== 'string' || !hostHeader.trim() || hasControlChars(hostHeader)) {
    return { ok: false, reason: 'unexpected Host header' };
  }
  const host = hostHeader.trim();
  if (!isLoopbackHost(hostOf(host))) {
    return { ok: false, reason: 'unexpected Host header' };
  }

  if (originHeader === undefined) {
    if (options.requireOrigin) {
      return { ok: false, reason: 'missing Origin header' };
    }
    return { ok: true };
  }

  if (typeof originHeader !== 'string' || hasControlChars(originHeader)) {
    return { ok: false, reason: 'malformed header' };
  }

  const origin = originHeader.trim();
  if (!origin || origin.toLowerCase() === 'null') {
    return { ok: false, reason: 'cross-origin request refused' };
  }

  let authority: string | null = null;
  if (origin.startsWith('http://')) {
    authority = origin.slice('http://'.length);
  } else if (origin.startsWith('https://')) {
    authority = origin.slice('https://'.length);
  }
  if (!authority || /[/?#@\s]/.test(authority)) {
    return { ok: false, reason: 'cross-origin request refused' };
  }

  if (authority.toLowerCase() !== host.toLowerCase()) {
    return { ok: false, reason: 'cross-origin request refused' };
  }

  return { ok: true };
}
