# Sprint 3.6 integration status

For the subsequent merge of #16 and #20, see the [consolidated baseline](CONSOLIDATED.md).

Status: **PROVISIONAL**. This branch is an isolated integration candidate, not a release or
physical-QA candidate. It does not attach live audio to production publication or watch paths.

## Published starting points verified

| PR | Branch | Verified head |
|---:|---|---|
| #7 | `integration/sprint25-alpha2-convergence` | `e169df221b27079c4ff5f46eff2bb683bab0021c` |
| #8 | `integration/sprint3-browser-audio-foundation` | `516fafa273fca0c25f2fcda9c96298e6b2cc9c1b` |
| #10 | `fix/sprint3-ci-activation` | `f02869110963fffa3b5fd037e1b0990706c743d6` |
| #13 | `feat/sprint3-live-audiovisual-integration` | `6c11b5f18755dfbb0622c902d1e48f50ad27a5e5` |
| #16 | `fix/network-admission-v2` | `5139eb4bcbbf2565e156408d82f3bccb961d1d4f` |
| #17 | `fix/sprint35-windows-display-fixture` | `9eb0d9d1b45f36926ea7dfa44c74cad65b0108c1` |
| #18 | `fix/sprint35-browser-qa-readiness` | `239a3b4ea799af4554cbdbe9e6e857d1f3558f09` |

Claude identifies `e8d2a2a0d72221c86c2a6dcc77705930fd6f32cc` as the reviewed 3.6A integration
code SHA. The published `5139eb4` commit adds documentation only: `git diff e8d2a2a..5139eb4 --
crates` is empty. This candidate uses the exact published `5139eb4` head so the 3.6A report,
handoff and real-conductor plan are present.

## Candidate ancestry

Created from #7 and merged the exact PR heads in this order:

1. #10 CI recovery — merge `5c007b2`.
2. #17 Windows fixture — merge `20907a1`.
3. #18 browser readiness — merge `5391f21`.
4. #8 browser audio — merge `e70a17a`.
5. #13 A/V controls and deterministic fixtures — merge `e4842cf`.
6. #16 networking 3.6A — merge `bb53d4f`.
7. Codex reconnect classification — `e07277870073d391b1f61a0a3544622ec026ad14`, merged as `61393e0`.
8. Browser socket watch-lifecycle correction — `4d44ef22dbebb7a8720f728d3073575c2ac77cec`.

