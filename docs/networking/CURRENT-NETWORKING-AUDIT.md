# Current Networking Audit

Commit audited: 64508d71b47f87fef64317ac9066e4241cfcf34c. Read-only; nothing was built, run or tested.
Evidence labels: **IMPL** code exists; **TEST-NAMED** a test exists but was NOT executed by this audit; **PROPOSED** docs only; **UNKNOWN**; **VERIFIED-LEAD** lead architect read the source directly.
Companion records: RESEARCH-SOURCES.md (external specs), OPEN-QUESTIONS.md.

## 1. Summary
The repo is a direct-first P2P streaming stack. Holochain provides discovery and metadata. Media goes over raw QUIC with MoQ. There is no relay server, no NAT traversal, no address discovery and no migration. Only LAN and reachable-public-address operation exists.

## 2. Evidence by area

### Holochain discovery (IMPL, TEST-NAMED)
- Coordinator `dna/coordinator/src/lib.rs`: publish_endpoint :71, publish_endpoint_advertisement :84, get_endpoint_advertisements :118, get_peer :137, create_stream :184, publish_session :266, list_live_sessions :319, sign_admission_proof :334.
- Integrity `dna/integrity/src/lib.rs`: entry types :77-84 (Peer, PeerEndpointEntry, StreamAdvertisement, SessionRecord); validate_entry :131-153 binds the claimed agent to the action author; Update/Delete rejected (~:241-244), so **no revocation or deletion**.
- Endpoint freshness `crates/protocol/src/advertisement.rs:74-134`; `crates/node/src/node.rs:141-159`.
- Bridge `crates/hdk-bridge/src/lib.rs` :74-225 (loopback app/admin websocket).
- Sessions `crates/protocol/src/session.rs` :140-312: metadata-only record with lease `expires_at`.

### TLS identity and QUIC (IMPL, TEST-NAMED)
- Identity = SHA-256 of full DER cert: `crates/realtime/src/identity.rs:26-31`. Pinned verifier :45-120 checks only the fingerprint (no chain, hostname or expiry). Client `subscribe.rs:89-111`: TLS 1.3, empty root store, no client auth.
- Certs regenerate on every run (`certs.rs:24-27`), so each restart needs a re-advertisement.
- Client binds `[::]:0` with IPv4 fallback (`subscribe.rs:113-139`). Server accepts any SocketAddr (`live.rs:228-248`).
- Blanket-trust path `subscribe.rs:72-79` is used only by tests.
- Media is raw QUIC through moq-native-ietf. Browser viewing uses a local WebSocket (`crates/app-web/src/video_ws.rs`), not WebTransport.

### Pinned MoQ stack (VERIFIED-LEAD)
- moq-native-ietf 0.10.0 `src/quic.rs:311-314` offers two ALPNs: web-transport-quinn and `moq_transport::setup::ALPN`.
- moq-transport 0.16.2 `src/setup/mod.rs:21-23`: ALPN = `moqt-16`, "draft-ietf-moq-transport-16". `setup/version.rs` constants: drafts 11, 12, 13, 14, 16.
- **Finding:** the workspace comment ("IETF draft-14 branch", Cargo.toml:42) and CLAUDE.md "draft-14" do not match the raw-QUIC ALPN, which is draft-16 (ALPN-only version negotiation). Which draft actually runs on the wire between two of our nodes was NOT empirically established. Needs a controlled check by the operator (OQ-1).
- Upstream is at draft-23; Cloudflare relay supports drafts 14/16/18. See RESEARCH-SOURCES.md.

### Publisher / subscriber (IMPL, TEST-NAMED)
- `crates/realtime/src/live.rs`: accept loop :268-401, MAX_SUBSCRIBER_SESSIONS 1024 :513, per-subscriber drop-oldest queue (capacity 256, 32 MiB budget) `subscribe.rs:426-524`.
- **No relay server exists.** "Relay" is only an endpoint kind (`crates/protocol/src/endpoint.rs:21-30`). `crates/node/tests/relay_fallback.rs` and `nat_relay_e2e.rs` treat a relay as a second ordinary QUIC server; no moq-relay is used. `RealtimeNode` is direct-first with relay fallback (`node.rs:238-337`, `select.rs`).

