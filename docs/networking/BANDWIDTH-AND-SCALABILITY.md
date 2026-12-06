# Bandwidth and Scalability

**All figures are estimates. No measurements exist in this round.** Labels: [R] repo-derived, [A] assumption, [C] computed from [R]+[A]. No relay server exists; relay rows model a hypothetical forwarding relay that does not re-encode (A9: forwarding delay unknown, taken as 0).

## 1. Inputs
| Item | Value | Source |
|---|---|---|
| Subscriber cap | 1024 per publication [R] | crates/realtime/src/live.rs:513 |
| Subscriber queue | 256 objects drop-oldest, 32 MiB budget [R] | crates/realtime/src/subscribe.rs:430,440 |
| Encoder | one AV1 encoder per publication, shared [R] | CLAUDE.md |
| Default profile | 1280x720 @ 15 fps [R] | docs/STREAMING-QUALITY-BENCHMARK-RUNBOOK.md:23; crates/app-web/src/stream_config.rs:30-32 |
| Other profiles | 640x360@15; 720p@30 [R] | runbook :22,:24 |
| Keyframe interval | 5 frames = 333 ms [R] | stream_config.rs:33 |
| Opus | 32 kbps, ladder to 8 kbps [R] | crates/audio-adapt/src/lib.rs:375,392 |
| Video adaptation | global on the shared encoder [R] | crates/video-adapt/src/lib.rs:106-118 |
| Slow-viewer staleness | 358-384 objects, measured only at 500 objects/s [R] | docs/SLOW-SUBSCRIBER-ANALYSIS.md §2 |

Assumptions: A1 video 1.5 Mbps at 720p15 (no measured bitrate); A2 5% wire overhead; A3 keyframe = 6x delta (37.5 kB key, 6.25 kB delta, 62.5 kB per 5-frame GOP); A4 15 video + 50 audio objects/s; A5 256 KiB per healthy connection; A6 a relay has the same 1024 cap; A7 at most 500 viewers per edge relay; A8 RTT 20 ms regional, 150 ms intercontinental; A9 relay forwarding delay 0 (unknown).

## 2. Formulas
per_viewer = (B + Ba) x o = (1.5 + 0.032) x 1.05 = 1.609 Mbps.
Direct: publisher upload = N x per_viewer; connections = N <= 1024.
Single relay: publisher upload = per_viewer; relay egress = N x per_viewer; connections N+1.
Multi-relay: edges E = ceil(N/500); one mid relay if E > 1; publisher upload = per_viewer; mid egress = E x per_viewer.
Encode CPU is flat in N (one encoder); its absolute cost is unmeasured. Forced keyframe burst = N x 37.5 kB (keyframe is sent on the shared track to all subscribers).

## 3. Main table [C]
| N | Direct | Single relay | Multi-relay |
|---|---|---|---|
| 1 | 1.6 Mbps, 1 conn | pub 1.6; relay 1.6/1.6 | same as single |
| 10 | 16.1 Mbps | pub 1.6; relay 1.6 in / 16.1 out | same as single |
| 100 | 161 Mbps | pub 1.6; relay 161 out | same as single |
| 1000 | 1.61 Gbps (just under cap) | pub 1.6; relay 1.61 Gbps out | E=2 + 1 mid; mid egress 3.2 Mbps; edge egress 805 Mbps each |
| 10000 | **infeasible** (cap 1024, about 1.65 Gbps) | **infeasible** (A6; would be 16.1 Gbps) | E=20 + 1 mid; mid egress 32 Mbps; edge 805 Mbps each |

Memory: healthy viewers 0.25 MiB, 2.5 MiB, 25 MiB, 250 MiB, 2.5 GiB at N = 1..10000 (spread across edges). A slow viewer adds about 3.2 MB (up to about 9.6 MB all-keyframe). Count cap binds before the byte budget unless the average object exceeds 131 kB.

