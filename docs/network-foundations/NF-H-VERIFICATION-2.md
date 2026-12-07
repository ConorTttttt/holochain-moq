# NF-H Verification 2 (Sprint 3.5B, commit 1be6488)

Env: CARGO_TARGET_DIR=/mnt/holochain/build-cache/moq-nf/target, TMPDIR=/mnt/holochain/tmp, `cargo -j2 --locked` under flock.
HEAD 1be6488fa209bc8ffbacba9bffc80082bc96ba99. NOTE: at start the tree was clean; by the end it showed changes not made by the
verifier (M AUDIOVISUAL-INTEGRATION-HANDOFF.md, ?? crates/app-web/dev/, ?? SPRINT-3.5B-REPORT.md). No production code touched.

## 1. holochain-moq-realtime (`test --no-fail-fast -p holochain-moq-realtime -- --test-threads=2`)
194 passed / 0 failed / 1 ignored (nf_h6_measure, by design). lib 79; admission 10; admission_v2 30; admission_v2_dos 1;
admission_v2_impaired 1; admission_v2_redaction 1; generated_stream 4; grouped_media 6; hello_stream 1; identity_verification 2;
keyframe_requests 4; live_fanout 15; namespace_ack 1; network_impairment 8; nf0_transport_evidence 4; nf1_quic_transport 4;
nf_h1_setup 7; nf_h35_fixes 3; retention 1; session_lifecycle 3; session_limit 2; transport_stats 5; doctests 2. No reruns needed.

## 2. holochain-moq-node
All targets: 64 passed / 0 failed (lib 25, advertisement_selection 3, endpoint_selection 2, hardening 1, nat_relay_e2e 4,
peer_discovery_to_moq 3, reconnect 7, reconnect_admission 3, relay_fallback 7, stale_advertisements 9, doctests 0).
`--lib` standalone: 25 passed / 0 failed.

## 3. Other crates
- hdk-bridge: 24 / 0.
- screenshare: 46 passed / 0 failed (10,16,2,5,6,7).
- av-reconnect: 56 passed / 0 failed (3, 46, 7; includes reconnect.rs).
- holochain-moq-app: 55 passed / 0 failed (4, 51).
- holochain-moq-app-web has no lib target (`--lib` errors "no library targets"). Ran `--bins` instead: **142 passed / 3 FAILED**
  (run 1: hardening::shutdown_ends_a_live_share_cleanly_and_is_a_no_op_when_idle, lifecycle::a_share_title_is_validated_stored_on_the_session_and_shown,
  lifecycle::repeated_share_stop_cycles_leave_no_stale_session_and_release_the_port; run 2 (different set): diagnostics_sprint2::share_stop_records_single_finalisation_timing_and_build_info
  crates/app-web/src/tests.rs:6253, resources::repeated_watch_cycles_return_every_resource_to_baseline_without_accumulating tests.rs:4109,
  soak::soak_private_authorization_rounds tests.rs:5131). Failing set differs between runs: looks load/port/timing flakiness on a
  memory-starved shared host. crates/app-web is unchanged since 97bb839 (`git diff --name-only 97bb839..HEAD -- crates/app-web` empty),
  but it depends on realtime so a regression is not strictly excluded; not investigated further (not in requested scope; cause not confirmed).

## 4. check / clippy
- `cargo check --workspace --all-targets`: exit 0; pre-existing warnings only (app-web `router` never used, screenshare test unused import SyntheticVideoFrameSource, proc-macro-error2 future-incompat).
- `cargo clippy -p holochain-moq-realtime --all-targets`: exit 0, 15 warnings, all in files NOT changed since 97bb839
  (protocol/session.rs:142, realtime/certs.rs:9, media.rs:172, tests grouped_media:333, keyframe_requests:148, live_fanout:411,514, network_impairment:61, nf0_transport_evidence:182).
  No NEW warnings in changed files.

## 5. admission_v2_impaired x10 (binary run directly, --test-threads=2)
All 10 pass: 12.17, 11.55, 12.42, 12.25, 11.22, 11.37, 12.02, 11.73, 11.70, 12.12 s. 0 flakes.
Concurrent with admission_v2 (30 tests): impaired pass in 11.86 s, admission_v2 30/30 pass.

## 6. Release / keylog guard
- `cargo build --release --features dev-tls-keylog -p holochain-moq-realtime`: fails, "feature `dev-tls-keylog` writes TLS secrets to disk and is only allowed in debug builds" (compile_error!).
- release example nfh7_keylog_guard: SSLKEYLOGFILE set -> "refusing to start a release build", exit 1; HM_DEV_TLS_KEYLOG_FILE set -> refuse, exit 1; neither -> "NFH7: started (profile debug_assertions=false)", exit 0. No key files created.
- Debug example with SSLKEYLOGFILE: also refuses (message nonetheless says "release build", quic_transport.rs:199: wording is inaccurate for debug; cosmetic). (The shown rc=0 was `tail`'s.)

## 7. NF-H6 hold (N=50, MALLOC_ARENA_MAX=1, REPEAT=4, NFH6_MAX_PER_SOURCE=64 as in the doc's h50r)
held=50 refused=0 each wave; close 5002-5074 ms. Baseline RSS 14464 KiB; peak 21228 KiB; after (recovered) 21228 KiB (after malloc_trim 20400, HWM 20400);
per-wave server RSS 20544/20888/21064/21228 (plateau-ish, +~170 KiB/wave tail); final_alive_tasks=4; registered viewers 0.
Matches earlier h50r (15560 -> 21024). The new admitted per-source (64) / per-agent (8, access.rs MAX_SESSIONS_PER_AGENT) caps apply to
authenticated sessions; the hold scenario is unauthenticated pre-admission, so they cannot affect it and the result is unchanged.
Only the unauthenticated pre-admission path is observable here; the admitted caps were not exercised by this measurement.

## 8. Protected artifacts
`git diff --stat 97bb839..HEAD -- crates/protocol dna dnas Cargo.toml Cargo.lock`: empty.
sha256: 531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71 dna/workdir/moq_directory.dna
        b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197 dna/workdir/moq_directory.happ


## Addendum (lead, after this report)

The app-web failures reported above were NOT load flakiness: the same two tests pass on parent e169df2 and failed deterministically
at 1be6488 (a task leak from an accept-queue timer), fixed in faa19bc. See `SPRINT-3.5B-REPORT.md`. The tree-state note about
`crates/app-web/dev/` refers to a TLS key generated by the app-web tests; it was deleted and never committed.
