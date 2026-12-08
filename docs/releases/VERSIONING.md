> **Ghost FTP v1.0.1 Stable candidate. Previous public release: v1.0.0. Stable publication requires exact-source CI and package verification; signing and installed-device acceptance are reported separately.**

# Ghost FTP Versioning

Current development edition: **1.0.1 Stable**. Previous published canonical release: **v1.0.0**.

## Rules

- Root `version.json` is the authoritative source version and build metadata.
- Advance SemVer for a new release cycle; an already-active unpublished version may be repaired without a version-only bump.
- `previousVersion` identifies the preceding source version and `previousPublishedVersion` identifies the preceding verified public edition. GitHub's actual highest published numeric version must match the latter before publication.
- A published tag is immutable; never retarget, delete, recreate or replace its binary assets.
- Version synchronization refreshes desktop metadata and canonical Cargo.lock together.
- All new editions on the Stable train must use GitHub prerelease=false after successful exact-source CI and package verification. Missing OS package signatures or updater signing secrets do not change the distribution channel to Preview and must not block verified unsigned manual package publication.
- Never install unsigned automatic updates. Signed updater verification remains independent.

## Current cycle

- Active source/release cycle: **1.0.1**
- Previous canonical release: **1.0.0**
- Previous source version: **1.0.0**.
- Live publication state: GitHub Releases is authoritative.

## Release discovery

Use the [current release catalog](README.md) and [GitHub Releases](https://github.com/bren-wp/Ghost-FTP/releases). CI verifies the exact source SHA, public tag, numeric newest version, package manifest and SHA-256 digests. A missing historical edition is not an available download; archived source provenance remains separate from the current catalog.

See [Stable release policy](../release/STABLE_RELEASE_POLICY.md) and [release process](../release/PROCESS.md).
