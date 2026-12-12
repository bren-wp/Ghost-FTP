<!-- Ghost FTP by Brendigo -->

## 1.0.4 — 12 December 2026 (unpublished development candidate)

- Bind continuous sync copy identities to the authenticated generation and plan before native transfer admission. Preserve legacy journal serialization and extend restart identity regression coverage.
- Synchronize application and release metadata to the next sequential version without modifying published tags, release assets or third-party dependency versions.
- Full native recovery, per-operation outcome verification and independent acceptance remain pending.

## 1.0.3 — 11 December 2026 (published Stable distribution on 12 December 2026)

- Persist the latest loaded editor recovery draft on close, including after undo to a clean buffer. Keep the editor open on persistence failure and serialize close with save.
- Retain the native asynchronous write gate inside the blocking disk worker across caller cancellation; add a deterministic cancellation regression.
- Reconcile the sequential version metadata after the published v1.0.2 release. No dependency, branding, user-data or CI gate changes. Exact-head native acceptance remains pending.

## 1.0.2 — 9 December 2026 (development notes; published 10 December 2026 with 19 assets)

- Apply the exact CI rustfmt patch for guarded missing-file downloads; preserve reviewed SHA-256, session/root checks and fresh-review requirements. Native acceptance remains pending.

- Use non-replacing transfer policy for synchronization copies reviewed as Missing; existing one-way replacement semantics remain unchanged.
- Format the regression test and synchronize release metadata without altering the immutable v1.0.1 tag.
- Native synchronization acceptance, conditional remote promotion and crash recovery remain pending.

## 1.0.1 — 8 December 2026 (development candidate notes; subsequently published Stable)

- Preserve distinct legacy scheduler snapshots and changed source data after successful native migration; retain empty malformed records without automatically dispatching transfers.
- Add regression tests and an initial 30-area production acceptance register. Full native acceptance and publication remain pending.

## 1.0.0 — 8 December 2026 (published Stable distribution)

- See [release notes](docs/releases/1.0.0.md) for development changes and remaining independent acceptance gaps. GitHub Releases confirms the 19-asset publication; existing release files and tags remain immutable.

## 0.99.99 — 4 December 2026 (published Stable distribution; independent acceptance noted below)

- Remove user-facing repository links and reject GitHub destinations in the product external-link command; retain official product support and signed-update verification.
- Recover transfer scheduler initialization after transient storage or IPC failure without notification flooding; preserve legacy schedules until migration succeeds.
- Add regression tests and source contracts. Native acceptance remains pending.

## 0.99.98 — 3 December 2026 (published Stable distribution; independent acceptance noted below)

- Preserve legacy transfer schedules if migration persistence fails and retain the loaded configuration if cleanup fails.
- Refuse unsupported Agent permissions instead of returning success without changing files.
- Confine Linux Agent single-target permissions to pinned, non-link filesystem objects.

## 0.99.97 — 1 December 2026 (published Stable distribution; independent acceptance noted below)

- Preserve edited transfer schedules during pending retries; retry transient Downloads resolution errors.
- Serialize sync pair changes and refresh snapshots.
- Validate file manager names and octal permissions; preserve relative paths.
- Harden File Properties and multi-file operation handling; full native acceptance remains pending.

## 0.99.96 — 1 December 2026 (published Stable distribution; independent acceptance noted below)

- Serialize per-session disconnect requests, invalidate stale health probes and suppress new probes during teardown.
- Wait for native teardown before reconnecting; do not report a successful disconnect when native IPC rejects.
- Add production-store regression tests and an initial functional option audit matrix. Native acceptance remains pending.

## 0.99.95 — 30 November 2026 (published Stable distribution; independent acceptance noted below)

- Bound v1 backup input reads and add explicit persistent native witness pin enrollment and fail-closed verification. Native admission, replay protection, streaming AEAD and transactional restore remain outstanding.

## 0.99.94 — 30 November 2026 (published Stable distribution; independent acceptance noted below)

- Add an optional offline Ed25519 witness status receipt and explicit public-key fingerprint verification against a caller-supplied challenge, installation scope, unsigned counter and root. Reject wrong keys, changed state, invalid signatures and oversized or duplicate-key JSON. Existing witness databases and the legacy operator proof workflow are unchanged. Native update enforcement, authenticated proof submission, durable enrollment, key rotation and installed rollback remain outstanding.

## 0.99.93 — 30 November 2026 (published Stable distribution; independent acceptance noted below)

