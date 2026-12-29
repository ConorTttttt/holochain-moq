# Realtime social integration plan

## 1. Isolated contract

The dependency-free Rust prototype under `prototypes/realtime-social/` is outside the product workspace. It implements trusted admission input, bounded fanout, session and connection fencing, publisher-stamped sender and role, submission sequence, rate and timeout enforcement, deduplicated presence, moderation, policy refresh and teardown. No sockets, browser routes, conductor sessions, DNA revisions or Cargo dependencies are added.

Run from the topic worktree:

```sh
export TMPDIR=/mnt/holochain/build-cache/codex-sprint3/tmp
build_dir="$(mktemp -d "$TMPDIR/realtime-social.XXXXXX")"
rustc --edition 2024 --test -D warnings prototypes/realtime-social/lib.rs -o "$build_dir/social-tests"
"$build_dir/social-tests"
rustfmt --check --edition 2024 prototypes/realtime-social/lib.rs
```

Linux Rust 1.99.0 passed all 11 deterministic tests and the formatting check. Compilation took approximately 0.21 s and tests 0.01 s. These tests used synthetic identifiers and trusted adapter inputs. Production serialization, transport and Holochain verification are **NOT RUN** for the prototype.

## 2. Admission and durable authority adapter

**Gate** Review the actual NF-1/NF-2 implementation with the networking owner before choosing any production interface.

- Use an in-process verified connection handle with publication ID, proven agent, current publisher policy and a cancellable transport generation. The application observes verified register, policy-change and disconnect events. The adapter serializes policy updates, verified attaches and command dispatch. Keep anonymous public-media access distinct from authenticated social eligibility.
- Load a complete publisher-owned durable moderation snapshot before opening chat. Use existing coordinator read and write functions on the control plane. Serialize snapshot reads with publisher-originated durable updates, track the authoritative revision, and reject outdated or incomplete results. A local live revocation applies immediately even if a subsequent durable update fails. Future integration must define a bounded refresh and fail-closed behavior on uncertainty.
- Register a single social handle per authenticated transport context. The prototype models distinct legitimate connections separately. A duplicate registration callback for the same transport context must be idempotent at the adapter boundary. Propagate published transport revocation into social before any additional social service. Consume returned handles from bans and session end and cancel their readers, writers and underlying access as appropriate to the reviewed publisher lifecycle.
- Keep Holochain calls off each media, chat and presence event path. A ban that also ends media requires a reviewed transport access transition, including a usable revocation path for authenticated public sessions. Until the combined transition is verified, leave social production integration disabled.

**Acceptance** Prove current verified identities for public and private social and refuse cross-session connections. Exercise ban vs reconnect interleavings and duplicate callbacks. Count protected media and social objects for refused or stale access. Check that both original DNA hashes, the public media contract and originating broadcaster identity remain intact.

## 3. Wire codec and transport binding

- Put binary bounds before parsing, process typed events in the session's serialized application state, map errors to fixed wire tokens, and avoid awaiting network while mutating shared state. Derive monotonic event time from a single publisher timeline. Establish a bounded fair ingress dispatcher for control and invalid frames. Keep slow-mode and flood escalation as explicit policy design items before production enablement.
- Cap delivery at one staged batch of at most 64 events or one staged snapshot of at most 200 messages per reader. Bound writer time, cancel stale generation output and preserve ordered deltas after an atomic snapshot. Nonblocking producers fence overflowing readers and require a fresh snapshot before more deltas. Publish coalesced presence independently from paced chat output.
- Validate closed and reopened generation behavior, queue bounds, unreadable clients, active deletion across queue overflow and live revocation between encode and write. Exercise normal client resync and snapshot abort on cancellation or stale membership. Protect media deadlines during chat floods and limit cumulative in-flight snapshot memory separately from retained state.

**Acceptance** Use deterministic golden frames, malformed-frame guard tests, serialized snapshot/delta tests and disposable two-conductor E2E on GitHub-hosted runners. Record actual bytes, bounded write duration, and first failing job results.

## 4. Browser bridge and rollout

- Introduce watch-scoped chat only after the reviewed adapter exists. Use the same Host/Origin guard and pre-upgrade owner credential as the current watch media path. Never accept sender identity or role from browser JSON. Verify active watch, session and generation at attach and dispatch. Avoid an independent heartbeat that keeps a dropped watch alive.
- Give chat a bounded rendering model, clear controls for moderator actions, a reconnecting/resync indication and an explicit definition of authenticated viewer count. Test live history, private watch rejection, invalid ownership, refresh, duplicate tabs, stale generation, presence pacing, blocked/rate-limited UI and cleanup at publisher end.
- Review public/anonymous compatibility and abuse outcomes independently before enabling chat. Keep private relays out of this rollout. Require CI and security review before deploying any application/transport feature.

[Protocol and limits](REALTIME-SOCIAL-PROTOCOL.md) · [Threat model](REALTIME-SOCIAL-THREAT-MODEL.md)
