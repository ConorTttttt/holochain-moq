# Sprint 3.6 consolidated integration

The Phase 1 security closure and reliability results are in [PHASE1-STABILISATION.md](PHASE1-STABILISATION.md).

This draft is the baseline for media performance work. Keep release and physical QA gated on owner review. The earlier [candidate report](INTEGRATION-STATUS.md) describes #20 before consolidation.

## Ancestry and hosted evidence

Both upstream drafts target #7, `integration/sprint25-alpha2-convergence` at `e169df221b27079c4ff5f46eff2bb683bab0021c`. The consolidated branch targets the same base so the full CI matrix applies.

| Source | Verified head | GitHub Actions at that head |
| --- | --- | --- |
| [#20](https://github.com/ConorTttttt/holochain-moq/pull/20) | `6bd4edbc2c391ac9c448672658c19eaa3994cf28` | [Windows](https://github.com/ConorTttttt/holochain-moq/actions/runs/47812491024) and [Holochain E2E](https://github.com/ConorTttttt/holochain-moq/actions/runs/47812490875) passed. [Fast checks](https://github.com/ConorTttttt/holochain-moq/actions/runs/47812490835) and [browser QA](https://github.com/ConorTttttt/holochain-moq/actions/runs/47812490854) failed. |
| [#16](https://github.com/ConorTttttt/holochain-moq/pull/16) | `1fea06ce507f09d4e581a9cadc589d316eda5652` | No pull-request or push runs or commit statuses returned. The [separate real-conductor run](https://github.com/ConorTttttt/holochain-moq/actions/runs/47848521228) passed on `b237c49` with #16 code at `0e60714`. The last #16 commit only changed documentation. |

The sole merge base is `5139eb4bcbbf2565e156408d82f3bccb961d1d4f`. Merge `1fee94fd1e449acf640e15f4eaa67f4ffc6f7b2e` has #20 then #16 as parents. #20 contributed 31 unique commits, including #8 browser audio, #10 CI, #13 controls and fixtures, #17 Windows fixture and #18 browser readiness. #16 contributed six more commits covering renewal, signer budgets, receive accounting and handoff evidence. Only the reconnect imports conflicted. The merge retains typed terminal failures and one-time pin re-resolution alongside the budget checks. The relaxed signer budget in app-web applies to tests only.

## Compatibility

The trees under `dna/`, `dnas/` and `crates/protocol/` match #7. The lockfile and protocol documentation match #20. Both inputs already require admission v2 for private peers on both ends. Keep the existing fail-closed behavior for v1. No migration, reinstall, new identity, data reset or repack is required. Confirm with `REQUIRE_HC=1 ./scripts/ci/verify-dna-artifacts.sh`.

| DNA | Verified DnaHash |
| --- | --- |
| Directory | `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` |
| Social | `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ` |

## Regression checks

- The unlimited viewer-memory control received zero objects on #20. The fixture now waits for the subscription before opening the subgroup. Three consecutive local runs passed all four cases with the original limits and assertions.
- Both browsers on #20 saw a persistent outgoing follow but no verified follower. The harness now exercises profile discovery before the reverse follow, as in the social E2E suite. Disposable QA conductors run frequent gossip rounds within the original 75-second deadline. The publisher must still verify the follower. This tests convergence on a local network with accelerated gossip.
- The hash verifier ignores the exact Holochain 0.7 stdout startup banner and compares the remaining output to the original pinned values. All artifact checksums, both hashes, both locked WASM checks, workflow policy and supply-chain pins passed.
- Static JavaScript tests (4), frontend tests (109), TypeScript and frontend production build passed.

## Follow-up on draft CI

- Local Chromium and Firefox passed all 18 two-conductor checks each, including verified follow, playback, interruption recovery, refresh, tab isolation and private admission. The locked all-target workspace check passed. These runs used fresh sandboxes and synthetic media.
- [Windows provisioning](https://github.com/ConorTttttt/holochain-moq/actions/runs/50671411809) rejected a changed stable ZIP. The archive signed on 19 December 2026 verified against the existing Minisign key. ZIP validation passed and the expected v143 static library contained 144 x86-64 objects. The workflow retains signature and digest enforcement with the reviewed SHA-256 `08b4a5cfc5e07000b36a159e072505e673b18511c7fe5cb56761d95b0d7c9270`. A future change to this upstream filename will require review again.
- A local watch-cycle test sampled draining tasks above its first cycle but within the warm-up count. The test now waits for the stricter first-cycle ceiling and passed five repetitions. The finite AV1 test now connects before encoding to keep sequence zero observable.
- Initial concurrent runs also saw a fast audio subscriber miss the SNR target and a reconnect fixture time out awaiting initial audio. All 59 focused audio, encoded-feed and reconnect tests passed with two harness threads and two default Tokio workers per runtime. The non-E2E CI step uses these bounds. The cause of the intermittent audio failures remains unconfirmed.

## Reproduction and open test findings

The serial app-web rerun passed 168/168. On the shared Linux host, the first complete non-E2E pass had eight failures including the encoded-feed ordering issue, early audio setup, graceful transport ends and a late renewal attempt. With the new concurrency settings, 831 passed, four failed and six were ignored. Other builds and suites overlapped these runs. Keep the following observations open even though each failed case passed alone.

| Test binary | Failure during the bounded run |
| --- | --- |
| audio_transport | Transport loss during the concealment-cap case |
| recovery_transport | Fast viewer requested a keyframe during slow-viewer overload |
| svt | One packet took 630 ms to reach handoff against a 60 ms bound |
| retention | RSS grew 249052 KiB over 400000 objects. Four separate reruns stayed below the original 20 MiB limit. |

Use the same test commands as the fast workflow on an otherwise idle runner.

```sh
RUST_TEST_THREADS=2 TOKIO_WORKER_THREADS=2 cargo test --locked --workspace --exclude holochain-moq-e2e --exclude holochain-moq-app-web --no-fail-fast
cargo test --locked -p holochain-moq-app-web -- --test-threads=1
```

The original Linux capture teardown test needed manual termination of an orphaned synthetic producer. Both capture and file decoder fixtures now spawn that producer directly. Both passed five repetitions each.

[Hosted Firefox](https://github.com/ConorTttttt/holochain-moq/actions/runs/50671828253) on `f6192e6` missed the first profile write while Chromium passed. The updated harness polls the disposable bootstrap more often and checks mutual peer addresses on both DNAs before social writes. Profile and follow assertions keep the existing deadlines. Both Chromium and Firefox passed all 19 checks locally with this change. Check the PR for hosted results at the latest commit.

## Clean run and hosted follow-up

With no other local builds or browser tests running, the same workspace command on `7c4ae0e` passed 835 tests with zero failures. The six ignored cases cover physical devices and the NF-H6 measurement harness. [Hosted browser QA](https://github.com/ConorTttttt/holochain-moq/actions/runs/50673059094) and [Windows](https://github.com/ConorTttttt/holochain-moq/actions/runs/50673059111) passed on that revision.

The [hosted Rust step](https://github.com/ConorTttttt/holochain-moq/actions/runs/50673059073) on the same revision timed out waiting for the viewer subscription. The memory fixture had independently spawned the namespace and session tasks, so an immediate subscription could arrive before registration. A biased select now polls namespace registration first. Three further runs of the four-case suite passed with CI concurrency. No production code or receive thresholds changed.

## Decisions before release

- Review the [network report](../network-foundations/SPRINT-3.6-REPORT.md) for process-wide and shared-path budget contention, stale loss deadlines, renewal fairness and remaining test gaps. Keep the historical reconnect, directory discovery, social restart and screenshare crash findings open pending root-cause evidence.
- Review [real-conductor findings](../network-foundations/REAL-CONDUCTOR-RESULTS.md) on allowlist visibility, local admin access to signing and diagnostic redaction before wider exposure.
- Decide [authenticated audio association](../network-foundations/AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md) and tab renewal ownership. Production Opus attachment, native cancellation and physical A/V quality and skew remain separate acceptance work.
