# Update and rollback

Track application payload version, Holochain version, on-disk profile schema, directory and social DNA hashes, coordinator revisions, and compatible app/coordinator pairs as distinct release fields. Keep profiles at stable locations across compatible app releases. Stage packages alongside the runnable version where the installer allows it, or maintain a signed recovery installer. Apply only trusted updates from the owner-selected release channel. Refuse unapproved rollback to a vulnerable release, unexpected artifact hashes, unknown disk schema or mismatched profiles.

## Application and runtime updates

1. Validate installer signature, signed manifest, payload SHA-256 and platform before extraction. Validate free storage and compare the full compatibility tuple and profile ownership.
2. Ask the operator to end active media and close the viewer. Stop owned children cleanly, acquire the profile lock and record compatibility facts. Capture a consistent encrypted backup before any runtime or coordinator mutation. A failed backup blocks migration.
3. Stage the complete new signed payload. Hold an atomic update marker that records old and new version references and the last completed step. Smoke start the selected payload against a disposable profile first. Advance only after startup, API readiness, bundle checks and conductors on loopback pass. Switch installed versions through the platform installer and recheck the real profile's keys, cell IDs and roles.
4. Preserve failure context and old payload. For verified app-only rollback, reactivate the prior signed compatible version and restart against the same current profile. For conductor downgrade or data schema changes, first verify that the older engine supports the current state. If it cannot, stop and prefer a forward repair. A copied pre-update state is evidence and disaster recovery material. Never automatically replace a newer Holochain source chain with old bytes after it has written or synchronised. Operator recovery must reconcile source-chain heads and avoid running two copies of the same identity.

## Coordinator-only changes

Directory and social DnaHashes must remain exact.

- Directory `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`.
- Social `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`.

Use a separate signed coordinator plan containing target DNA and role, scope, expected current revision and artifact digests, forward and compatible rollback Wasm, activation checks and explicit approval. Keep immutable integrity bundles, DNA modifiers, cell IDs and keystore in place. Existing directory lease support has an established coordinator-only path. The packaged updater needs baseline version discovery and test evidence for both its procedure and its rollback. Apply in place through the reviewed local administrative operation only. If several roles have separate operations, journal each completed step and leave normal execution paused until the pair is compatible. Verify prior/new coordinator behavior, profiles, social data and leases against owned test copies. Reverse a coordinator using the verified prior Wasm only where it can read all data written since activation. Treat integrity/DNA or network seed changes as an explicit migration project with its own plan. [Lease renewal runbook](../LEASE-RENEWAL-RUNBOOK.md) · [Physical upgrade procedure](../sprint2/PHYSICAL-QA-RUNBOOK.md)

## Backup and recovery

Create a complete consistent snapshot while children are stopped, covering conductor databases and required auxiliary files, lair, config and profile inventory. Use an encrypted archive with authenticated manifest, format version and file hashes, and a separately recoverable encryption key. Keep backups outside installer ownership. Exclude transient sessions, diagnostics and credentials held only in memory. Validate recovery in an isolated compatible runtime, with networking disabled where duplicate active identity is a risk. Reinstall preserves existing profiles. A forgotten unlock passphrase requires the supported backup/recovery path or an explicit new identity, with the original preserved at the user's option.
