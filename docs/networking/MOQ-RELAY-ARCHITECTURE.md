# MoQ Relay Architecture

Status: PROPOSED, not implemented. **Initial scope: public streams only (owner decision).** A relay is an ordinary MoQ endpoint with no Holochain dependency in the data path. Security gating is in NETWORK-THREAT-MODEL.md and PRIVATE-RELAY-SECURITY.md. Implementation choice (option A: own relay on pinned moq-transport 0.16.2) and alternatives are in INTERNET-STREAMING-ARCHITECTURE.md §5. Feasibility of option A is **unverified**: library message support is not relay support, and OQ-1/OQ-5 are open.

## 1. Roles and identity
- Relay identity = TLS cert fingerprint (same scheme as peers) plus optional Ed25519 relay key signing its advertisement. Certificates currently regenerate each run (audit); a relay needs a persistent certificate to be useful, which is a change for the relay crate only.
- Operator identity = DHT author of the advertisement. Authorship gives no authority or trustworthiness.
- Authorisation follows D-1 (ADMISSION-V2-SPEC.md §11): publisher-issued short-lived capabilities and an issuer certificate; the relay never calls Holochain. For public streams only the publisher side is needed (issuer certificate + derived namespace + proof of possession); viewers are anonymous. Viewer capabilities are for later restricted modes and are not part of the initial release.
- Clients reach the relay as the repo's nodes do today: ALPN `h3`, WebTransport CONNECT carrying protocol `moqt-16` [SV `crates/realtime/src/path.rs:44`].

## 2. Flows
```
Publisher registration                      Viewer subscription
 P ==QUIC(pinned relay fp)==> R              V ==QUIC(pinned relay fp)==> R
 P: SETUP                                     V: SETUP
 P: issuer certificate + proof (role 0x03)    V: anonymous (public streams only)
 R: verify sig, claim, policy, quota          R: admit; gate cache + keyframe fwd (R-10)
 P: PUBLISH_NAMESPACE ns                      V: SUBSCRIBE ns/track
 P: objects (video, audio, control) ==> R     R: latest group from cache, then live
 R: one upstream per track, N downstream      V: keyframe request on reverse track,
                                                 R coalesces upstream
```
Namespace: derived from the root key and session id (`hm2/<hex SHA-256(...)>`, ADMISSION-V2-SPEC.md §11), so only the root holder can claim it and it does not reveal the AgentPubKey. This replaces the earlier `holochain-moq/<stream_id>/<agent_b64>` proposal.

## 3. Fanout, backpressure, bounds
Proposed defaults mirror the repo's per-subscriber limits (256 objects, 32 MiB, drop-oldest; subscribe.rs:426-524). **Numbers for caps are placeholders to be set by benchmark (R-06); no figures are claimed.**
- One upstream subscription per track; downstream queues independent; a slow viewer never stalls ingress or other viewers.
- Cached latest complete group per track, bounded, plus a **global** cache cap across namespaces.
- Under pressure drop video groups before audio (Opus PLC covers bounded gaps).
- Separate small pool with a short deadline for connections not yet admitted (F-06); per-IP, per-/64, per-agent caps; QUIC Retry under load [config unverified].
- Unsubscribe upstream after a grace period when downstream count reaches zero.
- Per-downstream keyframe request limits, coalesced per upstream interval.
- Relay never trusts object timestamps or group ids for its own state.

## 4. Health, multiple relays, failover
- Health = successful handshake plus MoQ setup (no Holochain call). Clients keep in-memory failure counters with exponential cooldown.
- A publisher may register with up to K=2 relays (active-active); group ids come from the publisher so they match across relays. No relay-to-relay protocol in v1.
- Failover: viewer reconnects through S3 to the next relay, waits for a group boundary, requests a keyframe (existing recovery path). Reconnect jitter must not be derived solely from session_id (R-06). Failover for private sessions is only to relays the publisher delegated.
- Scale: BANDWIDTH-AND-SCALABILITY.md. At E=2 edges the survivor of one failure holds about 1000 of 1024 sessions, so edge count needs headroom.

