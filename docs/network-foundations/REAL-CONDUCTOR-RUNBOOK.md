# Real-conductor verification runbook (disposable)

This runs the RC-1..RC-11 matrix of `REAL-CONDUCTOR-VERIFICATION-PLAN.md` on a hosted GitHub runner, against
real Holochain 0.7.0 conductors, and measures the release-profile publisher RSS. It must never be run on a
developer or QA host: it starts conductors, lair keystores and admin websockets, which is the surface under study.

## What is where
| Item | Path |
|---|---|
| Workflow | `.github/workflows/ci-admission-v2-verify.yml` (push to `verify/admission-v2-real-conductor`, or `workflow_dispatch`; no `pull_request`, no schedule) |
| Tests | `crates/holochain-e2e/tests/admission_v2_real_conductor.rs` (one `#[tokio::test]` per RC id; fixtures from `tests/common/mod.rs`, but the conductors install the COMMITTED `dna/workdir/moq_directory.dna` bundle, never a runner-rebuilt wasm; first run showed a rebuilt wasm has a different DnaHash) |
| Codex CI scripts (byte-identical) | `scripts/ci/install-holochain-linux.sh` (pinned SHA-256 Holochain 0.7.0), `verify-dna-artifacts.sh`, `verify-supply-chain-pins.sh`, `validate-workflows.py`, `run-screenshare-with-backtrace.sh` |
| Codex source | ref `origin/fix/sprint35-browser-qa-readiness` at commit `239a3b4ea799af4554cbdbe9e6e857d1f3558f09` ("test: restore cross-conductor readiness before browser media QA"); the action pins (`actions/checkout`, `actions/cache`) and `RUST_TOOLCHAIN=1.99.0` come from its `ci-holochain-e2e.yml` |
| Release measurement | `crates/realtime/tests/nf_h6_measure.rs` driven by `docs/network-foundations/nf-h6-measure.sh` |

## Run steps
1. Create the throw-away branch from the reviewed integration SHA plus this commit (merge, not rebase):
   `git merge <integration-sha>` into `verify/admission-v2-real-conductor`. Keep every addition in new files.
2. Push it non-force. The push triggers the workflow (it does nothing on any other branch). Or run `workflow_dispatch`.
3. Steps the job runs, in order: record SHA, install build deps and the pinned toolchain, install SHA-256-verified
   Holochain, `verify-dna-artifacts.sh` (RC-1 prerequisite: artifact sha256 + exact DnaHash for the directory and social
   DNAs), run the RC test binary with `--test-threads=1` (each test starts its own disposable conductors), then the
   release-profile NF-H6 hold measurement.
4. Read the job summary (see below), then DELETE the branch.

## Reading the result
* Every RC test prints exactly one line `RC-n PASS|FAIL|EXPECTED-EXPOSURE detail` (stdout, stderr, and appended to the
  file `RC_RESULTS_FILE`, which the job copies to the summary).
* `PASS`: the asserted property held. `FAIL`: it did not (the test also panics, except RC-9 which prints its actual
  outcome and does not panic). `EXPECTED-EXPOSURE`: a known weakness reproduced as predicted: RC-3 (Carol can read the
  allow-list, F-05) and RC-8 (a second local client with only the admin port gets a valid proof as the victim, F05
  section 1). These are not defects of the run; they are the documented exposure, now observed. RC-8 printing FAIL
  means the exposure did NOT reproduce, which would be news.
* RC-10 prints facts (validation accepted or rejected, what each agent sees, local enforcement, revocation, restart,
  Live-to-Live list change). It is not a privacy claim.
* The "Tested commit" block of the summary records `git rev-parse HEAD`, `GITHUB_SHA`, ref, event and runner image.
  The tested code SHA is the merged integration SHA (the second parent of the verification merge), so quote both.
* The release section prints, per `MALLOC_ARENA_MAX` setting, the per-wave server RSS, baseline, recovered RSS, heap in
  use/free and RSS after `malloc_trim`; the debug-build reference is in `NF-H-TRANSPORT-NOTES.md`. These are MEASURED on the
  runner only.

## What the job does NOT cover
* Not a security audit of Holochain, lair or the hosted runner; conductors use sweettest defaults on loopback.
* No NAT, relay, WAN latency, packet loss or real browsers; no physical camera or microphone; no Windows run.
* RC-7 stops a conductor with the sweettest API (a clean shutdown), not a crash or a network partition.
* RC-9 uses the credential `functions` list the client library exposes; it does not test Holochain's capability
  grants set by other means.
* RC-10 does not change any DNA and does not test a schema change; it records facts about the current DNA only.
* The RC publisher is the library's `MoqLivePublication` driven by test code with a synthetic 30 ms object stream;
  AV1/Opus media paths and the screenshare application are covered by the existing e2e binaries, not re-run here.
* One-shot timing assertions use bounded polls; a heavily loaded runner may need a rerun, and a rerun is recorded as such.
* Nothing is uploaded: no artifacts, keys, secrets or logs leave the runner except the job summary and step logs.
