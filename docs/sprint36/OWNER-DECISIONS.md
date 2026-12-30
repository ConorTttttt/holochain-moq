# Phase 1: owner decision record

Status: **3, 4, 5, 6, 7 and 9 are approved and done. 2 is approved and implemented for the microphone, up to playing it in the browser; two real machines and computer sound are still to come. 8 was requested and is implemented; its limits need confirmation.** Every other item is **PROPOSED**.
Nothing here is implemented unless it says so, and nothing here authorises a change to a wire
convention, a DNA or a pin. Evidence is in [PHASE1-STABILISATION.md](PHASE1-STABILISATION.md).

| # | Decision | Recommendation | Needs a DNA change | Needs a wire change |
|---|---|---|---|---|
| 1 | Signer budget | Keep the fair-share model for isolated testing only | No | No |
| 2 | Audio and video | **APPROVED 2026-12-29, implemented for the microphone.** One endpoint, one admission, separate tracks; implement after 5. Two separate connections remain an option | No | New track names |
| 3 | Allowlists | **APPROVED 2026-12-29, implemented.** The list stays with the publisher; the record names nobody | No | No |
| 4 | App credential | **APPROVED 2026-12-30, implemented.** One credential per job, revoked on exit. Both DNAs rebuilt, so a new network | Yes | No |
| 5 | Session namespaces | **APPROVED 2026-12-29, implemented.** One namespace per session, published in the existing record; viewers check it | No | New namespace value |
| 6 | Windows pin | **APPROVED 2026-12-23, applied.** Point release 1.0.22: see [LIBSODIUM-WINDOWS-PIN.md](LIBSODIUM-WINDOWS-PIN.md) | No | No |
| 7 | Holochain upgrade | **APPROVED 2026-12-29, applied.** 0.7.3 with rebuilt DNAs, so a new network | Yes | Yes, in Holochain itself |
| 8 | Viewer that is too far behind | **Implemented as requested; confirm the limits** | No | No |
| 9 | Packet loss ends subscriptions | **Option A APPROVED 2026-12-29, applied.** Patched `moq-transport` 0.16.2 in `vendor/` | No | No for a patch, unknown for an upgrade |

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

**Decision (owner, 2026-12-29).** Start with one shared connection: option B of
[the architecture note](../network-foundations/AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md). Video stays on `Session.track` and audio goes on
`<Session.track>.audio`, in the same namespace, under one admission. `<Session.track>.audio-info` carries the audio format and the
audio/video sync point. `crates/realtime` can carry several tracks on one connection,
and `crates/audio-transport/src/info.rs` defines the names and the message. `Sharer::bind_with_sound` and
`watch_encoded_with_sound` in `crates/screenshare` publish and receive both. The CLI (`share --sound microphone`) and the React frontend
share the microphone, and the React frontend plays it.

**Why.** Viewers find both at the address they already have, one admission check and one revocation cover both, and both tracks reconnect
together. The cost is new multi-track code in `crates/realtime`, and that sound and picture both stop if the connection drops. They also
share one sending limit, so audio needs priority over video.

**Still an option: two separate connections** (option A of the note). Not rejected, only not first. Consider it again if sound must
continue when the video connection fails, or if tests show that video delays the sound on a shared connection. It would need:

- a way to tell a viewer which address carries the audio: a new convention or a DNA change;
- two admissions and two signatures for each viewer of a private session, both ended on revocation;
- matching the sound to the picture again whenever one of the two reconnects alone.

The comparison comes from reading the code. The tests in `crates/realtime/tests/shared_tracks.rs` cover the shared connection, not two
separate ones.

**Order.** Decide 5 first. With today's constant namespace an audio track would inherit the "session B shown as session A" problem.

**Compatibility.** An old viewer never asks for the audio track. A new viewer on an old publisher must report "no audio" and keep the
video: a missing track other than the first is reported as `TrackAbsent` and the video continues.

## 3. Allowlists

