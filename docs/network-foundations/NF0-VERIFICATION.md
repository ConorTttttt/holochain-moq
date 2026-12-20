# NF-0 transport verification (verification only, no production behaviour change)

Worktree `moq-network-admission-v2`, base `e169df2`. Loopback only, synthetic certs.

## Method
- Source reading of the pinned crates in the cargo registry (versions from `Cargo.lock`:
  moq-transport 0.16.2, moq-native-ietf 0.10.0, web-transport 0.10.9, web-transport-quinn 0.11.12,
  quinn 0.11.9, quinn-proto 0.11.14, rustls 0.23.45).
- Runtime tests in `crates/realtime/tests/nf0_transport_evidence.rs` (real QUIC on `127.0.0.1:0`). They use the repo's
  own `moq_native_ietf::quic::Endpoint` and `tls::Args::load` configs, the repo's `PinnedFingerprintVerifier`, and
  independent `quinn` endpoints built from those same rustls configs. No new dependencies; no Cargo.toml/lock change.
- Command: `export CARGO_TARGET_DIR=/mnt/holochain/build-cache/moq-nf/target CARGO_BUILD_JOBS=4;
  cargo test --locked -p holochain-moq-realtime --test nf0_transport_evidence -- --nocapture --test-threads=1`
  Result: 4 passed, 0 failed.

## Evidence table
| # | Item | Result | Source / test | Label |
|---|------|--------|---------------|-------|
| 1a | `https://` dial negotiates TLS ALPN `h3` | raw quinn client offering `h3` negotiates `h3` against moq-native server; client+server `Transport::WebTransport` | `alpn_h3_and_webtransport_protocol_moqt16`; quic.rs:311-314, 615-617 | RUNTIME-VERIFIED |
| 1b | WebTransport CONNECT protocol `moqt-16` | `web_transport::Session::protocol()==Some("moqt-16")` on both client and server | same test; quic.rs:519-537, 668-677 | RUNTIME-VERIFIED |
| 1c | raw `moqt-16` ALPN works | `moqt://` dial: both sides `RawQuic`; server offers `[h3, moqt-16]` | same test | RUNTIME-VERIFIED |
| 1d | unsupported ALPN rejected | `moqt-15`, `hq-29`, `moq-00` -> TLS alert 120 "peer doesn't support any known protocol" | `unsupported_alpn_is_rejected` | RUNTIME-VERIFIED |
| 1e | client chooses the initial DCID | client-reported DCID == server `ConnInfo.id` (`orig_dst_cid`); client sets it via `initial_dst_cid_provider` | test above; quic.rs:631-639 | RUNTIME-VERIFIED + SOURCE-VERIFIED |
| 2 | SETUP has no version list | CLIENT_SETUP/SERVER_SETUP carry params only; "version is agreed via ALPN only" | moq-transport-0.16.2 `src/setup/client.rs:4-8` | SOURCE-VERIFIED |
| 3 | TLS exporter | see below | `tls_exporter_properties` | RUNTIME-VERIFIED |
| 4 | Resumption / 0-RTT | see below | `resumption_and_zero_rtt` | RUNTIME-VERIFIED |
| 5 | Multi-session per connection | not supported by accept path | see below | SOURCE-VERIFIED (no runtime test) |
| 6 | Retry / limits | see below | quic.rs | SOURCE-VERIFIED |
| 7 | Dependency paths | see below | cargo tree | RUNTIME-VERIFIED (tool output) |
| - | Full draft-16 compliance | NOT claimed; ALPN only identifies the wire version | - | UNVERIFIED |

## Exporter findings
`quinn::Connection::export_keying_material(&mut [u8;32], label, ctx)` (RFC 5705 / 8446 7.5, TLS 1.3):
- Both ends of one connection agree (client == server) - asserted.
- Two independent connections to the same server differ - asserted.
- Different label, or different context (including empty vs non-empty), differ - asserted.
- Deterministic per connection (repeat call equal); output length is part of the derivation (16-byte != prefix of 32-byte).
- Before handshake completion there is no API: `Connecting` has no exporter; the only pre-completion `Connection` is via `into_0rtt()`, which returned `Err(Connecting)` for a fresh client. Server side `Incoming::accept()` also yields `Connecting`. So misuse before the handshake is prevented by the type system.
- After `close()` the exporter still returns the value (informational; keys remain in the session object).
- Sample: conn1 client=server `9d91604b...45c4`, conn2 `0d274c2f...98e2` (printed with `--nocapture`).
- Caveat: `web_transport::Session` (what moq-native hands out) hides the quinn connection (web-transport-0.10.9 quinn.rs:109-110), so the exporter is NOT reachable through the current public path without changing how the session is built (see Blockers).

