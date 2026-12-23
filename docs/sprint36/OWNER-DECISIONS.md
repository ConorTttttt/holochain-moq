# Phase 1: owner decision record

Status of every item: **PROPOSED**. Nothing here is implemented unless it says so, and nothing here authorises a change to a wire
convention, a DNA or a pin. Evidence is in [PHASE1-STABILISATION.md](PHASE1-STABILISATION.md).

| # | Decision | Recommendation | Needs a DNA change | Needs a wire change |
|---|---|---|---|---|
| 1 | Signer budget | Keep the fair-share model for isolated testing only | No | No |
| 2 | Audio and video | One endpoint, one admission, two tracks; implement after 5 | No | New track name |
| 3 | Allowlists | Keep the disclosure; design private lists before internet-wide use | Yes, for the private design | Yes |
| 4 | App credential | Split into three credentials and revoke them on exit | No | No |
| 5 | Session namespaces | One namespace per session, published in the existing record | No | New namespace value |
| 6 | Windows pin | Pin the point release 1.0.22, not the rolling file: see [LIBSODIUM-WINDOWS-PIN.md](LIBSODIUM-WINDOWS-PIN.md) | No | No |
| 7 | Holochain upgrade | Approve an assessment only | To be assessed | To be assessed |
| 8 | Viewer that is too far behind | Disconnect it at a fixed limit | No | No |

## 1. Signer budget

**Proposal.** Accept the model already on this branch, provisionally, for isolated testing. The approved ceilings (per session 8 and 240,
per publisher and session 8 and 120, per process 64 and 960; per minute and per hour) did not change.

**Verified limits.** Three simulated hours against the real budget code. The victim asks for one signature a minute, which is its full
guarantee; hostile sessions sign as fast as they are let.

| Load | Victim refused |
|---|---|
| 7 hostile sessions, all start patterns tested | 0 of 180 |
| 8 hostile sessions | 135 of 180 |
| 9 or 12 hostile sessions | 135 of 180 |

| Honest busy sessions (172 signatures an hour each) | Refused |
|---|---|
| 4 | 0 of 2,060 |
| 5 | 235 of 2,575 (9 %) |
| 6 | 570 of 3,090 (18 %) |

So the protection ends exactly where designed: **eight sessions in total, 60 signatures an hour each**. Beyond that a legitimate session
fails visibly, three times out of four in the worst case. A refusal is typed and never bypasses a cap. The budget is per process, so a
second process on the same machine has its own. Tests in `admission.rs` pin both sides of the limit.

**Revisit before** a viewer may watch more than eight private sessions an hour, or before untrusted publishers on the internet.
Options then: a per-session guarantee that shrinks with the number of active sessions, or a higher process ceiling. Both change an
approved budget.

## 2. One authenticated endpoint, separate tracks

**Proposal.** Option B of [the architecture note](../network-foundations/AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md): video on
`Session.track`, audio on `<Session.track>.audio`, in the same namespace, under one admission.

**Order.** Decide 5 first. With today's constant namespace an audio track would inherit the "session B shown as session A" problem.

**Compatibility.** An old viewer never asks for the audio track. A new viewer on an old publisher must report "no audio" and keep the
video; today a failed subscribe ends the whole session, so this is a condition for implementation.

## 3. Allowlists

**Now.** The share form says that the list is public. "Private" means access-controlled, not hidden: who is invited, by whom and when
can be read by every member of the network, permanently. That text must stay.

**Proposal for a separate design**, to be finished before internet-wide use:

| Option | Hides invitees from the network | Cost |
|---|---|---|
| A. The publisher keeps the list locally; the record only says "restricted" | Yes | The viewer cannot tell in advance whether it is invited. The record type needs a new state: today `allowed = None` means public, so old viewers and publishers must fail closed. DNA change |
| B. A, plus an invitation sent directly to each invitee | Yes, but contact between two agents may be observable | New message, delivery while the invitee is offline, revocation |
| C. Salted hashes of agent keys in the record | No: agent keys are public, so anyone who knows the salt can test all of them | Rejected |

A is the smallest useful step. Admission already happens at the publisher, so enforcement does not depend on the public list.
No option hides that a session exists, its publisher, times or addresses. Old entries stay readable whatever is chosen.

## 4. App credentials: least privilege

**Today.** `connect_zome_caller` in `hdk-bridge` (and the same code in `social.rs`) asks for a credential with `functions: None`, which
Holochain turns into a grant for all functions of the cell. Each start writes one more grant to the source chain. None is revoked.

**Finding.** Listing "the functions the app uses" in one credential gains almost nothing: the bridge calls all 11 functions of the
directory coordinator and all 15 of the social one. The gain comes from splitting.

| Credential | Functions | Held by |
|---|---|---|
| Read | `get_session`, `list_live_sessions`, `get_peer`, `get_endpoint_advertisements`, `get_stream`, `list_streams` | Always |
| Publish | `publish_session`, `publish_endpoint`, `publish_endpoint_advertisement`, `create_stream` | Only while sharing |
| Sign | `sign_admission_proof` | Only the admission signer |

