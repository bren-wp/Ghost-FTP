> **Active development source:** Ghost FTP 1.0.4 Stable (Windows/Linux). Publication is determined by GitHub Releases.
> **Previous canonical release:** v1.0.3.

# Ghost FTP 1.0.4 — desktop production-readiness assessment

> **Active source:** Ghost FTP v1.0.4 Stable candidate. **Previously published release:** v1.0.3. Supported platforms: Windows and Linux.

**Status: Stable-channel development candidate; independent production acceptance remains pending.** See [0.99.65 liveness/remote upload audit](../audits/SESSION_LIVENESS_REMOTE_UPLOAD_AUDIT_0.99.65.md) for pending large/parallel transfers and native vault acceptance. Source metadata is not evidence of a published release. Always check the [GitHub Releases index](https://github.com/bren-wp/Ghost-FTP/releases). All 59 owner-approved visual references (30 Windows, 29 Linux) require controlled native exact comparison; responsive and accessibility acceptance remain independent. Current documented reference evidence is 0/59.

| Boundary | Current automated evidence | Remaining independent acceptance |
| --- | --- | --- |
| Windows desktop | Native build, NSIS/MSI/portable, selected smoke and Win32 filesystem checks | Authenticode, Windows 10/11 install/upgrade/rollback, credentials and data preservation |
| Linux desktop | Native ELF/AppImage/DEB/RPM, selected package lifecycle and native QA | Package authenticity, supported distros, locked keyrings, WebKit/Wayland/X11, upgrades |
| Rust, React and Go | Build, source tests, Clippy, typecheck and static security/dead-code audits | Threat review, fuzzing, load/crash tests and external security assessment |
| FTP/FTPS/SFTP | Actual localhost protocol roundtrip with TLS/SSH identity regressions | Diverse real servers, large files, interference, cancellation and recovery |
| Cloud integrations | Source adapters and mocked HTTP/provider cases | Authorized account-based provider tests and token refresh/revoke |
| Local files | Staging and no-overwrite safety regression cases | Adversarial filesystem race, full disk, power loss and rollback on real volumes |
| UX | Genuine native captures and interaction contracts | Accessible controls, high DPI/zoom, responsive windows and manual usability |
| Release | SHA-256 inventory, exact commit CI and immutable tags | Real publisher identity, signed update path, production install and rollback |

## Candidate evidence

The owner-approved [PR #385](https://github.com/bren-wp/Ghost-FTP/pull/385) adds authenticated copy-count metadata and reserves deterministic transfer identities before continuous sync admission. The original implementation commit is `21643b9fa2a976403223b42d030b3381a54ed2c2`. Existing legacy authenticated record bytes are preserved. Regression tests cover identity stability after database reopen, distinct generations and legacy records. The six candidate workflows (quality, protocol E2E, native build, Windows hardening, native vault integration and native vault failure injection) reported success on `5d9e690b746f6bc97126dec2267d35f4130fa3d5`; the historical README screenshot workflow was skipped. See [quality run 5282](https://github.com/bren-wp/Ghost-FTP/actions/runs/49010647429). These results apply to that commit only, not subsequent changes. This does not yet authenticate per-operation outcomes, persist full operation manifests, resolve unknown outcomes, or verify destination contents.

Commit [`46785f7`](https://github.com/bren-wp/Ghost-FTP/commit/46785f76aa67c5558c88282cacb1c845fabe2632) adds a native three-way decision-coverage guard to both missing-file planners before transfer admission and regression coverage for incomplete decision maps. Implementation is present; execution of the new regression and exact-head CI remain unverified at the time of this record. The guard does not establish durable per-operation evidence or complete bidirectional acceptance. No independent native or provider acceptance is inferred from the previous CI results.

The six candidate workflows also succeeded on `c2a7c9075431bcb395bf730df445a60d1d8ce8c8` ([quality #5284](https://github.com/bren-wp/Ghost-FTP/actions/runs/49013232887)); the historical screenshot workflow was skipped. The continuous-sync journal now includes the exact planned copy/delete manifest and connection profile identifier in the authenticated record and redo, retaining legacy serialization and deterministic transfer identifiers. The executor checks the exact plan and profile before mutation. The serialized journal/redo is bounded to 64 MiB and oversized plans fail before admission. This is intent evidence, not authenticated per-operation results or complete recovery. New regression execution and exact-head CI remain pending.

The six candidate workflows succeeded on `61b36f1aa79796e1f1a408bba7d376b4fc60404f` ([quality #5287](https://github.com/bren-wp/Ghost-FTP/actions/runs/49021965307)); the historical screenshot workflow was skipped. The new continuous-sync result transition authenticates the complete ordered set of copy acknowledgements from the live transfer manager and the acknowledged prefix of successful delete responses. Copy evidence is persisted before any planned delete, and each delete response is recorded before the next delete. Completion requires all manifest operations to be acknowledged. Earlier authenticated formats are preserved. These acknowledgements are not independent source/destination hashes or proof of a remote delete after an ambiguous response; interrupted generations still fail closed and need explicit recovery. Rewriting the bounded manifest for each delete requires measured large-plan acceptance; new regression execution and exact-head CI remain pending.

A further guard checks the current authenticated journal and absence of unresolved redo before initial admission and on repeated copy acknowledgement. The continuous-sync source history replacement checks the complete acknowledgement set and its durable record inside the same immediate SQLite transaction as the inventory write. This prevents a stale or incomplete acknowledgement set from authorizing a new source snapshot. It does not make the external vault, remote mutations and source-history commit one atomic distributed transaction. No independent content verification or full recovery acceptance is claimed.

## High-priority next work

Enforce GitHub branch protection requiring PR reviews and all mandatory status checks; confirm Windows/Linux signing and install/upgrade/rollback evidence; test authorized cloud tenants; verify SSH/FTPS identity and protected vaults under failure; benchmark large concurrent transfers; and complete keyboard/screen-reader/resize QA.

See [Stable policy](../release/STABLE_RELEASE_POLICY.md), [installer QA](../qa/INSTALLER.md) and [cloud live acceptance](../qa/CLOUD_E2E.md). This static review is not an independent penetration test.