## 4. Latency and recovery [C]
- Added latency: direct RTT/2 (10 ms regional, 75 ms intercontinental); single relay +1 hop; two-tier +2 hops (+10 to +20 ms regional), plus unknown forwarding delay.
- Slow-viewer worst staleness per hop: (256+~100)/15 = 23.7 s video, 356/50 = 7.1 s audio. The ~100 in-flight term was measured only at 500 objects/s.
- Forced keyframe: 37.5 MB at N=1000 (drains about 0.19 s at 1.6 Gbps). Publisher coalesces requests so N lossy viewers cause one keyframe; requests are not retried, so a lost one waits for the next periodic keyframe (<= 333 ms default). With relays, requests must be coalesced per tier.
- Relay failure: an edge with 500 viewers triggers 500 simultaneous reconnects (rediscovery, handshake, setup, admission; private streams read the allowlist per connection, 5 s auth timeout). With E=2 the survivor reaches 1000 of 1024 sessions. A mid relay failure drops all edges; plan a standby. Rejoin burst 500 x 37.5 kB = 18.75 MB unless the relay caches the latest group. Reconnect backoff and jitter values were not read.
- Certificates regenerate each run, so a restarted relay needs re-advertisement and a new pin.

## 5. Sensitivity [C]
Bitrate x viewers (sender egress, Mbps): B=0.5: 5.6 / 55.9 / 559 / 5586 at N=10/100/1000/10000; B=1.5: 16.1 / 161 / 1609 / 16086; B=3.0: 31.8 / 318 / 3184 / 31836; B=6.0: 63.3 / 633 / 6334 / 63336.
Max direct viewers by uplink (10/50/100 Mbps): B=0.5: 17/89/179; B=1.5: 6/31/62; B=3.0: 3/15/31; B=6.0: 1/7/15. Direct fanout is bandwidth-bound long before the 1024 cap on a residential uplink.
Keyframe interval (5/15/30/75 frames): average bitrate 1.50 / 1.00 / 0.875 / 0.80 Mbps; keyframe byte share 60% / 30% / 17% / 7.5%; worst recovery wait 0.33 / 1 / 2 / 5 s. Longer intervals save up to 47% egress and slow join and recovery. The runbook (:41) plans a measured sweep to replace A3.
Queue depth Q = 64 / 128 / 256 / 512: video staleness 4.3 / 8.5 / 17.1 / 34.1 s; audio 1.3 / 2.6 / 5.1 / 10.2 s; slow-viewer memory 0.8 / 1.6 / 3.2 / 6.4 MB.

## 6. Hard breakpoints
1. 1024 sessions per publication [R].
2. Residential uplink: about 6, 31, 62 viewers at 10, 50, 100 Mbps.
3. Edge NIC: 500 viewers is about 805 Mbps, so at least 1 Gbps.
4. Edge failover at E=2 leaves 24 spare sessions.
5. 10000 viewers needs at least 10 relays at the cap; 20 gives headroom.
6. Adaptation is global on the shared encoder, so one slow viewer may degrade quality for all (inferred, not tested).

## 7. Reproduction (not executed)
```python
import math
B, BA, O = 1.5, 0.032, 1.05
PV = (B + BA) * O
CAP, EDGE = 1024, 500
KEY, DELTA = 37.5, 6.25   # kB
for n in (1, 10, 100, 1000, 10000):
    e = max(1, math.ceil(n / EDGE))
    print(n, f"direct={n*PV:.1f}Mbps ok={n<=CAP}", f"edges={e} edge_egress={min(n,EDGE)*PV:.0f}Mbps",
          f"mid_egress={e*PV:.1f}Mbps key_burst={n*KEY/1000:.3f}MB")
for u in (10, 50, 100): print("uplink", u, int(u // PV))
for k in (5, 15, 30, 75):
    kb = KEY + (k-1)*DELTA
    print("keyint", k, f"{kb/k*15*8/1000:.3f}Mbps", f"{KEY/kb:.1%}")
for q in (64, 128, 256, 512): print("Q", q, f"{q/15:.1f}s {q/50:.1f}s {q*12.5/1000:.1f}MB")
```

## 8. Measurements needed before any claim
Actual per-profile bitrate and keyframe/delta sizes (replaces A1, A3); object-to-group mapping; per-connection memory/CPU at 100/500/1024 sessions; egress CPU ceiling; behaviour at the 1025th connection and whether the cap is per publication or per process; staleness at realistic object rates; end-to-end keyframe recovery latency; reconnect-storm behaviour; relay forwarding delay and keyframe caching; real inter-region RTT/loss; whether one slow viewer degrades all through global adaptation.