The social cell splits the same way into six reads and nine writes.

**Plan.** (1) Pass `GrantedFunctions::Listed` with the split above; `ConductorConfig` and the public methods stay as they are.
(2) Create the grants with `grant_zome_call_capability` directly, so that the bridge knows each action hash and can use a tag of its own
that includes an instance id, and revoke them on a clean exit. The helper used today hides the hash and gives every program that uses
the client library the same tag, so "revoke older grants" would cut off a second running instance. Leftovers of a crashed instance may
only be revoked when that instance is known to be gone.
(3) Test on a real conductor that a read credential cannot sign or publish, that revocation works, and that a restart leaves one set.
(4) Holochain 0.7.0 has a defect here: `ListCapabilityGrants` with `include_revoked: false` always returns nothing (fixed upstream in
0.7.1), and revoking one grant also invalidates others with identical content (fixed in 0.7.2). Ask with `true` and filter. (5) Before (2), check how `ClientAgentSigner` picks a credential: it stores one per cell, so three credentials need three signers
or a small signer of our own.

**What it does not solve.** Whoever reaches the conductor's admin port can grant themselves everything. Against that only host isolation
helps: a dedicated OS user, or an admin port that other users of the machine cannot reach. The origin check stops browsers, not programs.
Steps (1) and (3) need no DNA change and can be one small pull request.

## 5. One namespace per session

**Problem.** Every share uses the namespace `screenshare` and the track `screen`. A viewer that reconnects to ended session A can be
served the publisher's next public session B, and the UI still says A. Admission stops this for private B (the proof names the session)
but not for public B, which asks for no proof.

**Finding.** `Session` already carries `namespace` and `track`, viewers already subscribe to the values in the record
(`session_stream` in `crates/screenshare`), and validation only requires them to be non-empty. So no DNA or record change is needed:
only the publisher chooses another value, `screenshare/<session id>`.

| Publisher | Viewer | Result |
|---|---|---|
| Old | Old or new | As today. The mix-up remains until the publisher upgrades |
| New | Old | Works: the viewer uses the value in the record. **To be confirmed by a test with an old build** |
| New | New | A viewer of A asks for `screenshare/A`, which B does not offer, and is refused |

**Migration.** None for stored data. Sessions already published keep their old value until they end; the record's namespace may not
change during a session. Roll out publisher first; no flag day.

**To settle before implementation.** The viewer must treat "namespace not offered" as "this session has ended" and not retry until its
deadline. Code and tests that use the constants must read the record instead. The namespace is a label, not authentication: a dishonest
publisher can still serve anything it likes under its own identity.

**Alternative rejected.** Sending the session id in a public admission message: that is a new wire message and breaks old viewers.

## 6. Windows pin

The evidence and the proposed value are in [LIBSODIUM-WINDOWS-PIN.md](LIBSODIUM-WINDOWS-PIN.md). The workflow still has the old pin and
stops until the owner authorises a new one.

## 7. New: a Holochain upgrade assessment

Not one of the six, but found while explaining the E2E failures. The workspace pins Holochain 0.7.0; 0.7.3 is current. Upstream's change
log lists fixes after 0.7.0 that matter here: forged chain-closing actions, entries from the network not checked against their hash,
validation receipts not verified, and, from reading its source, messages lost when two nodes connect to each other at once (kitsune2 0.5.4). 0.7.1 also has
breaking changes: grants already on a source chain can no longer be read and must be issued again, which affects decision 4. An upgrade changes the protected `Cargo.lock` and may affect DNA compatibility, so it is not started.
It would **not** fix the known-peers defect behind the restart failure in the stabilisation report; that file is the same in
kitsune2 0.5.4 and should be reported upstream.
**Recommendation:** approve a separate compatibility assessment before any use outside an isolated test.

## 8. New: a limit for viewers that fall too far behind

A connected viewer that accepts no more streams makes the publisher keep the whole stream in memory (evidence in the stabilisation report).

| Option | Effect | Cost |
|---|---|---|
| A. The publisher counts what waits for each viewer and closes that connection at a limit | Bounded memory | A new limit, chosen by the owner. `moq-transport` does not show its waiting tasks, so the publisher must track each session's payloads itself; data already in QUIC's send buffer is not counted |
| B. A bounded `moq-transport`, from upstream or a fork | Old groups could be dropped without a disconnect | Changes the protected `Cargo.lock`; a fork must be maintained |

**Recommendation:** A as a safety net, limited by **bytes and age**, not by number of groups: each audio packet is a group, so 64 groups
can be a third of a second. First proposal: 16 MiB or 10 s behind, to be confirmed by measurement. Report the defect upstream for B.

**To settle.** An honest viewer on a link that is too slow would be disconnected again and again, and on a private stream each return
costs a signature. It must end in a visible "connection too slow", not in a loop. The close must never look like an admission refusal.