**Decision (owner, 2026-12-29), implemented.** The publisher keeps the list in its own process and publishes `allowed: Some([])`: private,
naming nobody. No DNA, record or message change. An earlier version of this section said that a DNA change was needed; it is not, because
the empty list is already valid (RC-10 in [REAL-CONDUCTOR-RESULTS.md](../network-foundations/REAL-CONDUCTOR-RESULTS.md)) and viewers
only read whether a list is present.

| Publisher | Viewer | Result |
|---|---|---|
| Old | Any | As before: the list is published, and stays readable |
| New | Old or new | Works: the viewer sees a private session and presents its proof. The publisher decides |

**What stays visible.** That a session exists, that it is private, its title, publisher, times, addresses and certificate fingerprint.
Lists published before this change can never be removed. An invited viewer who connects shows its key to the publisher only, but
someone who observes the network can see that the two addresses communicate.

**Consequences.** The record does not tell a viewer whether it is invited; no viewer showed that before either. The list lives as long as
the share: a restarted share is a new session and needs its list again, as before.

**Not decided: invitations.** Sending each invitee a direct invitation needs a separate design (new message, delivery while the invitee is
offline, revocation, observable contact). Salted hashes of agent keys in the record stay rejected: agent keys are public, so anyone who
knows the salt can test all of them.

## 4. App credentials: least privilege

**Decision (owner, 2026-12-30).** One credential per job, each created when it is first needed and kept until the program exits. The
publishing credential is not taken away after each share: that would spread credential handling over several crates and add two chain
records per share.

| Credential | Functions | Created |
|---|---|---|
| `directory-read` | `get_session`, `list_live_sessions`, `get_peer`, `get_endpoint_advertisements`, `get_stream`, `list_streams` | On connecting |
| `directory-publish` | `publish_session`, `publish_endpoint`, `publish_endpoint_advertisement`, `create_stream` | At the first of these calls |
| `directory-sign` | `sign_admission_proof` | At start in `app-web`, on `watch` in `screenshare` (`prepare_signing`), because of the publisher's 5 s admission deadline |
| `social-read` | The six `get_` functions | On connecting |
| `social-write` | The nine others | At the first of these calls |

**Implemented** in `crates/hdk-bridge/src/credentials.rs`. Each credential has its own connection, because `ClientAgentSigner` stores one
per cell. They share one app interface, which later starts reuse. Grants carry the tag `holochain-moq/v1/<credential>/<run id>`. The conductor's
text for a refused call contains the secret, so the bridge replaces it.

**Revoking.** `app-web`, `app` and `screenshare` revoke their credentials as the last step of a normal exit
(`HolochainPeerDirectory::close`). After a crash the next start does it: connecting revokes every grant with our tag from another run, and
leaves other programs' grants alone. That also cuts off a second copy that is still running. It gets `BadCapGrant` on its next call, creates
a new credential and repeats the call once; the conductor checks the grant before it runs the function, so nothing happens twice.

**DNA change (owner, 2026-12-30).** Revoking a grant writes a Delete record, and both DNAs refused every Delete, which the plan had missed.
They now accept the deletion of an agent's own capability grant and still refuse every other one. Both have new hashes: every installation
must be made again, and old data stays on the old network.

**Why revoking matters.** A stolen credential also works from another node of the network, without access to this machine
(`a_stolen_credential_works_from_another_node_until_it_is_revoked` in `crates/holochain-e2e/tests/social_dna.rs`).

**Limits.** A crashed run's credentials stay valid until the next start. Grants and revocations are permanent chain records whose
existence, not content, is public. The conductor reads all grants ever made on each call, revoked ones too.

**What it does not solve.** Whoever reaches the conductor's admin port can grant themselves everything. A dedicated OS user is not enough,
because every local user can connect to a loopback port; it also takes a firewall rule per user, a container or a virtual machine. The
origin check stops browsers, not programs.

## 5. One namespace per session

**Problem.** Every share uses the namespace `screenshare` and the track `screen`. A viewer that reconnects to ended session A can be
served the publisher's next public session B, and the UI still says A. Admission stops this for private B (the proof names the session)
but not for public B, which asks for no proof.