The original branches and PRs remain unchanged. This candidate is based on #7 for independent
verification; it does not merge any PR into its published parent. The separate lead checkpoint
and report are published at [PR #19](https://github.com/ConorTttttt/holochain-moq/pull/19),
head `a8655ac0e61d3e4fe53192bca670c314327bc38b`.

## Corrections in this candidate

`crates/node/src/reconnect.rs` now classifies typed setup causes. Authentication rejection,
unsupported peer versions, cancellation and existing terminal admission refusal stop retrying.
Transport unavailability and admission timeout remain within the existing bounded attempt and
elapsed-time limits. A pin mismatch gets at most one retry, with endpoint discovery repeated.
Claude's jitter, capped admission-close backoff, receive-limit terminal handling, admission-age
expiry handling and proof/session rules are retained. The direct-first transport path can still
try its relay inside one `try_once` before this outer classification sees a terminal setup cause.
The narrowly approved correction now keeps typed direct authentication/admission rejection,
revocation, unsupported-version and cancellation errors terminal before relay fallback. Retryable
connectivity and setup-timeout errors retain the prior separately pinned relay fallback. A final
relay failure cannot replace a terminal direct cause; a retryable relay failure also preserves a
direct pin mismatch for the reconnect owner's one-time endpoint re-resolution. A terminal relay
decision takes precedence over that retryable direct pin mismatch. A successful relay remains
eligible after a pin mismatch and is verified against its own identity. The change is limited to
`crates/node/src/node.rs`; no relay behavior was added. Unit tests cover terminal classification,
direct-error precedence, pin-mismatch retry precedence, terminal-relay precedence, and retryable
fallback selection. Existing
real-QUIC relay fallback tests cover undialable and certificate-mismatch direct endpoints. These new
tests have not yet run; Claude security review is required before acceptance.

Ending an application watch now retires its browser watch identity, advances both browser socket
generations and signals the active audio and video sockets to close. The close signal is biased
ahead of queue drain and app-lock waits. Video liveness checks no longer send a close-without-code
before the 4001 watch-ended close, the finalizer emits one close frame, and replacement sockets keep
the 4009 supersession result. On successful bounded graceful shutdown, the same watch finalizer
retires the token and cancels sockets. Focused loopback tests allow frames already buffered before
stop and require explicit 4001 close codes for leave, shutdown, and authenticated audio/video stop.
They have **not** been run on the final candidate commit.

## Secure audio discovery gate

The current `Session` record contains one namespace and one track. Existing
`EndpointAdvertisement` records identify a Holochain agent and a transport endpoint, and the
directory can return multiple endpoints, but the advertisement has no session or track scope.
Thus a second signed endpoint proves the same agent advertised that endpoint; it does not by itself
bind it to this broadcast's audio track. The new `MoqLivePublication` API publishes one track per
endpoint and one admission per connection. The handoff permits sharing a single `AccessControl`
between separate publications, but does not define an authenticated session-to-audio-endpoint
association.

Do not attach or discover production Opus on this basis. Claude and Codex must jointly select and
review a session-bound association carried by an already authenticated path, or propose a durable
schema change for separate human approval. Multi-track publication would change Claude-owned
`crates/realtime` interfaces and also needs joint review. No unsigned inference, endpoint naming
convention, admission-v1 fallback or DNA change is introduced here.

Production audio capture, Opus publication, admitted audio subscription, browser bridge attachment,
shared cancellation token, audio/video generation fencing, and shared timeline alignment remain
unimplemented on this candidate pending that contract. Existing video and video-only behavior is
preserved by the corrections above; integrated verification has not run.

The network APIs `MoqSubscribeNode::connect_with_cancel` and
`MoqSubscribeNode::subscribe_with_cancel` are present in the reviewed #16 source, but the current
app route through `RealtimeNode` and `ReconnectingSubscriber` still invokes legacy `connect` and
`subscribe` wrappers. Watch end currently cancels app-web media sockets and drops/ends the encoded
video watch path; cancellation has not yet been explicitly threaded through QUIC setup, endpoint
dial, signer wait, and admission wait. Do not mark native subscription cancellation complete.

## Acceptance evidence and open risks

| Check | Result |
|---|---|
| Exact PR heads and ancestry | PASS — GitHub PR metadata and fetched refs |
| Networking code through `e8d2a2a` unchanged at `5139eb4` | PASS — source diff empty |
| Protected `dna/`, `dnas/`, `crates/protocol/` unchanged from #7 | PASS — no candidate diff |
| Formatting and `git diff --check` for lifecycle edit | PASS — static only |
| Reconnect unit tests | NOT RUN — available RAM 1.5 GiB; swap 4.0 GiB used |
| app-web watch-stop and graceful-shutdown close-code tests | NOT RUN — same host resource limit |
| `node.rs` direct-error precedence tests | NOT RUN — added after the currently running CI SHA |
| Integrated Linux, Windows, Holochain and browser workflows | RUNNING on published head `dc4a90c`; browser result is FAIL overall (Firefox verified-follow timeout), Chromium PASS; see workflow runs below |
| Actual browser decoded/audible Opus and timeline skew | HARDWARE REQUIRED — not attached |

Candidate hosted workflows at `dc4a90c41d11c8d000ce5ccee04c95a7b39416e6` (these runs predate the
`node.rs` correction): Fast [47795203643](https://github.com/ConorTttttt/holochain-moq/actions/runs/47795203643),
Windows [47795203642](https://github.com/ConorTttttt/holochain-moq/actions/runs/47795203642),
Holochain [47795203631](https://github.com/ConorTttttt/holochain-moq/actions/runs/47795203631),
Browser [47795203772](https://github.com/ConorTttttt/holochain-moq/actions/runs/47795203772).
At the latest poll Windows had passed, Fast and Holochain were still running, and Firefox's sole
failure was cross-conductor verified follow timeout; Chromium passed the full browser suite. No
results from this SHA substitute for CI on the corrected commit.

Fresh read-only review at `8f952a873bbe3ac26d739500adb26bb523d19a8a` found one verified Medium issue
in `RealtimeNode::connect_direct_first_among`: direct terminal setup failures could be masked by a
later relay error. The user approved a narrow one-file correction and tests; candidate commit
`d5cb1ac` passed a fresh Codex static review of the terminal/transient precedence matrix. Claude's
independent security review and final-SHA hosted tests remain required.

A separate application-lifecycle review at `d5cb1ac` found a Medium close-code race in
`video_ws.rs` and a test that did not account for frames already buffered at stop. The candidate now
rechecks cancellation around app-lock wait, sends a single watch-ended close, and uses the shared
watch finalizer during graceful shutdown. The regression test drains pre-stop buffered frames and
checks for code 4001. This correction is not yet tested or independently re-reviewed.

Independent review found no Critical or High issue. Reviewers did not run tests or builds. Exact
review limitations and findings are recorded in `.codex-state/SPRINT-STATE.md` and
`.codex-state/CLAUDE-COORDINATION.md`.

Historical unresolved failures remain: A/V reconnect test instability, social DNA restart
`get_links` timeout, cross-conductor directory discovery, and the unexplained screenshare E2E
SIGSEGV. Passing reruns are not root-cause evidence. PR #18's public-session discovery and the
second-tab renewal issue also remain acceptance concerns. Claude's real-conductor plan is not
executed. F-05, signer-oracle exposure, residual diagnostic redaction, release-profile memory,
renewal-window behavior and internet exposure remain gated as described by PR #16.

## Resources and protected environments

The agreed build lock is `/mnt/holochain/build-cache/shared-build.lock`. The file exists. Codex
adopts `flock /mnt/holochain/build-cache/shared-build.lock` for substantial cargo work, with
`CARGO_BUILD_JOBS=2`, `CARGO_TARGET_DIR=/mnt/holochain/build-cache/codex-sprint3/target`, and
`TMPDIR=/mnt/holochain/build-cache/codex-sprint3/tmp`. At the last resource snapshot, 1.5 GiB RAM
was available, swap was effectively full, `/tmp` was 80% used, and no Cargo build was active. No
local compile was started. GitHub-hosted checks are preferred. Frozen physical QA #6 and existing
conductors were not touched.

## Next acceptance steps

1. Jointly decide authenticated audio endpoint association and verify browser-tab renewal
   ownership before production attachment.
2. Resolve the Medium direct-to-relay terminal-error masking finding with Claude; assign the
   smallest `node.rs` change and review owner before changing that shared transport path.
3. Run the focused reconnect and app-web lifecycle tests under hosted CI, then the full workflow
   matrix on the same candidate SHA.
4. Continue root-cause work on the retained failures; do not convert passing reruns into closure.
5. Only then attach audio to the production publisher/watch lifecycle and perform fresh independent
   application, audiovisual and security reviews before physical acceptance.
