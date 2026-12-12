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

The owner-approved [PR #385](https://github.com/bren-wp/Ghost-FTP/pull/385) adds authenticated copy-count metadata and reserves deterministic transfer identities before continuous sync admission. The original implementation commit is `21643b9fa2a976403223b42d030b3381a54ed2c2`. Existing legacy authenticated record bytes are preserved. Regression tests cover identity stability after database reopen, distinct generations and legacy records. Execution is pending candidate CI. This does not yet authenticate per-operation outcomes, persist full operation manifests, resolve unknown outcomes, or verify destination contents.

## High-priority next work

Enforce GitHub branch protection requiring PR reviews and all mandatory status checks; confirm Windows/Linux signing and install/upgrade/rollback evidence; test authorized cloud tenants; verify SSH/FTPS identity and protected vaults under failure; benchmark large concurrent transfers; and complete keyboard/screen-reader/resize QA.

See [Stable policy](../release/STABLE_RELEASE_POLICY.md), [installer QA](../qa/INSTALLER.md) and [cloud live acceptance](../qa/CLOUD_E2E.md). This static review is not an independent penetration test.
