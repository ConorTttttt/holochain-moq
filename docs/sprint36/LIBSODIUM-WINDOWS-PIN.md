# Windows libsodium pin

Status: **AUTHORISED by the owner on 2026-12-23 and applied** in commit `1a608ff`, for Windows dependency provisioning only. The signature
check, the trusted key, the SHA-256 check and the stop on a mismatch did not change.

## Result on Windows

[Run 51384923882](https://github.com/ConorTttttt/holochain-moq/actions/runs/51384923882) on `1a608ff`: **PASS**, 10 minutes.

| Step | Result |
|---|---|
| Signature and SHA-256 of the archive | Pass |
| Native MSVC build of `holochain-moq-app-web` | Pass |
| `codec-av1` process diagnostics | 3 passed |
| `screen-linux` Windows stub | 6 passed |
| `app-web` security, configuration and integration | 45 passed |
| Built-in JavaScript tests | 101 passed |
| Frontend type check, tests and build | 109 passed |

The workflow selects the Windows-relevant Rust tests: 126 other `app-web` and 15 other `codec-av1` tests are filtered out there and run on Linux only. The
release build step runs only on `main` or by hand, so it was skipped. The linker warns (LNK4099) that `libsodium.pdb` is not next to the
library. That affects only debug information.

The rest of this document is the investigation from before the approval.

## Recommendation

Pin the **point release** instead of the rolling "stable" archive:

| | Proposed | Alternative: replaced archive | Old pin |
|---|---|---|---|
| File | `libsodium-1.0.22-msvc.zip` | `libsodium-1.0.22-stable-msvc.zip` | `libsodium-1.0.22-stable-msvc.zip` |
| SHA-256 | `3e03a726fac4bc09cb61d8f29d658ef7a5eca0811de59082130414f7ca2e4279` | `5e8b2c5f40476640fa422852f04aa5bc9d70911cf239b3ddc81f9f5e0e5bcf4e` | `cebf89a1366a4c292aea311bb03cb27714de90d2b104b1e5388e53a179efe744` |
| Size | 17,690,194 | 42,870,750 | unknown |
| Signed (UTC) | 2026-04-09 22:11 | 2026-12-21 12:05 | 2026-12-20 21:38 (from an earlier Windows CI log) |

Reasons:

1. **It should not change again.** Upstream rebuilds the "stable" file in place. It has now replaced a reviewed pin twice in three days
   (see also `CONSOLIDATED.md`), so any pin on it will break again. The point release has not changed since April.
2. **It is what Linux builds already use.** The source bundled in `libsodium-sys-stable` 1.24.0, whose checksum is in `Cargo.lock`, has a
   `src/` tree identical to the 1.0.22 release. Windows and Linux would then run the same library source.
3. The library has the same path in the ZIP (`libsodium/x64/Release/v143/static`), so only the file name and the digest change.

What it gives up: the changes made to "stable" since April. The change log lists speed-ups, AVX-512 code, build fixes, extra guards
against compiler-made branches (named for 32-bit PowerPC, RISC-V and unusual compilers) and `sodium_misuse()` no longer calling an
application handler under a lock. It names no vulnerability.

If the owner prefers the replaced archive, the evidence below supports it as well, but it can change again. Version 1.0.23 exists since
21 December. It adds post-quantum signatures and is a larger change than this problem needs.

## Evidence

| Check | Result |
|---|---|
| Origin | Downloaded over verified TLS from `download.libsodium.org`, the host the workflow uses |
| Signature | Valid for both files, checked with a separate program (Python `cryptography`, Ed25519 over BLAKE2b-512) including the signed file name and time. A modified copy is rejected |
| Key | `RWQf6LRCGA9i53ml…Y7GFO3`: the same value in the workflow and in `libsodium-sys-stable` 1.24.0, fixed by `Cargo.lock`. The key also validates the source bundled in that crate |
| Contents | Only `.h`, `.lib`, `.dll`, `.pdb`, `.exp` and `.ilk` files; no scripts or programs, no absolute or parent paths. The stable ZIP adds builds for VS 2019 (v142) and VS 2026 (v145), 80 files; none was removed |

The library that CI links, `x64/Release/v143/static/libsodium.lib`:

| Property | 1.0.22 release | Replaced stable archive |
|---|---|---|
| SHA-256 | `62815491f5ef88e83a14194358d8e9a6cd01b7f43b646fcb59a647bd12c88621` | `917f80a28708dd77ef129001bf3c453bd154739c59f610ac9998fd8bbb5cf777` |
| Objects, all x64 (`0x8664`) | 142 | 144: adds `chacha20_dolbeau-avx512`, `salsa20_xmm6int-avx512` |
| Compiler build | 19.44, 35225 | 19.44, 35230 |
| C runtime | `LIBCMT` | `LIBCMT` |
| Defined symbols | 967 | 973: adds the two AVX-512 tables and constants, drops the internal `_aes_lut` |
| Symbols needed from Windows and the C runtime | 33 | The same 33 |
| The 750 functions declared by the Rust binding | All present | All present |
| Functions exported by the DLL | 759 | The same 759 |
| Library version | 26.4 | 26.4 |

The public headers differ in comments, `nonnull` attributes and one include. No type, constant or function signature changed.

## What could not be verified

- **The old archive itself.** Upstream overwrote it and no copy was found, so the replaced file could not be compared with it. The
  Web Archive is not reachable from this environment. All that is left is its earlier review (commit `8e4a911`): 144 x64 objects in the
  same library, member paths, headers and symbol list equal to the 19 December build. The new stable file also has 144. The comparison above uses the signed point release instead. A copy may still
  exist on a machine that followed `docs/WINDOWS-VIEWER-SETUP.md` (`%LOCALAPPDATA%\moq-qa\sodium`); its SHA-256 would start with `cebf89a1`.
- **That the binaries come from the published source.** There is no reproducible MSVC build here. Trust rests on the signing key.
- **Linking and tests on Windows** with the replaced stable archive.

## The change

In `.github/workflows/ci-windows.yml`, two values:

```diff
-          $File = 'libsodium-1.0.22-stable-msvc.zip'
+          $File = 'libsodium-1.0.22-msvc.zip'
-          $SodiumSha256 = 'cebf89a1366a4c292aea311bb03cb27714de90d2b104b1e5388e53a179efe744'
+          $SodiumSha256 = '3e03a726fac4bc09cb61d8f29d658ef7a5eca0811de59082130414f7ca2e4279'
```

The message "Libsodium stable archive changed" was left as it is.

Not part of the approval, still to do: `docs/WINDOWS-VIEWER-SETUP.md` also downloads the rolling archive, without a digest. Do not just change the name there: it uses
`SODIUM_DIST_DIR`, for which `libsodium-sys-stable` 1.24.0 only accepts the "stable" file name. That guide has to move to `SODIUM_LIB_DIR`,
as the workflow does. `docs/sprint25/CI-RUNBOOK.md` still describes the older `SODIUM_DIST_DIR` method.
