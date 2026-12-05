# First-run onboarding

The launcher presents the selected account and runtime readiness before opening the local application. The following screens use the real backend throughout.

| Screen | Actions and visible evidence |
| --- | --- |
| Welcome | Show release version and qualified viewing and publishing capabilities. Continue to create, adopt, or connect an existing identity. Explain where persistent state lives. |
| Identity | Explain that a new local identity belongs to this device and needs an encrypted backup. For existing identities show verified agent fingerprint and role status, then confirm the selected profile. Ask for the lair unlock secret in the launcher. |
| Readiness | Check conductor and app versions, both bundle hashes and roles, profile lock and local endpoints. Distinguish blocked startup, installed app mismatch, and unavailable social service. Link to local diagnostics with a user-reviewed export. |
| Browse and watch | Show available authorized streams and refresh status. Display empty discovery, stale disappearance and denied access distinctly. Probe browser secure context, AV1 configuration and actual decoded playback for claimed supported modes. A viewer who joins starts muted when audio is available. Report video-only and temporarily unavailable audio distinctly when that feature ships. |
| First broadcast | On supported Linux offer explicit screen selection and explain the OS picker, current source indicator and stop action. Offer a clearly labeled synthetic test source as a deliberate choice. Expose existing quality profiles and current effective configuration. Default to private access in the first-share wizard or require an explicit audience choice before Start. Require verified recipient identities for invite-only shares. |
| Verify a share | Show publication state and discovery separately. On a second accepted device using the same network configuration, join with the intended identity and verify decoded motion or show an actionable admission/connectivity error. Stop through the app and confirm the share ends and capture/portal resources release. |

Begin managed setup without LAN admin exposure or changes to OS permissions. For remote viewing, explain that discovery and the direct UDP media route are separate. Enable only explicit supported networking options. Connection errors should identify setup, discovery, admission or media reachability at the level supported by existing redacted diagnostics. [Cross-platform QA flow](../CROSS-PLATFORM-QA.md)

Linux Wayland asks permission through the desktop portal with each explicit share; cancellation returns to source selection. On Xorg inspect the configured session and capture plugin before enabling the source. Defer physical microphone and Windows screen options until their backend is available and passes the platform matrix. Future capture and playback audio controls should distinguish permission denial, device absence, output mute, unavailable codecs and unsupported track metadata. [Wayland capture behavior](../WAYLAND-SCREEN-CAPTURE.md)

Export diagnostics only after showing a preview. Include OS, app/build and conductor versions, artifact digests, coarse capability and readiness checks, and actionable error categories. Exclude secrets, bearer tokens, private keys, raw DB/log bundles, invitation lists, private titles, local paths and endpoint details unless individually selected with informed consent. Keep exports local by default.
