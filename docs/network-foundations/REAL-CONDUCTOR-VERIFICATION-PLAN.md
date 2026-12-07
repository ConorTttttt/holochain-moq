# Real-conductor verification plan (Sprint 3.6A Tasks 5 and 6)

Status: PLAN ONLY. Nothing in this document was executed. No conductor was started on the shared host.

## Why it is not run here
The shared host runs physical QA and Codex work. A real run needs conductors, lair keystores and an admin websocket,
which is the interface under study (see `F05-AND-SIGNING-EXPOSURE.md`). It must run on a disposable hosted runner.

## Available infrastructure (read from Codex branches, not executed by us)
- `.github/workflows/ci-holochain-e2e.yml` on `fix/sprint3-ci-activation` / `fix/sprint35-browser-qa-readiness`.
- `scripts/ci/install-holochain-linux.sh`: pinned Holochain 0.7.0 `hc` and `holochain` with SHA-256 checks.
- `scripts/ci/verify-dna-artifacts.sh`: exact artifact checksums and DNA hashes.
- Our branch `fix/network-admission-v2` has no workflow files, so hosted runs need a disposable test ref that combines
  Codex's CI files with our SHA. Creating and pushing it needs owner approval. It must not target main or any PR base.

## Proposed disposable verification ref
Branch `verify/admission-v2-real-conductor`, created from our reviewed SHA plus Codex's CI commit (merge, not rebase).
Push is non-force. It is deleted after the evidence is recorded. No secrets, read-only token, no deploy.

## Test matrix (all on disposable conductors, fresh agent keys, loopback)
| ID | Check | Pass criterion |
|---|---|---|
| RC-1 | DNA hashes before and after | directory `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`, social `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`, artifact sha256 as in `SPRINT-3.5B-REPORT.md` |
| RC-2 | Agent keys vs cell IDs (spec R17 `local_agent` vs `agent_initial_pubkey`) | identical to the conductor-reported agent |
| RC-3 | Private discovery | allowlisted agent discovers; a non-allowlisted agent can read the SessionRecord (F-05 expected, documents the leak) |
| RC-4 | End-to-end private admission v2 via the zome `sign_admission_proof` | admitted, media flows |
| RC-5 | Revocation via `set_policy` | closed `0x4144` within the close grace |
| RC-6 | Renewal at a short test age through the real signer | swap without gap; signer call count == swap count |
| RC-7 | Signer unavailable (conductor stopped) at renewal | old connection serves until expiry, then fails closed, bounded attempts |
| RC-8 | Signing oracle negative test: second local process with admin access obtains a valid proof as the victim | EXPECTED to succeed today; records the exposure |
| RC-9 | Minimum credentials: request signing credentials with `functions` restricted to `sign_admission_proof`; check that other zome calls fail | pass/fail recorded |
| RC-10 | F-05 empty-allowlist: publish `allowed: Some(vec![])`, keep real list local | see Task 6 section |
| RC-11 | Existing source chains and cell IDs unchanged | compare before/after on the disposable conductors only |

## Task 6: F-05 mitigation questions to answer with RC-10
1. Does the integrity `Session` validation accept `allowed = Some(vec![])` for a session the publisher treats as private? (read `dna/integrity`, `crates/protocol/src/session.rs`)
2. What do discovery and the invitation UX show for such a session? A viewer cannot learn from the DHT that they are invited.
3. What does an invitee need out of band (session id, namespace, fingerprint) and who delivers it? That channel is not in the DHT and is not designed.
4. Admission and revocation consequences: the publisher enforces from its local set only; a publisher restart loses it unless persisted locally.
5. `supersedes` behaviour for Live-to-Live updates (INFERRED unverified in the 3.5B notes).
Claims to avoid: "private invitation list". Already published lists stay readable forever; an empty list still shows that a session exists, who publishes it and its endpoints. If the answers require a schema change, a new DNA or a migration, produce a separate proposal for human approval.

## Approval needed
1. Permission to create and push the disposable verification ref (non-force) and to run the hosted workflow.
2. Codex agreement on which of their workflow files to reuse (a coordination step, not a code change).