## 5. Abuse resistance
Publishing needs a namespace claim plus operator policy (open with quota, allowlist of agent keys, or token if the dependency supports it, OQ-5). Quotas: bitrate, tracks, namespaces per agent. Management/metrics endpoints are authenticated and not co-hosted with a conductor admin (R-12). Read draft-englishm-moq-relay-dos before finalising limits.

## 6. Acceptance criteria (for a future implementation)
1. A relay fans out one upstream to N downstream viewers with per-viewer drop-oldest and no ingress stall under a slow viewer.
2. An unadmitted session receives zero objects including cached ones.
3. A non-owner namespace claim is refused.
4. Memory stays under budget during a handshake flood while admitted viewers keep receiving.
5. Zero Holochain calls during relayed delivery and recovery.
6. Relay restart: publisher and viewers recover within the 22 s establish bound, with no manual intervention.
Numbers in these criteria are to be set after measurement.

## 7. Existing relay implementations and reuse (research pass 2; FETCHED/SV unless marked)
| Option | Evidence | Verdict |
|---|---|---|
| A. Own relay on pinned moq-transport 0.16.2 | pinned crate exposes `serve::{Tracks,TracksWriter,TracksReader}` and `session::{Publisher,Subscriber}` [SV]; same wire as our nodes (h3 + `moqt-16`) | recommended for NF-4; forwarding feasibility UV until the spike |
| B. cloudflare/moq-rs `moq-relay-ietf` | 0.8.1 (2026-11-10), MIT OR Apache-2.0, depends on moq-transport ^0.17 and moq-native-ietf ^0.11 [F crates.io]; repo says draft-18 only; includes moq-api (Redis-backed origin coordination) and optional CAT support | not a dependency now: needs an upgrade pair (moq-transport 0.17 + moq-native-ietf 0.11) with unknown wire effect; Redis/HTTP coordination conflicts with "no mandatory central infrastructure"; auth hook shape UV |
| C. moq-dev/moq `moq-relay` | 0.17.19 (2026-12-02) [F]; moq-lite native, IETF compatibility with unnamed draft; JWT auth; clustering; `moq-e2ee` crate | interop target only; draft/ALPN UV |
| D. Upgrade moq-transport (0.16.5 / 0.17.x) | 0.16.5 exists in local registry; 0.17.x declared draft unknown | separate reviewed task (OD-7); NF-0 reports first |
| rvoip-moq-relay | draft-19 fork inside an unrelated project | not recommended |
Cloudflare's hosted relay supports drafts 14/16/18 [F] but is a service, not a dependency, and would also be a central operator.

## 8. Object extensions and token parsing in the pinned crate (SV)
- Subgroup and fetch objects carry `extension_headers` on the wire (`data/subgroup.rs:243-266`, `data/fetch.rs:55`); non-normal-status objects must not carry them (`subgroup.rs:294,347`). Whether the high-level publish API can set them is UV.
- The crate knows AUTHORIZATION_TOKEN (0x03) and MAX_AUTH_TOKEN_CACHE_SIZE (0x04) parameters and the `MalformedAuthToken`/`ExpiredAuthToken` error codes (`setup/param_types.rs:10-11`, `message/params.rs:14`, `message/request_error.rs:20-21`) but contains no token parsing. Whether token bytes are exposed to application code is UV.
- draft-ietf-moq-c4m-02 (CAT for MOQT; Informational; expires 2027-05-06 [F]) maps naturally to publisher-issued capabilities (issuer key, namespace/track claims, expiry, optional key binding). The capability format in ADMISSION-V2-SPEC.md §11 is a compact custom envelope; adopting CAT would need a CBOR/COSE dependency (fastly `common-access-token` 0.7.1 or Cloudflare's alpha `cat-token`; compatibility UV). Decision OD-6.
