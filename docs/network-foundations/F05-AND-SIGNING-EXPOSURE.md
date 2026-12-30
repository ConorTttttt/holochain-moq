# NF-H8: signing-oracle exposure and F-05 (allowlist visible in the DHT)

Status: read-only analysis by an independent security reviewer agent, reviewed by the lead.
Nothing here was executed. CODE-READ = read in committed code at the cited location. INFERRED =
reasoning from code or library behaviour, not confirmed by a test. No DNA, coordinator or
dependency change was made, and the DNA hashes are untouched. The reviewer did not itself confirm
the worktree HEAD.

## 1. Local signing oracle

- The coordinator function `sign_admission_proof` signs `ADMISSION_CONTEXT_v1 || session_id ||
  challenge(32) || own_agent_raw` with the cell's agent key and accepts any 32 bytes
  (CODE-READ `dna/coordinator/src/lib.rs:333-350`, `crates/protocol/src/admission.rs:43,176-187`).
- `hdk-bridge` requests signing credentials from the admin websocket with `functions: None` and
  attaches an app interface with the fixed Origin `holochain-moq-hdk-bridge`
  (CODE-READ `crates/hdk-bridge/src/lib.rs:155,189-222`). That `None` grants all coordinator
  functions is INFERRED from holochain_client behaviour. An Origin string is not authentication.
- The admin port defaults to `127.0.0.1:4444`; app-web only checks the address is loopback
  (CODE-READ `crates/app-web/src/main.rs:64-65,137-140`).
- The app-web HTTP API does not expose raw signing. `POST /api/watch` takes only a `session_id`;
  endpoint and fingerprint come from the DHT and the signer is this process's own agent
  (CODE-READ `routes/watch.rs:39-69`, `main.rs:157-170`, `routes/mod.rs:589-652`). A header-less
  local request passes the guard (CODE-READ `guard.rs:17-18,166-167`), so a local attacker can make
  the victim join a session of the attacker's choosing, revealing the victim's agent key and IP to
  that publisher.
- INFERRED: any local process that can reach the admin port can issue its own credentials, call
  the function, and be admitted as the victim to any private session that lists the victim. The
  attacker opens its own pinned connection, reads the exporter, computes the v2 binding with the
  victim's agent, and asks the victim's conductor to sign it. The v2 binding stops forwarding or
  replay by a third party; it does not stop a holder of the oracle who builds the TLS channel.
  The inputs (session id, namespace, pinned fingerprint) are public in the DHT.
- Limits: domain separation prevents zome-call signatures or other contexts. Compromise of admin
  access already allows authoring records as the agent, so the oracle mainly matters on shared hosts.

Mitigations achievable without a DNA hash change (INFERRED that coordinator zomes are outside the
DnaHash; must be verified on a real conductor before relying on it): dedicated OS user and no
shared host; restrictive conductor admin `allowed_origins`; request only the minimum `functions`;
app-web per-launch secret, Host check and user consent before joining a new session (protects the
HTTP API only, not a direct conductor caller); optionally have the coordinator hash the binding
preimage itself, which narrows but does not remove impersonation and changes the zome input shape
(the new type must stay out of `crates/protocol`).

## 2. F-05: allowlist stored in the DHT

- `Session.allowed: Option<Vec<AgentPubKeyB64>>` is stored in clear in `SessionRecord`
  (CODE-READ `crates/protocol/src/session.rs:96-97`, `dna/integrity/src/lib.rs:71-84`).
- Every version is linked from the `sessions` and `session.<id>` anchors (CODE-READ
  `dna/coordinator/src/lib.rs:266-285`); no entry type is private (`integrity:77-84`).
- The membrane is open (`genesis_self_check` always Valid, `integrity:106-109`), so, INFERRED, any
  agent that installs the DNA, and every DHT authority, can read every version including ended and
  superseded ones. Update and Delete are rejected (CODE-READ `integrity:235-246`): disclosure is
  permanent.
