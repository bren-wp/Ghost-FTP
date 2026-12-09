# Ghost FTP — production delivery plan

The [current release catalog](../releases/README.md) identifies published and development editions. Supported targets: Windows 10/11 x64 and Linux x86_64.

Use the [capability and acceptance roadmap](../product/CAPABILITY_ROADMAP.md) for implementation priorities and the [production acceptance register](../audits/PRODUCTION_ACCEPTANCE_1.0.1.md) for scope-specific PASS, FAIL, PARTIAL and NOT TESTED evidence.

## Delivery requirements

- Verify real source and UI behavior with exact-head CI and protocol regression tests.
- Complete durable transfer recovery, synchronization, native scheduler, credential storage, provider acceptance and installed-platform validation.
- Preserve user files, settings, credentials and recovery state during upgrades; validate rollback.
- Keep original branding, supported languages and honest feature descriptions.
- Verify every required release artifact, immutable tag and SHA-256 digest before publication.
- Publish verified unsigned manual installers as Stable without requiring signing secrets. Signed automatic updater bundles are separate and must fail closed if signatures are absent or invalid.

Historical delivery plans remain in repository history, not current product scope.
