# Holochain MoQ — AI Studio Integration Progress Report

## 1. Repository & Toolchain Baseline

- **Repository:** `https://github.com/ConorTttttt/holochain-moq` (`origin`: `https://github.com/tannerconor55/holochain-moq.git`)
- **Integration Branch:** `feat/ai-studio-integration`
- **Worktree:** `/mnt/holochain/moq-ai-studio-integration`
- **Starting / `origin/main` Commit:** `fba4ccf0e11b9840d1f0fa6636d5450fe56fb1e5`
- **Milestone Commits:**
  - `a3286e5` — Phase 3: isolated React frontend import (`frontend/`) with typed real-backend adapter & explicit Simulation/Real Backend mode switcher
  - `e2f8c1a` — Phase 4: standalone `moq_social` DNA (`dnas/moq_social/`), locked `Cargo.lock`, build script, `docs/SOCIAL-DNA.md`, and real-conductor Sweettest + adversarial validation suite
  - *(next commit)* — Phases 5 & 6: dual-role HDK bridge (`HolochainSocialDirectory`), `app-web` `/api/social/*` routes, combined hApp manifest (`happ-combined.yaml`), real-backend frontend social + streaming UI, and dual-role real-conductor Sweettest

### Development Toolchain Versions

| Tool | Version |
|---|---|
| `rustc` | `1.99.0 (b940084d7 2026-09-28)` |
| `cargo` | `1.99.0 (5f94df478 2026-08-27)` |
| WASM target | `wasm32-unknown-unknown` (installed) |
| `holochain` | `0.7.0` |
| `hc` (`holochain_cli`) | `0.7.0` |
| `node` | `v22.22.0` |
| `npm` | `10.9.4` |
| `gh` | `2.46.0` |

## 2. DNA Hash & Bundle Checksum Verification

| Artifact | DNA Hash | SHA-256 | Status |
|---|---|---|---|
| `dna/workdir/moq_directory.dna` (baseline) | `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` | `531b5aa2ccdbaea64d384616e56fd37f3701fed0a0a4d70942d7730b07ac8f71` | **Preserved unchanged** |
| `dna/workdir/moq_directory.happ` (baseline) | *(bundles `moq_directory.dna`)* | `b0def8ef1f143d437d482fce97b14bd57148565a46bd9b900fb6bb229ba99197` | **Preserved unchanged** |
| `dnas/moq_social/workdir/moq_social.dna` (new) | `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ` | `7231164e2d7ba64e2284ae6a91b9fc7601bb6fcfd25c5efa409ade216cad728d` | **Built & verified** |

> **Toolchain note:** Running `dna_sweettest` invokes `common::dna_bundle()`, which rebuilds `dna/` using `rustc 1.99.0` (producing a different WASM hash `uhC0kOoNXTK82qFZ0skS58em-FKqx9YMizOZeNYutijwtknMVgXmS` compared to the committed `rustc 1.98.1` artifact). The committed baseline `dna/workdir/moq_directory.dna` was restored untouched and is verified by equality in `social_dna.rs`.

## 3. Phase 2 — Google AI Studio Workbench Audit

Extracted from `holochain-moq-workbench(2).zip` into an isolated scratch directory and audited before import:

| Component / Module | Original Status | Integration Action |
|---|---|---|
| `BrowseDirectoryView.tsx` | Simulated (`socialPlane.ts` hardcoded channels/heartbeats) | Preserved for Simulation Mode; Real Backend Mode reads real `/api/sessions` + `/api/social/*` |
| `WatchChannelView.tsx` | Simulated playback + simulated remote-signal chat & CapSecret | Preserved for Simulation Mode; Real Backend Mode joins via `POST /api/watch`, decodes real AV1 over `/api/watch/video` WS |
| `BroadcasterStudioView.tsx` | Simulated go-live + local WebCodecs preview + simulated moderation | Preserved for Simulation Mode; Real Backend Mode uses `POST /api/share`, `POST /api/share/stop`, and `/api/social/*` |
| `ChannelProfileModal.tsx` | Simulated local state mutation | Preserved for Simulation Mode; Real Backend Mode publishes append-only `ChannelProfile` to `/api/social/profile` |
| `src/engine/socialPlane.ts` | Simulated Holochain 0.7 social + remote-signal chat engine | Retained exclusively for Simulation Mode |
| `src/engine/controlPlane.ts` | Simulated discovery, CapGrants, TLS pin verifier | Retained exclusively for Simulation Mode |
| `src/engine/simulation.ts` | Pure TypeScript MoQ pipeline simulator | Retained exclusively for Simulation Mode |
| `src/engine/webcodecs.ts` | Real browser WebCodecs API (`VideoEncoder`/`VideoDecoder`) | Retained for Simulation Mode; Real Backend Mode decodes `app-web`'s real AV1 WebSocket wire protocol |
| Unused AI Studio deps/files | `@google/genai`, `express`, `dotenv`, `@types/express`, `autoprefixer`, conflicting `esbuild@^0.25.0`, `.aistudio/`, `metadata.json`, `.env.example` | Excluded from `frontend/` and Git; reduced `node_modules` from 188 to 58 packages with 0 peer conflicts and 0 vulnerabilities |