- The publisher enforces access from a local in-memory set but also republishes the list
  (CODE-READ `crates/screenshare/src/lib.rs:139-200,250,323-324,342`).
- Same record also exposes publisher, title, namespace, track, lease times, endpoint IPs and
  certificate fingerprints. The social DNA's follow/moderator/ban graph is public with an open
  membrane (CODE-READ `dnas/moq_social/integrity/src/lib.rs:37-48,113-115`).
- Side observation (INFERRED, unverified): `supersedes` requires `allowed` unchanged for
  Live-to-Live (`session.rs:304-311`), so a republished list may not replace the old one for readers.

Threat: any network member, including passive readers, can learn who is invited to whose private
sessions, target invitees, and correlate with IPs. Retroactive and not removable.

## 3. Options and compatibility

| Option | DNA hash change | Notes |
|---|---|---|
| Publish `allowed: Some(vec![])` and keep the real list local | No (INFERRED) | Publisher still enforces; invitees' discovery UI would show "not allowed"; already-published lists stay readable forever. Needs product and UX approval, and a check of `supersedes` behaviour. |
| New `Session` shape / private marker or commitment, private entries, membrane proof, or separate private-session DNA | Yes | New network: old and new peers do not discover each other, source chains do not carry over, all users migrate. Salted-hash commitments with a public salt are brute-forceable against the enumerable agent set; real privacy needs a secret salt delivered off the DHT or no list in the DHT. |
| Coordinator input change for signing | No (INFERRED) | Breaks older signers; must fail closed. |

Within an open DNA the architecture cannot hide that a session exists, who publishes it, or the
publisher's endpoints. No privacy guarantee beyond that is made or implied. No migration is
proposed without separate approval.

## 4. Real-conductor verification (OUTSTANDING)

Needed: two or three conductors; agent keys against cell IDs (spec R17 `local_agent` vs
`agent_initial_pubkey`, still unverified); a SessionRecord read by a non-allowlisted agent before
and after any fix; discovery; end-to-end private admission v2 through the zome signer; revocation;
source-chain compatibility and DNA hash before/after; a negative test showing a second local
process with admin access obtains a valid proof. Not run on this shared host: it would run
conductors, lair keystores and ports beside physical QA and Codex, and expose the very admin
interface under study. Requires an isolated or hosted runner and approval.

## 5. Real-conductor results (Sprint 3.6, hosted run 47848521228 at `b237c49`)

Executed on disposable hosted conductors (see `REAL-CONDUCTOR-RESULTS.md`). This section replaces the INFERRED statements above where it is specific.
- F-05 CONFIRMED (RC-3): a non-allow-listed agent reads the full allowlist of a private session.
- Signing oracle CONFIRMED (RC-8): a second local client holding only Bob's admin port got a valid proof and was admitted as Bob.
- Restricted credentials WORK (RC-9): credentials limited to `sign_admission_proof` sign but are refused for other zome functions. They do not help against a holder of admin access.
- Empty allowlist (RC-10), facts only: validation accepts `allowed: Some(vec![])`; the publisher still enforces its local list; revocation works; a restarted publisher reloading the empty DHT list admits nobody because nothing persists the real list. No privacy claim follows. Needs local custody and persistence, an out-of-band invitation channel and UX for "not listed in discovery". No DNA hash change was made or proposed.
- Spec R17 (cell agent equals bridge `local_agent` equals app initial agent equals signer agent) holds on real conductors (RC-2). DNA hashes and cell identities were unchanged through a full lifecycle (RC-1, RC-11).

## 6. Outcome (2026-12-29)

The owner approved the empty-list option of section 3. New private sessions publish `allowed: Some(vec![])`; the publisher keeps the real
list. Lists published by older versions stay readable. See decision 3 in [OWNER-DECISIONS.md](../sprint36/OWNER-DECISIONS.md).
