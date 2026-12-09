# Ghost FTP release process — Windows/Linux desktop

**Active source:** 1.0.2 Stable candidate. **Previous canonical public release:** v1.0.1. All 19 mandatory distribution artifacts must be verified; the signed updater contract remains independent. Check GitHub Releases for the actual newest published edition; development version numbers do not prove publication.

The single source of truth is `version.json`. A new version requires synchronized desktop metadata, a matching `docs/releases/<version>.md` file and exact-source CI evidence. If the source version has merged but is **not** yet published, the release-repair path may reuse that unpublished version only under the repository's immutable-lineage checks.

## Automatic Stable releases with verified source provenance

The release trigger permits one of two source-provenance conditions:

- GitHub confirms `main.protected=true`, **or**
- GitHub's commit-to-pull-request API returns **exactly one merged pull request** into `bren-wp/Ghost-FTP/main` with a `merge_commit_sha` exactly equal to the triggering current-main build SHA.

The unprotected branch alternative rejects direct pushes, stale builds, unmerged or cross-repository PR associations, and ambiguous commit provenance. Both alternatives still require same-commit successful Windows/Linux builds, source-quality and dependency tests, live FTP/FTPS/SFTP security tests, Windows hardening, immutable release metadata checks, signed-updater coherence where configured, and independently verified artifact SHA-256 checksums. No earlier failed workflow run or nonexistent release may be counted as published.

Applying strict repository protection remains **recommended**, tracked separately by [issue #320](https://github.com/bren-wp/Ghost-FTP/issues/320), but is no longer required for the verified merged-PR release path.

## Protect the main branch (repository owner)

The owner is encouraged to configure GitHub branch protection under [issue #320](https://github.com/bren-wp/Ghost-FTP/issues/320) for server-side prevention of direct pushes. Run `bash .github/scripts/enable-main-protection.sh --check` to verify live rules; owner-only `--apply` requires GitHub Administration:write. See the [operational protection procedure](BRANCH_PROTECTION_302.md). The verified merged-PR release path above enforces exact provenance and CI without claiming the repository itself is protected.

## Required exact-source gates

1. Build and run Windows/Linux native package and installer smoke checks.
2. Pass source quality, dead-code/security regression tests, frontend typecheck/build, Rust workspace tests/Clippy, Go tests and FTP/FTPS/SFTP protocol E2E.
3. Pass GitHub release governance and verified artifact inventory tests; never skip a failed gate by labeling a different source stable.
4. Confirm the source SHA is current main and equals the build/artifact provenance, and previousPublishedVersion matches the numerically newest immutable public edition.
5. A successful main-branch `Ghost FTP native build` can trigger `Ghost FTP release` through `workflow_run`. The workflow waits for all remaining successful, same-SHA gates before publishing.
6. Publish only after *all* artifacts have nonzero sizes, canonical filenames, signed-updater group coherence (if configured), SHA-256 checksums and independent GitHub asset digest checks.

## Release assets (current Windows/Linux)

Windows x64: Portable EXE, Setup EXE, MSI, ZIP bundle and native QA ZIP. Linux x86-64: native ELF, AppImage, DEB, RPM and tar.gz. Include full source ZIP, desktop-source ZIP, updates ZIP, documentation ZIP and SHA-256 manifest. The exact required inventory is defined by `.github/scripts/release-artifacts.json`.

Optional signed updater files are all-or-nothing: Windows installer signature, Linux AppImage signature, authenticated latest.json and Update-Service ZIP. If signing is unavailable, publish the verified unsigned manual installable packages as **Stable** (GitHub prerelease=false), with checksums. Omit the unavailable signed updater bundle; never install unsigned automatic updates.

Use the official [Releases index](https://github.com/bren-wp/Ghost-FTP/releases) and verify the highest published numeric version. **Never delete or move published tags or change release asset bytes.** Historical editions retain their original platform assets and historical source notes as immutable evidence; subsequent editions are Windows/Linux only.

## Security and acceptance

Windows Authenticode and Linux package signing are independent publisher-identity evidence, not prerequisites for Stable manual distribution. Data-preserving upgrade/rollback, cloud-provider consent/refresh, stress/crash recovery, accessibility and installed-device evidence must be reported honestly. A passing static scan is not a penetration test. Required exact-source CI and package integrity gates remain mandatory.

Every successfully verified merged change must have a new edition, but an unverified release must remain unpublished rather than bypass security and integrity gates. GitHub Actions failures must be diagnosed from actual failed steps before merging.

## Stable distribution channel

Verified new releases are Stable regardless of package signing. The [Stable release policy](STABLE_RELEASE_POLICY.md) controls signing-independent distribution. Missing historical editions remain unverified and must not be recreated; present historical assets retain their immutable checks. Current and predecessor release verification remains mandatory.