## 4. Test Execution Summary

### Passed

| Suite | Command | Result |
|---|---|---|
| Existing browser JS tests | `node --test crates/app-web/src/static/*.test.js` | **98 passed, 0 failed** |
| Existing `dna/` WASM check | `cd dna && cargo check --locked --target wasm32-unknown-unknown` | **Passed** |
| Core Rust crates (`protocol`, `node`, `hdk-bridge`) | `cargo test -p holochain-moq-protocol -p holochain-moq-node -p holochain-moq-hdk-bridge` | **All passed** (23 protocol, 19+31 node, 23 hdk-bridge) |
| Native `app` & `app-web` baseline | `cargo test -p holochain-moq-app -p holochain-moq-app-web` | **110 passed, 0 failed** in `app-web` |
| New `app-web` social API routes | `cargo test -p holochain-moq-app-web routes::social::tests` | **2 passed, 0 failed** (503 when disconnected + full roundtrip when connected) |
| Dual-plane boundary tests | `cargo test -p holochain-moq-e2e --test boundaries` | **26 passed, 0 failed** |
| Existing `moq_directory` Sweettest | `cargo test -p holochain-moq-e2e --test dna_sweettest -- --test-threads=1` | **11 passed, 0 failed** |
| New `moq_social` Sweettest (all 5 tests) | `cargo test -p holochain-moq-e2e --test social_dna -- --test-threads=1` | **5 passed, 0 failed** (hash preservation + bundle hygiene, honest path, 22 adversarial rejections, conductor restart persistence, dual-role HDK bridge) |
| Frontend TypeScript + unit tests + build | `cd frontend && npm run typecheck && npm test && npm run build` | **0 TS errors, 28/28 tests passed, Vite build succeeded** |

### Pre-Existing Baseline Failures (Not Regressions)

- `crates/realtime/tests/live_fanout.rs`: `a_persistently_slow_subscriber_stays_bounded_and_is_never_more_than_a_queue_stale` failed at baseline (`slow subscriber received seq 593 when 951 had been generated: staleness exceeds the queue bound`, 12/13 passed single-threaded).

### Not Executed (Deferred / Requires Live Browser + Hardware)

- Interactive Chrome & Firefox live AV1 visual playback QA against two live conductors + two `app-web` instances.
- Physical camera / microphone hardware capture tests (`#[ignore]` without attached hardware).
- Phase 7 authenticated realtime live chat, viewer presence, timeouts, and live ban enforcement (explicitly deferred until durable social DNA & frontend integration are validated).

## 5. Architectural Decisions & Known Limitations

1. **Three-plane separation preserved:** `moq_directory` (control), `moq_social` (durable social), and `crates/realtime` (MoQ/QUIC media) remain strictly separated; `boundaries.rs` (26/26) confirms zero leakage.
2. **Holochain 0.7.0 crate series pin:** `dnas/moq_social/Cargo.lock` pins `holochain_integrity_types = 0.7.0`, `holochain_zome_types = 0.7.0`, and `hdk_derive = 0.7.0` to match `holochain 0.7.0` host serialization (`CapGrant.access`), preventing a `0.7.0` vs `0.7.1` deserialization mismatch caught during adversarial Sweettest execution.
3. **Production bundle isolation:** `moq_social_adversarial_coordinator` is never referenced by `dnas/moq_social/workdir/dna.yaml` or `scripts/build-social-dna.sh`; Sweettest packs it strictly in a temporary directory.
4. **No silent simulation fallback:** Real Backend Mode in `frontend/` surfaces explicit `service_unavailable` / `unauthorized` / `expired` / `ended` / `transport_failed` errors and never substitutes simulated identities, sessions, or social records.
5. **Existing production UI retained:** `crates/app-web/src/static/` remains untouched and fully passing (98/98 JS tests) until the React frontend completes live multi-browser QA and receives approval for cutover.
6. **Scalability & eventual consistency:** `get_followers` verifies each reverse candidate via a network `get_links` call (`O(N)` per read), and DHT moderation state is eventually consistent (see `docs/SOCIAL-DNA.md`).