## Resumption / 0-RTT
- Repo server rustls config (moq-native `tls::Args::load`): `max_early_data_size=0`, `send_tls13_tickets=2`, no ticketer, `ServerSessionMemoryCache` (stateful tickets), TLS 1.3 only. QUIC only permits 0 or u32::MAX, so the server NEVER accepts 0-RTT.
- Repo client rustls config: `enable_early_data=false`, default `Resumption` (in-memory `ClientSessionMemoryCache` 256, shared by clones since the store is an `Arc`). So the client never sends 0-RTT. (quinn's own convenience constructors set it true; moq-native does not use them.)
- Runtime: conn1 yields 2 tickets; conn2 to the same server name offers a PSK and RESUMES (the certificate verifier was NOT invoked on conn2: calls stayed at 1). `into_0rtt()` returns `Err` even when the client has `enable_early_data=true` (server ticket advertises 0 early data), so no 0-RTT.
- Exporter on the resumed connection: both ends agree and it differs from conn1 (conn1 `4586...ddf`, resumed `f247...a02`).
- Security-relevant consequence: on a resumed connection `PinnedFingerprintVerifier` is not consulted. Resumption is keyed by server name in the client store, so a second dial to the same host name with a different expected pin can resume without a pin check. Peer authenticity still rests on the PSK secret, but pin enforcement on reconnect is implicit. Any design relying on "pin verified on every connection" must disable resumption (`ClientConfig.resumption = Resumption::disabled()`, server `send_tls13_tickets=0`) or bind the pin into the resumption key. Not changed here.

## Multi-session (several WebTransport CONNECTs on one QUIC connection)
Verdict: NOT supported by the pinned accept path. `web_transport_quinn::Request::accept(conn)` (server.rs:151) performs one H3 SETTINGS exchange and accepts exactly one CONNECT bidi stream (connect.rs:42-45) and then consumes the `quinn::Connection` into a single `Session` whose stream accept demultiplexes only its own `session_id` (session.rs:268-272, 698-702, 779-782). moq-native `accept_session` (quic.rs:518-537) calls it once per connection and never loops; `Server::accept` yields one `(Session, ConnInfo)` per QUIC connection. A second CONNECT would sit un-accepted (and a second `Session::connect` on the client re-runs `Settings::connect`). A runtime test needs `web-transport-quinn` as a dev-dependency (in Cargo.lock but not in realtime's Cargo.toml; Cargo.toml edits were out of scope), so this is source-only.

## Retry / limits (moq-native quic.rs)
- Retry: never used. `accept_session` calls `Incoming::accept()` / `accept_with()` unconditionally; `Incoming::retry()` / `may_retry()` are not called. quinn-proto `ServerConfig` defaults: `validation_token` default (NEW_TOKEN issuance), `retry_token_lifetime` 15 s (unused), migration on.
- `max_incoming`: not set => quinn default `1<<16`; `incoming_buffer_size` 10 MiB, `incoming_buffer_size_total` 100 MiB (defaults).
- `build_transport_config` (quic.rs:117-124): `max_idle_timeout` 10 s, `keep_alive_interval` 4 s, BBR congestion control, MTU discovery disabled. Unchanged defaults: `max_concurrent_bidi_streams` 100, `max_concurrent_uni_streams` 100, datagram receive buffer ~1.25 MiB (STREAM_RWND).
- Same `TransportConfig` for client and server. No per-IP or handshake rate limiting in moq-native.
- rustls `KeyLogFile` is set unconditionally (quic.rs:315, 621): honours `SSLKEYLOGFILE` env var (writes TLS secrets if set); operational hazard.

## Dependency paths (`cargo tree --locked -p holochain-moq-realtime`)
- rustls 0.23.45 <- realtime, moq-native-ietf, quinn, quinn-proto, web-transport-quinn, rustls-platform-verifier.
- ring 0.17.14 <- moq-native-ietf, quinn-proto, rcgen, rustls, rustls-webpki, webpki 0.22.4 (via moq-native-ietf).
- aws-lc-rs 1.18.1 <- quinn-proto (quinn default `rustls-aws-lc-rs`), rustls (default provider feature) and rustls-webpki. So BOTH ring and aws-lc are compiled; the repo workspace sets `rustls` with `ring` but does not disable quinn/rustls defaults. The repo code uses the ring provider explicitly.
- quinn 0.11.9 <- realtime, moq-native-ietf, web-transport-quinn. quinn-proto 0.11.14 <- quinn only.
- Duplicates (`-d`, head): base64 0.22.1/0.23.1, getrandom 0.2.17/0.3.4, plus rand/rand_core families; ring has webpki 0.22.4 (old) via moq-native-ietf. Full output was captured in the session.

## Upgrade recommendations (SEPARATE; nothing changed; from crates.io API 2026-12-05)
| crate | pinned | latest |
|---|---|---|
| moq-transport | 0.16.2 (0.16.5 is in registry cache) | 0.17.1 |
| moq-native-ietf | 0.10.0 | 0.11.1 |
| web-transport-quinn | 0.11.12 | 0.14.0 |
| quinn | 0.11.9 (0.11.12 in cache) | 0.11.12 |
| rustls | 0.23.45 (0.23.46 in cache) | 0.23.48 stable (0.24.0-dev.3 pre-release) |
- Patch bumps (quinn 0.11.12, rustls 0.23.48) are low risk and take security/bug fixes; review changelogs before bumping.
- moq-transport/moq-native-ietf/web-transport are a coupled set (`web_transport::Session` type crosses crates); upgrade together and re-run all tests; wire version (`moqt-NN` ALPN) may change with 0.17.
- Consider dropping quinn's `rustls-aws-lc-rs` default feature to avoid compiling aws-lc (needs a Cargo.toml change; not done).
- `Cargo.toml:42` still says "IETF draft-14 branch" (stale: wire is `moqt-16`); REPORTED, not edited (Cargo.toml edits forbidden in this task).

## Blockers for an owned endpoint wrapper (construct `web_transport::Session` from a quinn connection we own)
Goal: own the `quinn::Connection` on both sides so the TLS exporter (and resumption/Retry policy) are reachable.
- moq-native `quic::Server`/`Client` keep `quinn::Endpoint` private (quic.rs:404, 574) and return only `web_transport::Session` (+`ConnInfo`); the exporter is unreachable. `web_transport::Session` wraps `quinn::Session` privately (quinn.rs:109-110).
- Feasible construction (all public):
  - Server: own `quinn::Endpoint::server(ServerConfig)` with `QuicServerConfig` from our rustls config (ALPN `[h3, moqt-16]`); `endpoint.accept()` -> `Incoming` (can call `retry()`/`may_retry()` or `accept_with` here); `conn = incoming.await`; keep `conn.clone()` (quinn::Connection is Arc-cloneable) for `export_keying_material`; then replicate `accept_session`: for `h3`, `web_transport_quinn::Request::accept(conn)`, check `request.protocols` contains `moqt-16`, `request.respond(ConnectResponse::OK.with_protocol("moqt-16"))`; for `moqt-16`, `web_transport_quinn::Session::raw(conn, Url, ConnectResponse::default())`. Convert with `web_transport::Session::from(session)` (public `From<web_transport_quinn::Session>`, quinn.rs:188). Alternatively use the `Deref<Target=quinn::Connection>` (session.rs:532) on the `web_transport_quinn::Session` before converting.
  - Client: own `quinn::Endpoint::client`, `ClientConfig::new(QuicClientConfig)` with our verifier and ALPN `[h3]` (or `moqt-16`), set `initial_dst_cid_provider` if wanted, `connect_with(...)`, clone the connection for the exporter, then `web_transport_quinn::Session::connect(conn, ConnectRequest::new(url).with_protocol("moqt-16"))` or `Session::raw(...)`, then `.into()`.
  - Hand off: `moq_transport::session::Session::connect_with_session_id(session, SessionId, mlog_path, Transport)` (client) and `Session::accept_with_session_id(...)` (server); `SessionId` from the CID/our id. These take `web_transport::Session`, so the wrapper integrates with unchanged moq-transport.
- moq-native internals to bypass/duplicate: `Endpoint::new` (TLS ALPN list, `KeyLogFile`, `build_transport_config`, qlog, socket wrapper, bind_smart dual-stack), `Server::accept`/`accept_session` (incl. the CONNECT/protocol negotiation logic and `ConnInfo`), `Client::connect` (DNS, CID capture, WT CONNECT). `build_transport_config` is private, so the 10 s idle / 4 s keepalive / BBR / no-MTUD settings must be copied.
- New direct dependency: `web-transport-quinn` (for `Request`, `Session::raw/connect`, `proto::ConnectRequest/Response`); already in Cargo.lock at 0.11.12 and must match the version moq-native uses (types cross the boundary). Also `web-transport-proto` types via re-export `web_transport_quinn::proto`.
- Open risk: the owned wrapper must keep exactly one WebTransport session per connection (see Multi-session) and must pin the same `web-transport-quinn` version as `web-transport`'s `From` impl.

## Stale-wording fixes made
- `crates/realtime/src/admission.rs` module comment: client chooses the initial DCID; challenge is NOT a freshness guarantee; v2 replaces it.
- `ARCHITECTURE.md`, `PROTOCOL.md`: draft-14 wording replaced with `moqt-16` via ALPN / WebTransport; no full-compliance claim.
- NOT edited: `Cargo.toml:42` comment ("draft-14 branch").
