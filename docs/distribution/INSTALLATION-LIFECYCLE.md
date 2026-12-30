# Installation lifecycle

## Files and ownership

| Data | Linux | Windows |
| --- | --- | --- |
| Versioned signed payload | Package-owned `/usr/lib/holochain-moq/` plus desktop entry | Installer-owned per-user Programs folder resolved via Windows known folders |
| Persistent local profile | `${XDG_DATA_HOME:-~/.local/share}/holochain-moq/profiles/<profile-id>` | LocalAppData known folder, `HolochainMoQ\profiles\<profile-id>`, outside installed binaries |
| User preferences and profile inventory | `${XDG_CONFIG_HOME:-~/.config}/holochain-moq` | LocalAppData `HolochainMoQ\config` |
| Logs and expendable cache | XDG state/cache directories | LocalAppData `HolochainMoQ\logs` and `cache` |
| Launcher lock and rendezvous | Private XDG runtime directory, or ownership-verified private state directory when unavailable | Current-user restricted named mutex and pipe or equivalent private rendezvous |

Use private permissions for profile directories and backups. Resolve paths through OS APIs and validate ownership, permissions and install-root boundaries before any write or removal. Keep conductor data, lair, managed configuration and recovery metadata together at the profile root. Keep installation version separate from profile identity. [XDG base directories](https://specifications.freedesktop.org/basedir/latest/) · [Windows known folders](https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid)

## Profile selection and start

1. The installer verifies and copies program files and installs a launcher entry. Opening the launcher as the desktop user starts setup.
2. With no profile enrolled, offer **Create identity**, **Adopt local profile**, and **Connect to existing conductor**. Creation writes new data to a private staged directory with an operation marker, then provisions the reviewed combined hApp once. Use the reviewed application ID and role names with the expected peer network configuration and preserved DNA hashes. Reveal failures with an explicit resume or recovery UI. Publish the profile to the inventory only after verifying the expected cell IDs and keys. Retrying a partial creation resumes its stage instead of generating a replacement key.
3. Adoption requires owner-selected existing data, a supported version, a backup and a stopped source. Validate configuration, app roles, DNA hashes and identities. Prefer a trusted, explicitly supported cold import with an exact copied profile and a read-only source, or keep the original location under supported management. Keep only one active instance of that identity, preserve network settings and test compatibility with the source. Never treat missing trust or inability to unlock as consent to replace an identity.
4. For external mode choose the exact loopback endpoint and installed app IDs. Verify expected roles and conductor settings. Explain that normal app startup authorizes local signing credentials and attaches an app interface. This mode is owner-managed, with no provisioning, upgrade, data movement or stop actions from the launcher. Support distinct pre-existing directory and social app IDs where approved by identity and cell compatibility checks. [Alpha 2 bridge](../../crates/hdk-bridge/src/lib.rs) · [QA provisioning](../CROSS-PLATFORM-QA.md)
5. Require a single profile lock across starts, backups and updates. Acquire and verify it before opening databases. If the launcher sees an existing managed instance, activate it through its own authenticated rendezvous. Handle orphaned children by checking OS process identity and owned process handles, never by killing whichever process holds a port.
6. The launcher unlocks embedded lair using a native no-echo prompt. Pass the secret to the pinned conductor through its tested private stdin mechanism. Exclude it from command lines, environment, logs, browser and profile metadata. For initial delivery use a fresh prompt on startup. A later remember option requires explicit consent and verified operating-system key storage. On lock failure leave the existing keystore in place and offer owner-assisted recovery.
7. Start the compatible conductor and app-web as ordinary user processes. Bind admin, app and HTTP interfaces to loopback only, with narrow origin and app ID policy. Preflight configured endpoints and identity. If a bind is occupied, fail clearly or retry a reserved, verified profile-owned allocation without attaching to an unknown service. For browser transport use the same proper local origin and the existing watch credentials, retaining Origin and Host checks and local trust assumptions. Release review must address other local users if the supported setup shares a machine. Keep direct MoQ UDP bind/advertise as a separate explicit choice, with no automatic firewall or router changes.
8. Start the browser after verified app readiness. On exit request the app's normal publisher/watch cleanup and a bounded wait. Then stop only the managed conductor gracefully. Record shutdown errors for recovery. Parent-exit handling in Linux process supervision and Windows Job Objects must avoid orphaning the children while allowing graceful shutdown before applying a final owned-process timeout.

## Uninstall

Prompt running users to quit cleanly and remove only installer-owned files and shortcuts. Preserve profiles, keystores and backups through ordinary uninstall and reinstall. Offer separately confirmed profile removal from a management flow that shows the exact path, verifies ownership and asks about a recoverable backup. Never remove an imported source or external conductor's data.