- Fix recurring release metadata audit for the 19-asset Stable distribution using the shared versioned asset contract.
- Preflight the SQLite WAL checkpoint before replacing update intent; bound recovery-record reads and keep post-update database checks off the async runtime. Add blocked-reader and byte-limit regressions.
- Require a newly generated, independently decryptable AES-256-GCM/Argon2id recovery archive before a signed native installation. Verify the promoted archive and SQLite snapshot; associate its UUID with the durable update intent. Recovery passwords are user-provided and not persisted. Installed rollback, complete credential migration and cross-device restore remain unverified.
- Bind the recovery generation UUID and exact source/target version lineage inside the authenticated encrypted archive; reject valid but mismatched generations before SQLite restore preflight. Legacy manual archives remain readable. This is a per-generation manifest, not an independent anti-rollback catalog or a verified OS installer rollback.
- Promote zeroize to the shared Windows/Linux dependency and fix the test path borrow. Persist the latest verified recovery receipt (generation, source/target and ciphertext SHA-256) in the strict OS vault, independent of SQLite; verify readback and reject missing anchors with existing generation evidence or startup journal/head disagreement. This is a bounded latest-head foundation, not a full historical catalog or installer rollback.
- Add a monotonic recovery counter, write-once OS-vault receipts, and a two-phase pending/committed publication under the cross-process recovery lock. Reconcile only matching prior/new journal identities and retry the SQLite checkpoint before committing the anchor. This does not yet authenticate the entire historical inventory or execute native installer rollback.
- Bind every new recovery receipt to its predecessor using a domain-separated SHA-256 digest scoped to the installation. Verify the complete numbered receipt chain in constant working memory, reject missing/changed history and detect stale heads when the next receipt survives. The verification budget is 4096 receipts; no automatic deletion or rollover. Legacy counter-zero heads are supported, but unchained multi-entry candidate histories require manual review. A full OS-vault rollback still requires an independent external witness; native installer rollback and transactional restore acceptance remain outstanding.
- Remove the fixed 4096-receipt admission limit; add write-once, domain-separated SHA-256 segment checkpoints every 256 receipts, linked to the prior segment and boundary receipt. Publish checkpoint before committing the vault head and verify checkpoints during the full constant-working-memory history walk. No history is deleted or skipped. The walk remains linear; pre-existing candidate histories missing mandatory boundary checkpoints fail closed and need verified migration. An external witness, sublinear proof engine and installed rollback remain outstanding.
- Add an immutable aligned-subtree Merkle index in the OS vault, with a canonical prefix root bound to the committed publication, logarithmic receipt inclusion validation, and idempotent index migration after full legacy receipt-chain verification. Keep the existing linear full-history check and segment checkpoints. The external witness, user-facing historical proof export, native rollback and restore transaction remain outstanding. Fix Rustfmt and Clippy is_multiple_of diagnostics.
- Reconstruct both authenticated Merkle prefix roots from shared aligned subtrees and require append-only consistency before committing any new indexed recovery generation. Test uneven and power-of-two prefixes, equal roots, invalid counts and altered shared nodes. Correct the existing inclusion regression to mutate a node actually read by the proof and apply the exact CI Rustfmt corrections. The proof is internal; an independently provisioned witness, portable proof format, streaming encrypted archives and installed rollback are still outstanding.
- Regression-test missing mandatory updater aliases and preserve immutable historical assets.

## 0.99.92 Stable — 27 November 2026 (published Stable distribution)

- Restrict initial signed updater artifact URLs to the exact canonical platform/version release asset; retain mandatory signature verification.
- Emit every structural clone candidate group and nonoverlapping location by default; disclose omissions for explicitly limited reports.
- Verify SQLite health after observing the update target on restart, without modifying the recovery record.
- Refresh published download links and distinguish current QA packages from historical screenshots.
- Reject inconsistent source sizes even when a provider repeats an ETag; regression-test incremental planning with unchanged, modified and missing files.
- Synchronize active cloud, installer and production-readiness documentation with the actual published predecessor.
- Require versioned Windows Update EXE and Linux Update DEB/RPM full-installer aliases in every release from v0.99.92; enforce byte identity and embed them in the standalone web root. Preserve the existing signed automatic updater contract.
- Explicitly release the test-only credential ledger OS lock after closing SQLite; regression-test an inherited descriptor without weakening exclusive admission.

## 0.99.91 Stable — 27 November 2026 (published)

- Fail closed on inconsistent checksum catalogs or truncated manual installation packages.
- Record installer sizes and hashes in deterministic deployment metadata and extend regression tests.
- Block direct downloads of stale, portable and unrelated files using an exact-release Apache allowlist.
- Preflight the native transfer queue before signed installation and restart; defer scheduled retries and reject duplicate update operations.
- Serialize native transfer preparation and updater maintenance; refuse updates after potentially lingering canceled workers until restart.
- Record source/target update intent before installation and surface incomplete-update recovery notices without modifying user files.
- Protect remote editors, backup/restore and folder-sync configuration during update preparation; reject staged restores and reserve the recovery setting.
- Gate Mirror deletions on verified copy completion, propagate deletion failures and retain private server archives if a download is not confirmed complete.
- Move signed updater discovery and installation into native Rust; remove direct WebView updater capability.
- Add an advisory structural clone inventory and regression tests to quality CI.
- Refuse native installation when SQLite integrity, durable update intent or full WAL checkpoint cannot be established.
- Apply all pending database migrations atomically; preserve the original schema and data on later-step failures.
- Keep uncertain installation failures in recovery-required state and defer transfer schedules until restart; test retry and restart behavior.

## 0.99.90 Stable — 27 November 2026 (published)

- Add the branded EN/HR self-contained update center with real installers and SHA-256 checksums.
- Return HTTP 204 on both update endpoint aliases while no signed updater package is available.
- Require Stable classification for new verified releases regardless of OS signing. Add web deployment smoke checks; preserve the installed updater key and legacy endpoint.

Earlier changelog entries are preserved in [repository history](https://github.com/bren-wp/Ghost-FTP/blob/67cfc6445d986593628b55d6b480bafa25399786/CHANGELOG.md); they are not current downloads. See the [current release catalog](docs/releases/README.md).
