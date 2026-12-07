# Sprint 3.6 secure audiovisual integration

**Blocked at Gate A2.** Establish the reviewed 3.5B head, exact ownership handoff and permission for Sprint 3.6 implementation. At preflight, Claude's `docs/network-foundations/AUDIOVISUAL-INTEGRATION-HANDOFF.md` was absent from #9 and #16. [Gate G1 evidence and residual risks](https://github.com/ConorTttttt/holochain-moq/blob/97bb839d8544e1c124fa745c8ec4c2cc2a298366/docs/network-foundations/GATE-G1-REPORT.md)

## Pin the lineage

1. Fetch and record the agreed exact SHAs. Start the isolated `integration/sprint36-secure-audiovisual` worktree at Alpha 2 `e169df221b27079c4ff5f46eff2bb683bab0021c`.
2. Bring in the reviewed #10 CI revision and separately accepted stacked follow-ups #17 (Windows fixture) and #18 (browser readiness). Diff the result against Alpha 2 for protected artifacts and policy.
3. Bring in the approved Claude revision descended from #16 `97bb839d8544e1c124fa745c8ec4c2cc2a298366`. Review the client/server readiness issue and the application reconnect contract before adding audio.
4. Bring in #8 at `516fafa273fca0c25f2fcda9c96298e6b2cc9c1b`, retaining both its audio module declarations and #16's identity, key-log and logging changes in `crates/app-web/src/main.rs`. A read-only three-way comparison of these exact heads auto-combined that file. Recheck it and the workflow triggers at the selected heads.
5. Bring in #13's increment above #8 at `6c11b5f18755dfbb0622c902d1e48f50ad27a5e5`. Use local merges of the pinned topic tips in the isolated candidate to preserve merge ancestry and record each resulting commit. Leave the existing PR bases and branches intact. Verify git ancestry and review the diff at each integration boundary.

The actual #8/#16 merge base is `674cc8faac1dbdd1c5a60f5a70f4a666725755a9`. PR #8 targets #7, whose later Alpha 2 report commit is on a parallel tip. Preserve both report commits by merging the exact pinned topics into the isolated candidate. No local candidate was created during planning. The direct incremental file intersection of #16 with #10, #13 and #15 was empty at the preflight heads. A clean file merge does not establish compatibility. [Branch inventory](BRANCH-CONSOLIDATION.md)

## Reproduce after the integration gate opens

Set `reviewed_ci_sha` and `reviewed_network_sha` to the approved full commit IDs. The latter must be the agreed Claude revision, with #16 compatibility and ownership recorded. These commands create only the isolated local candidate. Apply any other approved regression commits in recorded order before the networking merge.

```bash
set -e
git fetch --no-tags origin
git cat-file -e "${reviewed_ci_sha:?Set the approved CI revision}^{commit}"
git cat-file -e "${reviewed_network_sha:?Set the approved networking revision}^{commit}"
candidate=/mnt/holochain/moq-codex-sprint3/.codex-worktrees/sprint36-secure-av
git worktree add -b integration/sprint36-secure-audiovisual "$candidate" \
  e169df221b27079c4ff5f46eff2bb683bab0021c
git -C "$candidate" merge --no-ff "$reviewed_ci_sha"
git -C "$candidate" merge --no-ff "$reviewed_network_sha"
git -C "$candidate" merge --no-ff 516fafa273fca0c25f2fcda9c96298e6b2cc9c1b
git -C "$candidate" merge --no-ff 6c11b5f18755dfbb0622c902d1e48f50ad27a5e5
git -C "$candidate" diff --exit-code e169df221b27079c4ff5f46eff2bb683bab0021c -- dna dnas
git -C "$candidate" log --first-parent --format='%H %s'
```

Resolve any conflict by joint ownership and rerun the protected-file diff and artifact checks before adding application cancellation, then live Opus. Commit each correction independently and verify the resulting head in hosted CI.

## Application and networking handshake

- **Claude** owns `ClientEndpoint`/server endpoint, TLS pinning and key log guards, fresh exporter-bound admission, registry lifetime, revocation and reconnect close classification. `MoqLivePublication::bind_with_access_control` makes serving contingent on registration. `MoqSubscribeNode::with_admission_proof` takes a session and `AdmissionIdentity` constructed through `HolochainPeerDirectory::local_agent()` and its host-side signer. Pass the identity through `App::with_admission_identity`; preserve terminal `WatchError::IdentityRequired` before private dialing. Re-sign per connected transport. Reconcile raw/WebTransport close handling, policy transitions, and pending task cancellation with the agreed network owner.
- **Codex, after file handoff** owns application A/V and browser integration. First cancel the audio forwarder/writer on watch end, replacement, abandonment or admission revocation, including pre-config and blocked writes. Preserve authenticated /api/watch/audio, Origin/Host policy, the existing watch-scoped bearer offer and one audio socket per watch. Audio traffic never extends owner attendance. The existing frontend uses tab-scoped `sessionStorage` for same-tab refresh and server watch grants are memory-scoped. Confirm any broader memory-only browser requirement separately before changing refresh semantics.
- Have Claude approve the admitted optional media/config-track handle. `Sharer` remains the single share lifecycle owner and reuses native capture and Opus transport. Maintain video-only defaults, bounded queues, same publisher finalisation, and graceful audio loss where video stays healthy. `App::start_watch_encoded` extends the existing generation with an optional bounded encoded audio delivery interface. Expose config and packets from the same admitted session, reject stale deliveries, and keep `NoAudioTrack` meaningful. Keep both existing media wire formats.
- Derive alignment at the publisher from one capture clock with explicit video PTS and Opus sample-position provenance. Reset per generation and preserve explicitly unsynchronised playback when the evidence is absent. Instrument video-only, denied/pre-admission, revocation, reconnect, browser tab replacement, cancellation, and shutdown before live verification. [Detailed attachment and queue design](https://github.com/ConorTttttt/holochain-moq/blob/6c11b5f18755dfbb0622c902d1e48f50ad27a5e5/docs/sprint3/LIVE-AUDIO-INTEGRATION.md) · [Admission v2 specification](https://github.com/ConorTttttt/holochain-moq/blob/5c12cca01fc8cef1866f5564aa4f59ac9f1e864a/docs/networking/ADMISSION-V2-SPEC.md)

Require exact directory/social DNA hashes, native media compatibility, full hosted CI on the combined head, fail-closed mixed-version private tests, real browser AV1/Opus and AudioWorklet output, fresh independent acceptance, and separately authorized physical output/sync measurements. Keep frozen #6, identities, conductor services and active data intact.