**When it happens.** A viewer reads A's record again before every connection attempt, so this needs a record that still says live after A
stopped: the publisher crashed (until the lease ends, 30 minutes by default), the end could not be written, or it has not arrived yet.
A first join is then affected too, not only a reconnect.

**Decision (owner, 2026-12-29).** The publisher uses `screenshare/<session id>` (`session_namespace` in `crates/screenshare`) and states it
in the session record as before. Viewers take it from the record, as they always did. No DNA, record or message change.

**The viewer's check.** The new name alone would not refuse a viewer of A: `moq-transport` parks a request for an unknown namespace, so
the viewer would wait 30 s, reconnect and wait again. The viewer therefore compares the namespace the publisher announces with the one
in the record. If they differ (`NamespaceNotOffered`) it looks up the endpoint once more, one second later, and then ends the watch with
"session ... is no longer being shared" (`WatchError::NoLongerShared`).

| Publisher | Viewer | Result |
|---|---|---|
| Old | Old or new | As before. The mix-up remains until the publisher upgrades |
| New | Old | Works: the viewer uses the value in the record. **To be confirmed by a test with an old build.** A viewer of a stale A never gets B, but waits in 30 s rounds until A's record ends or expires |
| New | New | Works. A viewer of a stale A is told that A is no longer shared |

**Consequence.** A publisher that restarts sharing gets a new session id, so viewers of the earlier session no longer follow it by
accident: they must join the new session. `Sharer::bind_session` exists for a server that comes back as the same session; the app does
not use it.

**Migration.** None for stored data. A published session keeps its value until it ends. Upgrade publishers first; no flag day.

**Limit.** The namespace is a label, not authentication: a dishonest publisher can still serve anything it likes under its own identity.

**Alternative rejected.** Sending the session id in a public admission message: that is a new wire message and breaks old viewers.

## 6. Windows pin

Approved by the owner on 2026-12-23 and applied to the Windows workflow only. Evidence and the Windows result are in
[LIBSODIUM-WINDOWS-PIN.md](LIBSODIUM-WINDOWS-PIN.md).

## 7. New: a Holochain upgrade

**Outcome (2026-12-29).** The owner approved the upgrade to 0.7.3, because nobody uses the app yet. The old DNAs do not work on 0.7.3:
0.7.1 changed the format of capability grants, and validation in the old wasm cannot decode the new one, so the app gets no credentials.
Both DNAs were rebuilt and have new hashes. Every installation must be made again, and old data stays on the old network.
The committed `moq_directory.happ` had bundled another directory DNA than `moq_directory.dna`; CI now compares them.

The assessment before the decision:

Not one of the six, but found while explaining the E2E failures. The workspace pinned Holochain 0.7.0; 0.7.3 was current. Upstream's change
log lists fixes after 0.7.0 that matter here: forged chain-closing actions, entries from the network not checked against their hash,
validation receipts not verified, and, from reading its source, messages lost when two nodes connect to each other at once (kitsune2 0.5.4). 0.7.1 also has
breaking changes: grants already on a source chain can no longer be read and must be issued again, which affects decision 4. An upgrade changes the protected `Cargo.lock` and may affect DNA compatibility, so it is not started.
It would **not** fix the known-peers defect behind the restart failure in the stabilisation report; that file is the same in
kitsune2 0.5.4 and should be reported upstream.
**Recommendation:** approve a separate compatibility assessment before any use outside an isolated test.

## 8. A limit for viewers that fall too far behind

A connected viewer that accepts no more streams made the publisher keep the whole stream in memory. The owner asked for a bounded
retention per viewer with byte and age limits. It is implemented on this branch (`crates/realtime/src/viewer_track.rs`). Results are in the
stabilisation report. **Please confirm or change these provisional limits:**

