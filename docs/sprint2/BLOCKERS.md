# Sprint 2 Blockers & Known Limitations

## Active Blockers

- **None** for opening the draft PR and proceeding to controlled physical QA.

## Known Limitations & Tracked Gaps

1. **`social_dna_persists_across_conductor_restart` full-binary environmental sensitivity:**
   - Passed 6/6 cleanly at baseline (`265fa522`) and 1/1 on isolated rerun at `b32af3c0` (`46.28s`) with persistent `TMPDIR`, with zero edits to `dnas/` or `social_dna.rs`.
   - Failed during full-binary execution on the memory-constrained build host (`get_links` response timeout under swap pressure) and once when `TMPDIR` hit tmpfs pressure (`SQLITE_IOERR_WRITE` / code 778). Full unfiltered history is preserved in `docs/sprint2/INTEGRATION-REPORT.md`.
2. **Hardware-gated tests remain outstanding:**
   - 5 `#[ignore]` Rust tests (`camera-v4l`, `mic-alsa`, `av-subscribe`) require physical capture hardware and remain unexecuted until Stage 4 physical QA.
   - Native Windows compilation, real Chrome/Firefox browser playback, cross-machine LAN streaming, and 2-hour endurance remain outstanding until physically executed.
3. **Coordinator-only update required for >30m live lease renewal on existing conductors:**
   - Existing conductors running pre-Sprint 2 `moq_directory.wasm` require an in-place `update_coordinators` call (zero `DnaHash`, identity, or data change) to resolve `Live -> Live` lease renewals beyond 30 minutes.
4. **Diverged branches awaiting post-QA convergence:**
   - `feat/moq-ui-ux` (PR #3) and `fix/realtime-bounded-staleness` are not merged into `b32af3c0` and require a dedicated convergence branch (`integration/sprint2-ui-convergence`); see `docs/sprint2/BRANCH-AUDIT-MATRIX.md`.
5. **Upstream `moq-transport 0.16.2` late-subgroup cancellation:**
   - Documented in `fix/realtime-bounded-staleness`; Sprint 2 mitigates at the application recovery layer while keeping `Cargo.lock` untouched.
6. **No automated CI workflows:**
   - Repository has no `.github/workflows/`; all validation is currently local/host-driven.
