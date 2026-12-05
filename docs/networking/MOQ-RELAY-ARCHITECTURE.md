# MoQ Relay Architecture

Status: PROPOSED, not implemented. A relay is an ordinary MoQ endpoint with no Holochain dependency in the data path. Security gating is in NETWORK-THREAT-MODEL.md and PRIVATE-RELAY-SECURITY.md. Implementation choice (option A: own relay on pinned moq-transport 0.16.2) and alternatives are in INTERNET-STREAMING-ARCHITECTURE.md §5. Feasibility of option A is **unverified**: library message support is not relay support, and OQ-1/OQ-5 are open.

## 1. Roles and identity
- Relay identity = TLS cert fingerprint (same scheme as peers) plus optional Ed25519 relay key signing its advertisement. Certificates currently regenerate each run (audit); a relay needs a persistent certificate to be useful, which is a change for the relay crate only.
- Operator identity = DHT author of the advertisement. Authorship gives no authority or trustworthiness.
- Publisher→relay and viewer→relay authentication use relay-bound contexts (PRIVATE-RELAY-SECURITY.md §3), never the direct-mode context.

## 2. Flows
```
Publisher registration                      Viewer subscription
 P ==QUIC(pinned relay fp)==> R              V ==QUIC(pinned relay fp)==> R
 P: SETUP                                     V: SETUP
 P: relay-bound proof + namespace claim       V: relay-bound proof (private only)
 R: verify sig, claim, policy, quota          R: admit; gate cache + keyframe fwd (R-10)
 P: PUBLISH_NAMESPACE ns                      V: SUBSCRIBE ns/track
 P: objects (video, audio, control) ==> R     R: latest group from cache, then live
 R: one upstream per track, N downstream      V: keyframe request on reverse track,
                                                 R coalesces upstream
```
Namespace for public streams: `holochain-moq/<stream_id>/<publisher_agent_b64>`, key must match the claim. Private sessions use opaque namespaces (R-09).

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
