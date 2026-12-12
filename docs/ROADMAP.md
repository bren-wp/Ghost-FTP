# Ghost FTP — Windows/Linux development roadmap

**Development candidate:** v1.0.3 Stable; previously published v1.0.2. **Stable channel:** v0.99.90 onward after successful verification; signing and installed-device evidence are tracked separately.

## Development priorities

See the [capability and acceptance roadmap](product/CAPABILITY_ROADMAP.md) for implementation order, product gaps and verification requirements.

1. File transfer integrity: reject unsolicited partial HTTP/cloud GET responses, validate stream length before writes, sync staging, then advance remote hash verification where available, transfer resume/restart, orphan cleanup and stress tests.
2. Security and dead-code quality: strict SSH/FTPS identity, protected credentials, safe file operations, dependency analysis and independent audits.
3. Windows/Linux quality: working UI controls, keyboard and accessibility support, multi-size layouts, genuine installed native-app validation and real protocol tests.
4. Stable distribution: exact-source CI, verified packages and SHA-256, target-OS installation and upgrade/rollback evidence, live provider acceptance; OS package signing is independent of Stable publication and automatic updates require signatures.

The former mandatory design-reference pixel comparison is retired. Real screenshot provenance, responsive behavior, file-safety protections and functional validation remain mandatory.

See [Stable release policy](release/STABLE_RELEASE_POLICY.md) and [production readiness](status/PRODUCTION_READINESS.md).