### Admission and sessions (IMPL, TEST-NAMED)
- Public: no admission (`live.rs:363`). Private: allowlist read fresh per connection (`live.rs:73,331`), 5 s auth timeout, refusal close code 0x4144.
- Proof: Ed25519 over the raw payload ADMISSION_CONTEXT ‖ session_id ‖ challenge ‖ agent key (not a hash of it; corrected per security review F-09), `crates/protocol/src/admission.rs:9-24,172-203`, sent on the reverse control track.
- **Challenge = SHA-256(QUIC connection ID), no transmitted nonce** (`crates/realtime/src/admission.rs:23-47`). Replay cache of 4096 per publication (`live.rs:76,91-101`). **Security review (NETWORK-THREAT-MODEL.md F-01): the connection id is chosen by the client, the proof has no verifier or channel binding, and the source comment claiming otherwise (`crates/realtime/src/admission.rs:36-47`) is wrong.**
- Documented limitation: transport and MoQ setup occur before admission (`admission.rs:59-62`).
- The proof binds no relay identity and no transport fingerprint. Forwarding through a relay is therefore not designed for.
- Lease renewal `crates/screenshare/src/lease.rs` (policy :58-135, loop :377-547) runs in the publisher process; a crash lets the lease expire.

### Recovery and reconnect (IMPL, TEST-NAMED)
- `crates/node/src/reconnect.rs`: transport loss yields a new session, with rediscovery per attempt, refusal not retried, 22 s establish bound. `crates/av-reconnect/src/lib.rs` composes the A/V halves.
- Keyframe recovery `live.rs:738-793`, `subscribe.rs:750-772`.

### NAT, address, multi-interface (largely NOT IMPLEMENTED)
- No STUN, ICE, UPnP, NAT-PMP, hole punching, QUIC address discovery, connection migration, multipath or address-change handling.
- Advertised address is the local bind address (`crates/screenshare/src/lib.rs:166-172`). `--media-advertise` exists (`crates/app-web/src/main.rs:84-119`) and is plumbed via `routes/share.rs:211`, so a manually configured public address is possible. Not traced end to end (OQ-4).

### Local control APIs (IMPL)
- app-web binds 127.0.0.1, enforced loopback (`main.rs:134-138`); admin 127.0.0.1:4444; media bind 127.0.0.1:4443. Host/Origin DNS-rebinding guard `crates/app-web/src/guard.rs`.

### Dependencies (Cargo.lock)
moq-transport 0.16.2, moq-native-ietf 0.10.0, quinn 0.11.9, quinn-proto 0.11.14, rustls 0.23.45, web-transport 0.10.9, hdk 0.7.0, holochain 0.7.0, holochain_client 0.9.0.
iroh 1.2.0, iroh-relay, netwatch, portmapper, igd-next are present in the lock only as Holochain transitive dependencies (`holochain_p2p` → `kitsune2_transport_iroh`). They are not part of the realtime path (VERIFIED-LEAD for iroh; others inferred).

## 3. Stale documentation
- `crates/node/src/directory.rs:27-31` says Holochain directory is blocked on wasm32.
- `crates/screenshare/src/lib.rs:101-104` says "no renewal", contradicting `lease.rs`.

## 4. Internet-wide gap list
1. No public address discovery or NAT traversal.
2. No relay server and no relay identity or auth.
3. No migration, multipath or address-change re-advertisement.
4. Ephemeral transport identity needs republish each run.
5. Admission challenge derived from QUIC connection ID, not channel-bound.
6. Setup precedes admission, so unauthorised peers get a transient session.
7. Admission proof carries no relay or transport binding.
8. No revocation or deletion of DHT entries.
9. Wire draft ambiguity (draft-14 claimed, draft-16 ALPN present).
10. Keyframe requests are not retried; recovery latency is known.

## 5. Not verified by this audit
No tests were executed; "TEST-NAMED" means only that a test exists. recovery.rs, app-web route list, the other docs (ARCHITECTURE.md, PROTOCOL.md) were not read in detail.
