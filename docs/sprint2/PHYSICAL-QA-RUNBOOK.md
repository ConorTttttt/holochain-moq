# Sprint 2 Controlled Physical QA Runbook & Acceptance Matrix

- **Status:** Prepared — **Awaiting Human Approval before modifying any existing installation or running live deployment commands**
- **Tested Candidate Commit:** `b32af3c0c6055a4252d4e18246fc4dae5b0a61c5`
- **Rollback Baseline Commit:** `265fa5223917d066695841134c4188fccb87a0f4`
- **Related Runbooks:**
  - `docs/LEASE-RENEWAL-RUNBOOK.md`
  - `docs/STREAMING-QUALITY-BENCHMARK-RUNBOOK.md`

---

## 1. Host Prerequisites Verification Summary (Ubuntu QA Host)

Verified read-only without disturbing existing conductor or application binaries:

- **OS / Hardware:** Ubuntu Linux `7.0.0-44-generic` x86_64, 12th Gen Intel Core i5-12500T (12 logical CPUs), 30 GiB RAM.
- **Toolchains:** `rustc 1.99.0`, `cargo 1.99.0`, `node v22.22.0`, `npm 10.9.4`, `holochain 0.7.0`, `hc 0.7.0`, `lair_keystore 0.7.1`.
- **Browsers:** Google Chrome `153.0.8010.52`, Mozilla Firefox `161.0`.
- **Capture Dependencies:** GStreamer `1.28.2`, `pipewiresrc` OK, `videoconvert` OK, `XDG_SESSION_TYPE=wayland`.
- **Occupied Ports (DO NOT TOUCH):** `127.0.0.1:4444` and `[::1]:4444` (active `holochain` conductor).
- **Isolated QA Port Allocation (Verified Free):**
  - Conductor Admin: `4445` (isolated QA)
  - `app-web` HTTP: `4481` (isolated QA)
  - Media UDP: `4451` (isolated QA)
  - Frontend dev/preview: `3001` (isolated QA)

---

## 2. Isolated Development Service Commands (Preserves Existing Installations)

These commands run against an isolated checkout, target directory, and port range (`4445`/`4481`/`4451`/`3001`) without touching any existing conductor on port `4444` or existing application binaries.

### Ubuntu (Bash — Isolated QA)

```bash
# 1. Create an isolated worktree or clone at the exact tested candidate commit
git fetch origin integration/sprint2-streaming-foundation
git worktree add <ISOLATED_UBUNTU_DIR> b32af3c0c6055a4252d4e18246fc4dae5b0a61c5
cd <ISOLATED_UBUNTU_DIR>

# 2. Build release binary into an isolated persistent target directory (off /tmp)
CARGO_TARGET_DIR=<ISOLATED_TARGET_DIR> CARGO_BUILD_JOBS=4 \
  cargo build --release --locked -p holochain-moq-app-web

# 3. Build frontend production bundle
npm --prefix frontend ci
npm --prefix frontend run build

# 4. Run isolated app-web against an isolated conductor on port 4445 (NOT 4444)
#    HTTP: 127.0.0.1:4481, Media UDP: <UBUNTU_LAN_IP>:4451, Frontend: 127.0.0.1:3001
#    Verify build provenance after start:
curl -s http://127.0.0.1:4481/api/diagnostics | jq '.build'
# Expected: git_sha == "b32af3c0c6055a4252d4e18246fc4dae5b0a61c5", profile == "release"
```

### Windows (PowerShell — Isolated QA)

