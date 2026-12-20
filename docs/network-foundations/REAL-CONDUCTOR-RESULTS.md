# Real-conductor verification results (Sprint 3.6)

Disposable branch `verify/admission-v2-real-conductor` (retained until reviewed). Hosted GitHub Actions, `ubuntu-24.04`,
pinned Holochain 0.7.0 binaries (SHA-256 checked by Codex's `scripts/ci/install-holochain-linux.sh`, source commit
`239a3b4ea799af4554cbdbe9e6e857d1f3558f09`), read-only token, no secrets, loopback only, fresh agents and cells per test.
No existing conductor, physical QA installation, main or PR parent was touched.

## Runs (all kept; the first two are failures and are part of the evidence)
| Run | Tested SHA | Result | Note |
|---|---|---|---|
| [47793505655](https://github.com/ConorTttttt/holochain-moq/actions/runs/47793505655) | `7908d66` (code `e8d2a2a`) | FAILED: RC-1 FAIL, RC-2..11 as below | RC tests rebuilt the DNA wasm on the runner, so RC-1 saw `uhC0kHzTbIBsr...` |
| [47843277698](https://github.com/ConorTttttt/holochain-moq/actions/runs/47843277698) | `a9e72b2` (code `0501c8d`) | FAILED: RC-1 FAIL again, same hash | The commit meant to fix this (`2cf9382`) only reformatted the file; a subagent's report that RC tests now used the committed bundle was WRONG and was accepted without checking the file. Caught by comparing the hash and reading the test source. |
| [47848521228](https://github.com/ConorTttttt/holochain-moq/actions/runs/47848521228) | `b237c49` (integration code `0e60714`) | SUCCESS: 11 passed, 0 failed | RC tests load the committed `dna/workdir/moq_directory.dna` as is |

The release-profile measurement step and `verify-dna-artifacts.sh` passed in all three runs. The final run took 1079 s for the RC binary.

## RC results at the final run (b237c49)
| ID | Result | What it shows |
|---|---|---|
| RC-1 | PASS | Directory DnaHash `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` on 3 conductors, identical before and after a lifecycle. The social DNA hash and artifact sha256 are checked by `verify-dna-artifacts.sh` (passed). |
| RC-2 | PASS | Cell agent equals the bridge `local_agent` equals the app's initial agent equals the signer's agent (spec R17 closed on real conductors). |
| RC-3 | EXPECTED-EXPOSURE | A non-allow-listed agent reads the private session record including the full allowlist (F-05 confirmed). |
| RC-4 | PASS | Allow-listed viewer admitted through the real zome signer and receives media; non-listed viewer with a valid proof and a no-proof viewer receive nothing. |
| RC-5 | PASS | Revocation disconnected the viewer about 21 ms after `set_policy` (89 ms total); re-join refused. |
| RC-6 | PASS | Renewal through the real signer: 4 swaps, signer calls 5, longest media gap 32 ms. |
| RC-7 | PASS | Conductor stopped: old connection served 127 objects, then failed closed after 8.1 s with 4 bounded attempts. |
| RC-8 | EXPECTED-EXPOSURE | A second local client holding only Bob's admin port obtained a valid proof and was admitted as Bob. The signing oracle is real. |
| RC-9 | PASS | Credentials restricted to `sign_admission_proof` can sign but are refused for other zome functions (`BadCapGrant`). This limits a stolen app credential; it does NOT stop a holder of admin access, who can issue unrestricted credentials. |
| RC-10 | PASS (facts only) | `allowed: Some(vec![])` passes session validation; discovery shows an empty list to everyone; the publisher enforces its LOCAL list; revocation and re-join refusal work; a restarted publisher that reloads the DHT's empty list admits nobody (the real list is lost unless persisted locally, and nothing persists it); a Live-to-Live list change is accepted. NOT a privacy claim. |
| RC-11 | PASS | Cell ids, agent keys and installed apps identical before and after announce, admission and revocation on 3 disposable conductors. |

## Release-profile publisher memory (MEASURED, hosted runner, loopback, 50 held connections x 6 waves)
| Setting | Baseline RSS | After 6 waves | After `malloc_trim` | Final heap in use |
|---|---|---|---|---|
| default arenas | 8.7 MiB | 13.9 MiB | 11.8 MiB | 3.4 MiB |
| `MALLOC_ARENA_MAX=1` | 8.7 MiB | 12.8 MiB | 11.6 MiB | 3.5 MiB |
Alive tasks returned to 4 in both. Hold deadlines closed connections at 5.00-5.02 s. Runner size and load are not controlled, so treat these as one sample.

## Findings from this verification
1. DNA hash stability depends on shipping the committed artifact. Rebuilding the wasm on a different toolchain changes the DnaHash.
2. The signing oracle (RC-8) and F-05 (RC-3) are confirmed on real conductors.
3. Restricted signing credentials work (RC-9) but only help if admin access is not available to the attacker.
4. The empty-allowlist mitigation (RC-10) is feasible without a schema change but needs local allowlist custody and persistence, an out-of-band invitation channel and UX that tolerates "not listed" in discovery. None exist. No invitation-privacy claim is made.
5. Not run: multiple Holochain versions, Windows, real network paths between machines, relays.
