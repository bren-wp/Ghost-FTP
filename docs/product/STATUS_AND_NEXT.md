> **Current source: Ghost FTP v1.0.2 Stable candidate; previously published v1.0.1. Stable publication requires exact-source CI and package verification; signing and installed-device acceptance are reported separately.**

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