| Limit | Value | Effect | Why this value |
|---|---|---|---|
| `VIEWER_SKIP_AFTER` | 2 s | If a group has waited this long, all waiting groups but the newest are dropped | A live stream more than 2 s behind has little use |
| `MAX_VIEWER_BACKLOG_BYTES` | 16 MiB, plus the group that crosses it | The same | About 25 s at 5 Mbit/s, so normally the age decides; bytes protect against very high rates |
| `VIEWER_CLOSE_AFTER` | 30 s | The connection is closed, retryable, if one finished group is still not written | See below |
| `SERVER_SEND_WINDOW` | 1 MiB per connection (quinn's default: 10 MB) | quinn keeps a separate copy for every viewer up to this size | Still 80 Mbit/s at 100 ms round trip and 28 Mbit/s at 300 ms. The client's receive window allows 40 Mbit/s at 300 ms, so this is now the limit there |

**Total.** The waiting groups are shared between viewers, the send buffers are not: 1,024 viewers can hold at most 1 GiB there, 64 from
one address 64 MiB. Viewers that got stuck at different times hold different parts of the stream, together about the last 30 s of it.

**Delay.** Up to 1 MiB in the send buffer comes on top of the 2 s: about 2.6 s more on a link of 0.4 MB/s, 8 s more at 1 Mbit/s.

**Why 30 s and not the 10 s first proposed.** An honest viewer on a slow link gets gaps, not a disconnect. The close is meant for viewers that
take nothing. The time runs for one group, so with the usual short groups only a link that is practically dead gets there. Groups may last
10 s, though, and then a link below about a third of the stream's rate is closed (calculated). On a private stream each return costs a
signature, at most about 120 an hour, which is above the guarantee of 60 but below the ceiling of 240.

**Compatibility.** No new message or close code. The close reuses `0x4146 hm-admission/overload`, which every viewer already treats as
retryable and never as an admission refusal. The viewer cannot tell "too slow" from "publisher overloaded". A separate reason text would
fix that but is visible on the wire, so it needs approval.

**Alternative.** A bounded `moq-transport`, from upstream or a fork, could drop old groups without a disconnect. It changes the protected
`Cargo.lock`. Reporting the defect upstream is still recommended.

## 9. New: packet loss ends subscriptions

At 1 % loss, audio-like subscriptions ended after 3 to 6 seconds (measurements in the stabilisation report). The cause is in the receiving side
of `moq-transport` 0.16.2, which treats a late group as a cancelled subscription.

| Option | Effect | Cost |
|---|---|---|
| A. A small patch: ignore a group older than the newest | Fixes the cause; no wire change | Changes the protected `Cargo.toml` and `Cargo.lock`; a patched copy must be maintained until upstream has the fix |
| B. Upgrade to an upstream version with a fix | The same, without a copy | Not checked whether one exists; a newer version may speak another draft |
| C. Put several audio packets into one group | Makes it rarer, does not fix it | More delay after a loss; changes how audio is sent |

**Recommendation:** report it upstream and approve A, unless B turns out to be possible. Every viewer needs the new build.

**Outcome (2026-12-29).** The owner approved A. Option B was checked by reading the source: 0.16.5, the last 0.16 release, still has the
defect, and 0.17 is a breaking release that brings draft-18 changes. `vendor/moq-transport` is the crates.io release plus
`patches/moq-transport-0.16.2-subgroup-cancellation.patch`; CI proves this and allows no other override. A late group is now skipped, so
the viewer has a gap of one group instead of a lost connection. Regression test:
`a_group_that_arrives_late_does_not_end_the_subscription` in `crates/realtime/tests/network_impairment.rs`. Not reported upstream yet.

## 10. Closing the local ports

**Decision (owner, 2026-12-30).** Close both ports through which any program on the computer can act as the user: Holochain's admin port
and the port of our browser page.

- **Admin port:** Holochain runs inside a helper program of ours, `crates/conductor`, without an admin port. The application starts it and
  talks to it over a private channel. `--admin` stays for tests and development only.
- **Browser page:** the application opens the page with a one-time code, and the page sends a key with every request.
- **Passphrase:** typed at each start, never stored.

**Consequences.** Holochain runs only while the application is open, and only one of our programs can use an identity at a time. The
helper contains Holochain's CAL-1.0 code, so its source must be available to whoever receives it; have this checked before a public release.

**Order.** The helper; using it in `hdk-bridge` and the three programs; the browser page; the setup guides.