```powershell
# 1. Clone or checkout the exact tested candidate commit in an isolated directory
git fetch origin integration/sprint2-streaming-foundation
git worktree add <ISOLATED_WINDOWS_DIR> b32af3c0c6055a4252d4e18246fc4dae5b0a61c5
Set-Location <ISOLATED_WINDOWS_DIR>

# 2. Native Windows compilation (release binary)
cargo build --release --locked -p holochain-moq-app-web

# 3. Build frontend production bundle
npm --prefix frontend ci
npm --prefix frontend run build

# 4. Run isolated app-web on port 4481 against isolated conductor on port 4445 (NOT 4444)
#    Verify build provenance after start:
Invoke-RestMethod http://127.0.0.1:4481/api/diagnostics | Select-Object -ExpandProperty build
# Expected: git_sha == "b32af3c0c6055a4252d4e18246fc4dae5b0a61c5", profile == "release"
```

---

## 3. Coordinator-Only Upgrade & Rollback Instructions (DO NOT RUN WITHOUT SEPARATE APPROVAL)

Applies only when upgrading an existing conductor for >30m `Live -> Live` lease renewal. `dna/integrity` is unchanged; `DnaHash` (`uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`), agent identities, and stored conductor data remain 100% intact.

### Coordinator-Only Upgrade (Candidate `b32af3c0c6055a4252d4e18246fc4dae5b0a61c5`)

```bash
# 1. Confirm pre-upgrade identity and DNA hash (record both before any change)
curl -s http://127.0.0.1:<HTTP_PORT>/api/state | jq '{agent, state}'

# 2. Build the Sprint 2 coordinator zome WASM from candidate b32af3c0c6055a4252d4e18246fc4dae5b0a61c5
cd dna
cargo build --locked --release --target wasm32-unknown-unknown -p moq_directory
sha256sum target/wasm32-unknown-unknown/release/moq_directory.wasm

# 3. Apply in-place via Holochain AdminWebsocket::update_coordinators
#    Target DnaHash: uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY
#    Do NOT reinstall the hApp or reset the conductor.

# 4. Verify post-upgrade identity and DNA hash are identical to step 1
curl -s http://127.0.0.1:<HTTP_PORT>/api/state | jq '{agent, state}'
```

### Coordinator-Only & Binary Rollback (Baseline `265fa5223917d066695841134c4188fccb87a0f4`)

```bash
# 1. Checkout verified baseline commit
git checkout 265fa5223917d066695841134c4188fccb87a0f4

# 2. Rebuild baseline coordinator zome WASM (if coordinator was upgraded)
cd dna
cargo build --locked --release --target wasm32-unknown-unknown -p moq_directory
# Re-apply via AdminWebsocket::update_coordinators targeting uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY

# 3. Rebuild baseline app-web binary and frontend
cd ..
cargo build --release --locked -p holochain-moq-app-web
npm --prefix frontend ci && npm --prefix frontend run build

# 4. Restart app-web and confirm identity + existing data preserved
curl -s http://127.0.0.1:<HTTP_PORT>/api/state | jq '{agent, state}'
```

---

## 4. Physical Acceptance Test Matrix (15 Required Scenarios)

> **Policy:** All hardware-gated and cross-machine tests remain `PENDING` until physically executed and observed on real Ubuntu and Windows hardware.

### Environment Provenance Record (Fill During Physical Execution)

| Field | Ubuntu Host | Windows Host |
| --- | --- | --- |
| Build Git SHA (`GET /api/diagnostics` -> `build.git_sha`) | `b32af3c0c6055a4252d4e18246fc4dae5b0a61c5` (target) | `b32af3c0c6055a4252d4e18246fc4dae5b0a61c5` (target) |
| Release Binary SHA-256 | `18195f94f88ba42ae74685a13e4210a47a1e345cd072776f72579871a5c0b7da` | _TBD (native Windows build)_ |
| Hardware / CPU / RAM | 12th Gen Intel Core i5-12500T (12 CPU), 30 GiB RAM | _TBD (record during QA)_ |
| OS Version | Ubuntu Linux `7.0.0-44-generic` x86_64 (Wayland) | _TBD (record during QA)_ |
| Chrome Version | `153.0.8010.52` | _TBD (record during QA)_ |
| Firefox Version | `161.0` | _TBD (record during QA)_ |
| Conductor `DnaHash` | `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` | `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` |

