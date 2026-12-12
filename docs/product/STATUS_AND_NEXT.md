> **Current source: Ghost FTP v1.0.3 Stable candidate; previously published v1.0.2. Stable publication requires exact-source CI and package verification; signing and installed-device acceptance are reported separately.**

# Ghost FTP — Project Status & Recommended Next Work

The [current release catalog](../releases/README.md) records published editions; the [production acceptance register](../audits/PRODUCTION_ACCEPTANCE_1.0.1.md) tracks source and native evidence. No untested functionality is marked complete.

## Active product

Windows 10/11 x64 and Linux x86_64: FTP, explicit FTPS and SFTP, saved sites, local/remote browsing, transfer queues, synchronization, editor, SSH terminal, supported cloud adapters, preferences and OS credential protection. Operations depend on protocol and provider; see the [desktop feature matrix](../handbook/FEATURE_MATRIX.md).

## Current priorities

- Resolve failed exact-head CI and verify all mandatory distribution artifacts and source lineage.
- Complete persistent bidirectional synchronization, baseline and conflict resolution, including explicit dry-run and native failure tests.
- Complete durable native scheduling, cross-restart transfer recovery and transactional state handling.
- Verify installed Windows/Linux behavior, OS credential vault, authorized real cloud providers and security/performance regressions.
- Preserve user data, original branding and all supported localizations; verify real functional options.

See the [capability roadmap](CAPABILITY_ROADMAP.md) for detailed scope and evidence. Stable manual distribution is signing-independent; automatic update verification remains signature-required. Older status snapshots are retained in Git history, not active instructions.


## Candidate CI reconciliation

CI reconciliation (9 December 2026): at `9b375e235bf0d52cbd6692d5606525f1691af095`, Linux quality, Windows hardening and candidate formatting failed on the same rustfmt diff in `commands.rs` and `transfer.rs`. Apply the exact formatter output from [candidate CI](https://github.com/bren-wp/Ghost-FTP/actions/runs/48407112238) without changing synchronization behavior, hash validation, dependency versions or release gates. The guarded missing-download path requires a fresh comparison after interruption, verifies session/root identity and reviewed content, and commits a baseline only after final observations match. Complete bidirectional transfer, remote conditional promotion, conflict resolution and crash recovery still require native acceptance.
