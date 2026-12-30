# Session Lease Renewal — Two-Hour Continuous-Streaming Physical QA Runbook

This runbook verifies that an active Ubuntu Wayland broadcast remains discoverable and joinable beyond its original 30-minute lease across a continuous 2-hour session, with uninterrupted playback for existing Windows subscribers, successful new-viewer admission after the original expiry, and clean termination with zero resurrection.

---

> The DNA hash below belongs to Holochain 0.7.0. The current version needs the rebuilt DNA `uhC0kGcz8Qkz4EG5iWZAHimDo1GBpSZm6F5KTJ2oSPCNkOKPCOKs1` and a new installation, which already contains the lease renewal, so the in-place update does not apply there.

## 1. Prerequisites & DNA Compatibility Check

- **Expected Integrity DNA Hash (unchanged from Sprint 2 baseline):**
  `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`
- **Why a coordinator-only update is required on existing conductors:**
  - `dna/integrity` (`moq_directory_integrity.wasm`) is **unchanged**, so the Holochain `DnaHash`, DHT network, agent identities, and stored conductor data remain 100% intact.
  - `dna/coordinator` (`moq_directory.wasm`) previously ran `Session::supersedes` with `self.state > earlier.state`, which ignored `Live -> Live` lease renewals. The updated coordinator zome allows monotonic `Live -> Live` renewals (strictly advancing `expires_at`, immutable identity and `allowed` list) while keeping `Ended` strictly absorbing.

### In-Place Coordinator Zome Update (Zero Identity / Data Loss)

Run once on both the Ubuntu publisher conductor and the Windows subscriber conductor **only during Stage 4 physical QA** (after human approval):

1. Build the coordinator zome WASM from the approved Sprint 2 integration commit:
   ```bash
   cd dna
   cargo build --locked --release --target wasm32-unknown-unknown -p moq_directory
   ```
2. Verify that the integrity DNA hash of the installed `holochain_moq` app is `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` (do **not** reinstall or reset the conductor).
3. Apply the updated `moq_directory.wasm` coordinator zome in-place via Holochain's admin interface (`update_coordinators` targeting `dna_hash = uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY` with the newly built `moq_directory.wasm`).
4. Confirm existing agent public keys (`GET /api/state` -> `agent`) on both Ubuntu and Windows are identical to pre-update identities.

---

## 2. Default Production Lease Schedule

| Parameter | Production Default |
| --- | --- |
| Initial & renewed TTL | 30 minutes (`1,800,000 ms`) |
| Renewal margin (`renew_before_expiry`) | 10 minutes (`600,000 ms`) |
| Expected renewal cadence | Every ~20 minutes (~3 DHT writes/hour) |
| Clock-skew tolerance | ±10 minutes between publisher & viewer |
| Retry policy on transient conductor failure | Exponential backoff (5s -> 10s -> 20s -> 40s -> 60s), max 5 consecutive attempts, 10s per-attempt timeout |

---

## 3. Two-Hour Continuous-Streaming Procedure

### Setup (T+0 min)
1. Start the Ubuntu publisher backend (`holochain-moq-app-web`) and confirm `GET /api/state` returns `state: "ready"` with the expected agent key.
2. Start a Wayland screen or window share (720p15 default, optionally with an allowlist containing the Windows subscriber's agent key).
3. Record:
   - `session_id`
   - `created_at`
   - initial `expires_at` (`created_at + 30 min`)
   - initial RSS / CPU from `GET /api/diagnostics`
4. On the Windows subscriber, discover and join the session in Chrome (`http://127.0.0.1:3000/?backend=real`). Confirm video plays smoothly and record initial `watch_id` and `epoch: 0`.

### Renewal & Endurance Checkpoints

| Checkpoint | Expected Observation |
| --- | --- |
| **T+20 min** (1st renewal) | Publisher `GET /api/diagnostics` shows `share.lease_renewed` (`count=1`), `expires_at` advanced to ~T+50 min, `session_id` unchanged. Windows viewer continues playing uninterrupted (`epoch` still `0`, zero reconnects). |
| **T+35 min** (past original 30-min expiry) | **Critical new-viewer join check:** Open a second authorized viewer (e.g., Firefox on Windows or a second authorized tab/client) and discover + join `session_id`. Must succeed even though `now > initial expires_at`. If private, verify an unauthorized identity is still rejected (zero media objects). |
| **T+40 min** (2nd renewal) | `renewal_count == 2`, `expires_at` ~T+70 min, `session_id` unchanged, playback uninterrupted. |
| **T+60 min** (3rd renewal) | `renewal_count == 3`, `expires_at` ~T+90 min. Record RSS, CPU, queue depth, and drop counters. |
| **T+80 min** (4th renewal) | `renewal_count == 4`, `expires_at` ~T+110 min. |
| **T+100 min** (5th renewal) | `renewal_count == 5`, `expires_at` ~T+130 min. |
| **T+120 min** (6th renewal) | `renewal_count == 6`, `expires_at` ~T+150 min. Confirm stable RSS/CPU, bounded queues, and continuous playback. |

### Clean Termination & No-Resurrection Check (T+120+ min)
1. Click **Stop** on the Ubuntu publisher (or `POST /api/share/stop` with `session_id`).
2. Verify on Ubuntu `GET /api/diagnostics`:
   - `share.renewal_cancelled` appears **before** `share.ended`.
   - Finalisation completes cleanly within 5 seconds, returning `App` to `ready` with zero orphaned tasks or GStreamer subprocesses.
3. Verify on Windows:
   - Existing subscriber ends cleanly (`session_ended`).
   - `GET /api/sessions` no longer lists `session_id`.
   - Wait 60 seconds and re-query `GET /api/sessions`: `session_id` must **not** reappear (zero resurrection).
4. Start a fresh broadcast on Ubuntu to confirm publisher recovery without backend restart.

---

## 4. Acceptance Criteria

- [ ] `DnaHash` unchanged (`uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`) and existing agent identities preserved.
- [ ] Broadcast ran continuously for >= 2 hours with >= 6 automatic renewals.
- [ ] `session_id` and access policy (`allowed`) remained identical across all renewals.
- [ ] Existing subscriber played continuously across all renewals with zero forced reconnects.
- [ ] New authorized subscriber joined successfully after original 30-minute expiry.
- [ ] Stop cancelled renewal immediately, removed session from discovery, and caused zero resurrection.
- [ ] CPU and RSS remained stable with zero leaked subprocesses or background tasks.