### Acceptance Scenarios

| # | Requirement | Verification Criteria | Status | Observed Result / Evidence |
| ---: | --- | --- | --- | --- |
| 1 | Ubuntu publisher to Windows viewer | Wayland screen/window capture on Ubuntu streams live video to Windows Chrome & Firefox over LAN | `PENDING` | Awaiting physical execution |
| 2 | Windows publisher to Ubuntu viewer | Native Windows capture streams live video to Ubuntu Chrome & Firefox over LAN | `PENDING` | Awaiting physical execution |
| 3 | Public and invite-only admission | Public joins cleanly; invite-only admits allowlisted viewer, rejects unauthorised independent identity (0 media objects), empty allowlist rejects viewing (0 media objects) | `PENDING` | Awaiting physical execution |
| 4 | Session renewal beyond original expiration period | Broadcast continues past initial 30m `expires_at`; `renewal_count` increments; `session_id` unchanged; new authorised viewer joins after T+35m | `PENDING` | Awaiting physical execution |
| 5 | Two-hour continuous broadcasting | >= 2h uninterrupted broadcast, >= 6 renewals, stable CPU/RSS, bounded queues, zero orphaned subprocesses or task leaks | `PENDING` | Awaiting physical execution |
| 6 | Network interruption and recovery | 5s and 10s network interruptions recover automatically; 30s outage exhausts cleanly without hanging; both publisher & subscriber interruptions tested | `PENDING` | Awaiting physical execution |
| 7 | Multiple subscribers, including a deliberately slow subscriber | Healthy subscribers continue smoothly while slow subscriber stays bounded without stalling publisher or healthy peers | `PENDING` | Awaiting physical execution |
| 8 | All supported quality profiles | Verify 360p15, 720p15 (default), 720p30, 1080p30 (and exploratory 1080p60), keyframe intervals (333ms/500ms/1s/2s), and invalid config 400 rejection without reserving publisher | `PENDING` | Awaiting physical execution |
| 9 | Accurate CPU, memory, bitrate, resolution and frame-rate diagnostics | `GET /api/diagnostics` reports accurate `media.process` (Linux & Windows), `media.capture_subprocess` (Linux), bitrate, actual `width`/`height`, FPS, decoded/rendered counters, discard reasons, and build provenance | `PENDING` | Awaiting physical execution |
| 10 | Publisher shutdown and session finalisation | Normal Stop, window close, GNOME permission revoke, abrupt GStreamer kill, and picker cancel finalise within <= 5s (`finalisation_duration_ms <= 5000`, `duplicate_finalisation == false`), `share.renewal_cancelled` before `share.ended`, zero resurrection | `PENDING` | Awaiting physical execution |
| 11 | Application and conductor restart recovery | Restarting `app-web` and restarting Holochain conductor leaves zero stale sessions and allows clean broadcast/watch resumption | `PENDING` | Awaiting physical execution |
| 12 | Existing identity and data preservation | Agent public keys, `DnaHash`, and existing `moq_social` / `moq_directory` data remain unchanged across upgrade and rollback | `PENDING` | Awaiting physical execution |
| 13 | Native Windows compilation and execution | `cargo build --release --locked -p holochain-moq-app-web` and frontend build succeed natively on Windows; `media.process` non-null | `PENDING` | Awaiting physical execution |
| 14 | Real browser playback and watch ownership | Chrome & Firefox render real video (`pictures > 0, width/height > 0`), 10/10 refresh recovery with watch ID continuity, tab isolation, and bearer watch-stop ownership enforced | `PENDING` | Awaiting physical execution |
| 15 | Coordinator upgrade and rollback | In-place `update_coordinators` enables >30m renewal with zero identity/data loss; rollback to baseline `265fa522` restores baseline behaviour cleanly | `PENDING` | Awaiting physical execution |
