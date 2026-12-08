<!-- Ghost FTP by Brendigo -->

## 1.0.1 — 8 December 2026 (development candidate)

- Preserve distinct legacy scheduler snapshots and changed source data after successful native migration; retain empty malformed records without automatically dispatching transfers.
- Add regression tests and an initial 30-area production acceptance register. Full native acceptance and publication remain pending.

## 1.0.0 — 8 December 2026 (published Stable distribution)

- See [release notes](docs/releases/1.0.0.md) for development changes and remaining independent acceptance gaps. GitHub Releases confirms the 19-asset publication; existing release files and tags remain immutable.

## 0.99.99 — 4 December 2026 (development candidate)

- Remove user-facing repository links and reject GitHub destinations in the product external-link command; retain official product support and signed-update verification.
- Recover transfer scheduler initialization after transient storage or IPC failure without notification flooding; preserve legacy schedules until migration succeeds.
- Add regression tests and source contracts. Native acceptance remains pending.

## 0.99.98 — 3 December 2026 (development candidate)

- Preserve legacy transfer schedules if migration persistence fails and retain the loaded configuration if cleanup fails.
- Refuse unsupported Agent permissions instead of returning success without changing files.
- Confine Linux Agent single-target permissions to pinned, non-link filesystem objects.

## 0.99.97 — 1 December 2026 (development candidate)

- Preserve edited transfer schedules during pending retries; retry transient Downloads resolution errors.
- Serialize sync pair changes and refresh snapshots.
- Validate file manager names and octal permissions; preserve relative paths.
- Harden File Properties and multi-file operation handling; full native acceptance remains pending.

## 0.99.96 — 1 December 2026 (development candidate)

- Serialize per-session disconnect requests, invalidate stale health probes and suppress new probes during teardown.
- Wait for native teardown before reconnecting; do not report a successful disconnect when native IPC rejects.
- Add production-store regression tests and an initial functional option audit matrix. Native acceptance remains pending.

## 0.99.95 — 30 November 2026 (development candidate)

- Bound v1 backup input reads and add explicit persistent native witness pin enrollment and fail-closed verification. Native admission, replay protection, streaming AEAD and transactional restore remain outstanding.

## 0.99.94 — 30 November 2026 (development candidate)

- Add an optional offline Ed25519 witness status receipt and explicit public-key fingerprint verification against a caller-supplied challenge, installation scope, unsigned counter and root. Reject wrong keys, changed state, invalid signatures and oversized or duplicate-key JSON. Existing witness databases and the legacy operator proof workflow are unchanged. Native update enforcement, authenticated proof submission, durable enrollment, key rotation and installed rollback remain outstanding.

## 0.99.93 — 30 November 2026 (development candidate)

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

## 0.99.92 Stable — 27 November 2026 (development candidate; publication pending)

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

## 0.99.89 Preview — 27 November 2026 (published)

- Require native vault failure injection and Rust native candidate acceptance for every exact main SHA before automatic release promotion.
- Add static release gate regression checks; retain the production credential backend and all historical releases unchanged.
- Align published download links and release lineage with v0.99.88.
- Fix FIFO admission wakeups, reordering while the slot pool is full, and live queue snapshots; add regression tests.
- Share a bounded exponential retry delay with jitter across safe upload and download retry paths.
- Implement queue-local High/Normal/Low priorities and authoritative Transfer Center controls.
- Add work-conserving weighted admission and a matching queue projection to prevent lower-priority starvation.
- Persist selected priorities in the existing transfer ledger and preserve them across retry and restart.
- Bound bandwidth credit at low rates and account correctly for live rate changes and unlimited periods.
- Apply the shared global byte budget to FTP/FTPS data-loop callbacks and full-upload recovery reads.
- Add persisted per-site bandwidth limits for FTP, FTPS and SFTP with Site Manager controls.
- Avoid additive wait time between global and per-site bandwidth budgets.
- Add opt-in adaptive concurrency driven by safe retry feedback and successful completion.

## 0.99.88 Preview — 26 November 2026 (published)

- Recover the four unmerged native-vault security commits: KWallet identity, candidate and production helper buffer zeroization and native CI coverage.
- Preserve absolute POSIX root destinations in synchronization plans; add path regression coverage.
- Document capability gaps and evidence-based Windows/Linux product roadmap.

## 0.99.87 Preview — 26 November 2026 (published)

- Include native C sources and headers in the static security inventory, with regression coverage for the credential bridge and native acceptance harnesses.
- Clarify static audit scope and refresh published Preview download links while retaining screenshot provenance.

## 0.99.86 Preview — 25 November 2026 (published)

- Add a disposable direct libsecret compatibility and lookup benchmark candidate; GNOME lookup-only compatibility passed. Add a test-only Rust integration with cancellable sessions and owner checks; production backend remains unchanged pending acceptance.
- Add test-only encrypted portable ledger-key export and independently trusted receipt verification with read-only recovery reconstruction.
- Add test-only authenticated logical ledger rotation, conservative media topology checks, generation migration and empty-ledger reconstruction.
- Add test-only multi-phase recovery generation publication and authenticated manifest selection, preserving all old copies.
- Add test-only native anchor and authenticated checkpoint exports with no-overwrite retention, independent replay and process-kill lock tests.
- Add a feature-gated append-only transaction ledger candidate with multiple unresolved intents, verified chain/anchor and logical archives.
- Add a feature-gated authenticated persistent mutation intent prototype and deterministic read-only reconciliation tests; native failure injection passed in the preceding candidate.
- Distinguish uncertain dispatched mutations, invalidate sessions after failed readback, and test write/delete acknowledgement interruption with restart reconciliation.
- Add native failure-injection coverage for blocked lookups and provider interruption/restart, an explicit KWallet provider CRUD acceptance harness, and expanded paired recovery measurement configuration.
- Avoid a redundant GC length-marker read while retaining exact chunk lengths, SHA-256 verification and strict deletion semantics.
- Batch superseded and new immutable shard registration with authenticated page reads, capacity preflight and durable per-page read-back; add conflict, overflow, tampering and unpublished-root regression coverage.
- Record raw admission and occupancy-band latency for 128 real persisted journals and archive the native benchmark logs. Align active documentation with the current Preview source and published predecessor.
- Add a regression test for mismatched length and same-size corrupted chunks. Native CI and benchmarks are required before publication.
- Update public links to v0.99.85 and its native QA archive; retain historical screenshot provenance.

## 0.99.85 Preview — published 25 November 2026

- Advance the source version after v0.99.84 was published from an earlier immutable commit; preserve its tag and assets.
- Include the merged 128-active-journal benchmark, fixed-category native helper profiler, strict Linux deletion read-back optimization and paired A/B evidence tooling.
- Paired Linux ABBA CI (45513814163) observed 482 to 457 lookups per promotion, with descriptive median-of-medians duration reductions of 3.31% (1 MiB) and 4.16% (16 MiB).
- The 128-journal native runs and exact-head CI remain separate verification requirements; no stable or physical power-loss certification is claimed.

## 0.99.84 Preview — published 25 November 2026

- Revalidate the live crash probe, original boot identity and checkpoint before an authorized guest hard reset.
- Adapt Linux Secret Service polling to the remaining deadline and profile native helper operations in tests only.
- Bound benchmark fixture memory with streaming generation and verification; add explicit opt-in 100 MiB, 1 GiB and greater-than-4-GiB cases.
- Supervise nonblocking Linux credential pipes and process exit under one deadline; fail closed on inherited pipe EOF stalls.
- Report nearest-rank p95/p99 helper latency with sample counts. Preserve native vault read-back verification and fail-closed behavior.
- Synchronize published release links and source metadata; exact-head CI and native measurements are required before publication.

## 0.99.83 Preview — published 24 November 2026

- Add Connected saved-site filter and direct access to an existing session, without reconnecting or interrupting other sessions.
- Add a clear-search action, reset-filters empty state, visible result count, editable site name, natural sorting and accurate recent-site dates.
- Share saved-site filtering, counting, timestamp validation and Unicode-safe monograms. Do not index authentication secrets.
- Serialize Site Manager profile actions, restrict conflicting edits, mask passwords on site changes and revalidate live sessions before deleting a profile.
- Improve responsive header controls, keyboard focus indicators and accessible sorting and metadata controls.
- Extend saved-site model, privacy and UI wiring regression coverage. Retain cross-platform build, security and real protocol gates.
- Fix Agent configuration staging ownership on exclusive-open failure; preserve the original configuration and another writer's file. Guard Sites against mismatched selected/draft details and edits during save. Update the native Linux source contract for the extracted selector.

## 0.99.82 Preview — published 23 November 2026

- Prevent file/folder uploads from being enqueued onto a previously active server when a native file picker remains open during connection changes.
- Handle native save-dialog errors during transfer-history export, including failures before the backend export begins.
- Reject malformed timestamps and non-finite clear boundaries in the recent transfer log while keeping unfiltered history available for repair.
- Precompute natural filename sort keys once per record, including Windows and POSIX paths; retain original record identities and stable tie order without changing the native queue.
- Add regressions for invalid timestamps, a 10,000-entry history, and native transfer dialog/session handling. Preserve the manual dependency policy and all existing release gates.

## 0.99.81 Preview — published 23 November 2026

- Advance the source version after v0.99.80 was published concurrently with the dependency-bot removal PR. Preserve the published immutable tag and assets.
- Retain removal of automatic Dependabot version-update PRs and the temporary npm auto-commit workflow. Preserve CI security checks, Tauri compatibility guards and reviewed dependency lockfiles.
- Harden transfer bandwidth average computation against overflow for large finite samples, avoid intermediate object allocation, and cover extreme and tiny samples with production graph regression tests.
- Synchronize current documentation and previous-release lineage to v0.99.80.

## 0.99.80 Preview — published 23 November 2026

- Refresh compatible npm dependencies with clean npm ci, UI/transfer regression tests, TypeScript type checks and frontend build, preserving the reviewed picomatch CVE-2026-112366 hardening.
- Increase Dependabot checks to daily across npm, Cargo, GitHub Actions and both Go helper modules.
- Keep Rust/npm/Go/release/install metadata synchronized to the next immutable Preview; new release requires exact-head Windows/Linux native and FTP/FTPS/SFTP gates.
- Explicitly defer disruptive React 19, TypeScript 7 and Tauri 2.12 migrations pending reviewed lockfile updates and real cross-platform acceptance.

## 0.99.79 Preview — published 22 November 2026

- Quote Linux systemd Remote Agent service paths and each argument independently; escape systemd percent, dollar, quote, and backslash syntax.
- Quote Windows Scheduled Task arguments with the Windows backslash/quote parsing rules instead of joining raw arguments.
- Reject control characters to prevent service-definition newline injection.
- Add Linux/Windows quoting and injection regression tests; retain separate native service installation acceptance.
- Add read-only service-status inspection and fail-closed Remote Agent installation/uninstallation feedback without generating an identity during help/status/cleanup.
- Upgrade live transfer bandwidth charts with real 48-sample telemetry, no fabricated values, peak/average metrics, high-contrast axes and screen-reader descriptions.
- Improve Disk Usage treemap high-DPI rendering, keyboard navigation, strict geometry for oversized or malformed file sizes, responsive map/list layout and exact utilization bars.
- Add production graph-math and real treemap-layout regression suites to the mandatory frontend QA workflow; native Windows/Linux screenshot acceptance remains pending.

## 0.99.78 Preview — published 22 November 2026

- Check global Remote Agent job admission before OS spawn, rejecting duplicate IDs without ever starting or overwriting an untracked child process.
- Limit active detached jobs to 32 per pinned controller; preserve the 256-job daemon ceiling, never evict live jobs and safely reclaim finished entries when capacity is full.
- Add deterministic per-controller/global saturation tests and a concurrent duplicate-start regression, pending verified native CI execution.
- Synchronize Preview source version and release documentation; retain fail-closed release requirements and independent platform acceptance.


## 0.99.77 Preview — published 22 November 2026

- Expand authentic FTP/explicit FTPS loopback tests to prove same-session reauthentication, terminal explicit Disconnect, and fresh authenticated connection with preserved binary content and distinct session identity.
- Inject a real streaming source failure into a unique FTP/FTPS staging sibling, reauthenticate, assert existing remote target contents survive unmodified and clean partial staging data.
- Add single-session streamed 16 MiB + 17 B full-file SHA-256 upload/download on Linux FTP/FTPS/SFTP and Windows FTP; retain existing 1/4/8 independent connection matrix and separate opt-in >4-GiB testing.
- Improve strict 59-screen visual comparison: `--require-exact` fails on any RGB channel mismatch, including a one-unit pixel difference. Add focused Python regression tests to native Linux build CI.
- Native device parity 0/59, physical >4-GiB network faults, real OS vault persistence, and authenticated external cloud providers remain separately unverified.

## 0.99.76 Preview — published 22 November 2026

- Make the actual real-network parallel FTP/FTPS/SFTP integrity test runner drain all started transfers after any independent worker fails, rather than dropping a JoinSet and aborting sibling sessions.
- Preserve the first worker failure and its cause after all started workers finish, with a new deterministic Tokio regression proving this behavior.
- Retain actual FTP/FTPS/SFTP and Windows SHA-256/length checks, 1/4/8 parallel-worker matrix and the explicitly opted-in >4-GiB stress scenario.
- Real external cloud providers, physical >4-GiB fault injection, Windows/Linux vault reconnection and native pixel-perfect UI acceptance remain separately unverified.

## 0.99.75 Preview — published 22 November 2026

- Make overwrite prompts responsive at the native 480 px minimum window width without changing wide-screen layout.
- Wrap long or bidirectional filenames so untrusted names do not overflow the confirmation dialog.
- Add an explicit, accessible Copy destination directory path control with truthful success/error notifications.
- Explain when remembered conflict actions silently affect future file collisions; preserve safe cancel and unique queued dialog identities.
- Add automated regressions for compact layout, accessibility, clipboard behavior and safety messaging.
- Publication requires all exact-head Windows/Linux native, FTP/FTPS/SFTP, security and immutable release gates.

## 0.99.74 Preview — published 22 November 2026

- Prevent repeat destructive confirmation and file prompt actions through synchronous guards that remain held until successful dismissal; release guards safely after a failed action.
- Reuse the shared file-ui confirmation component and accessible dialog focus hook from the desktop shell instead of maintaining duplicate implementations.
- Handle Escape once, prevent unintended Enter form submission, and retain the existing desktop toast and shared inline error feedback.
- Remove unused Tauri JavaScript filesystem and shell plugin dependencies from both package.json and the resolved lockfile; native Rust transfer/path permissions remain unchanged.
- Improve conservative Rust dead-code analysis to handle nested block comments, raw string delimiters and character literals, with regression fixtures.
- Split 400+ Agent Bridge Rust tests into their own module; reject malformed/oversized Agent file previews, validate reported byte lengths and fix exact-size truncation flags, with regressions.
- Correct Agent Bridge HTTP status reason phrases for failed requests and add code-level tests for common success and error statuses.
- Correct 0.99.73 published lineage across Windows/Linux documentation, reconcile current EULA/LICENSE distribution addendum and add legal, visual and focused code audit checklists.
- This is **source-only** until exact-commit CI and Windows/Linux native/FTP E2E acceptance pass. Approved 1:1 visuals, signed updates, independent commercial licence review and GitHub main protection remain separate acceptance work.

## 0.99.73 Preview — 21 November 2026 (published Preview)

- Fix Sites wasting screen width on Windows/Linux because legacy CSS reserved a third column for a two-panel UI.
- Make the populated Sites list and details fill the available viewport; use content-width breakpoints for smaller native windows.
- Replace duplicated no-sites/profile placeholders with one wider onboarding card and all three functional setup actions.
- Extract `SiteManagerEmptyState.tsx` and `site-manager-layout.css`; add a Sites geometry/action regression check.
- Maintain mandatory security, dead-code, Clippy, real protocol E2E and native packaging CI; no unverified 1:1 visual or dependency-upgrade claims.

## 0.99.72 Preview — 21 November 2026 (published Preview)

- Move transfer-length, HTTP wire-metadata validation and object-store progress guards into a dedicated `transfer/integrity.rs` module, while preserving existing transfer/public interface behavior.
- Move ~2,100 lines of transfer regression tests to focused files, including HTTP integrity and transfer behavior; keep all prior coverage and source-only build checks.
- Fail closed on ambiguous repeated `Content-Length` and `Content-Encoding` response headers instead of accepting the first header value.
- Add negative tests for duplicated HTTP wire metadata and preserve staging, resume, no-overwrite, cancellation and safe error redaction policies.
- **Candidate only:** Rust/Clippy, native Windows/Linux builds, security/dead-code audits, protocol E2E and physical installation/visual acceptance still require independent verification.

## 0.99.71 Preview — 20 November 2026 (published Preview)

- Replace unqualified Windows `rundll32.exe` invocations for external links and editor file associations with direct `ShellExecuteW`, with COM initialization and a blocking worker for external URL opens.
- Reject oversized/deceptive `ghostftp://` links, uncontrolled parameter counts, decoded control characters and URL userinfo/ports/fragments before forwarding to the frontend.
- Preserve split UTF-8 code points and stderr/stdout boundaries in SSH terminal output; remove biased select scheduling for better receive fairness.
- Extend repository-wide security gates with negative regression tests for Windows shell lookup, deep-link parser limits and SSH terminal decoding. Retain full source-level dead-code and security audit reports, native Rust/Go/TypeScript checks and platform acceptance requirements.
- Remove two unreferenced legacy v8 concept comparison Python tools after confirming they are no longer called by build/release/QA workflows; retain actual native screenshot verification.
- No claim of signed Stable release, complete remote-transfer integrity or certified physical Windows/Linux validation. See `docs/audits/WINDOWS_SECURITY_PERFORMANCE_0.99.71.md`.

## 0.99.70 Preview — 18 November 2026 (development candidate; publication unverified)

- Harden the independent npm development-dependency audit against incomplete/failed registry responses and missing dependency paths.
- Add negative security tests for unknown advisories, unapproved `braces` exceptions, production dependency exposure and malformed audit data.
- Preserve independently verified `picomatch` local parser checks while the upstream advisory situation is reassessed; both named advisories have been withdrawn but a withdrawn advisory is not proof of a patched package.
- Carry forward the v0.99.69 sampled-source upload protections unchanged. Real Windows/Linux UI, full-file verification, physical large-file transfer and signing acceptance remain separate outstanding requirements.

## 0.99.69 Preview — 17 November 2026 (source changelog; verify GitHub Releases for publication)

- Capture an additional bounded SHA-256 fingerprint of each FTP/FTPS/SFTP local upload source and verify it before staging promotion and across automatic retries.
- Detect common same-size, timestamp-restored source mutations that metadata-only guards would miss. Small files are fully sampled; large files are only sampled at beginning, middle and end. This does not guarantee full-file or remote integrity.
- Add regressions for restored timestamps and Linux sparse file lengths larger than 4 GiB without allocating or transferring 4 GiB of data.
- Keep existing staged promotion, explicit Disconnect, remote overwrite policy, retry and credential behavior; independent native large-file and vault acceptance remains outstanding.

## 0.99.68 Preview — 15 November 2026 (source changelog; verify GitHub Releases for publication)

- Reject C0/C1 control characters in upload leaf names while retaining valid Unicode filenames; add Rust regression tests.
- Correct active documentation of the already-published v0.99.67 release, retaining the immutable publication and a dated historical erratum.
- Document missing main-branch protection in [Issue #296](https://github.com/bren-wp/Ghost-FTP/issues/296) and record outstanding native transfer, credential and UI acceptance. No claim of verified full security or completed physical testing.
- Advance source/build/update manifests on a new immutable version line rather than reusing the existing published v0.99.67 tag.

## 0.99.67 Preview — 14 November 2026 (published)

- Protect final Done, Error, Canceled and Skipped transfer records against late worker/progress callbacks. A concurrent Cancel cannot be overwritten by stale successful finalization.
- Serialize in-memory transfer status mutation and SQLite ledger writes so a delayed active-progress snapshot cannot persist after a terminal state.
- Serialize user-driven Retry actions and allow explicit requeue only for canceled/error records.
- Keep one local FTP/SFTP source identity snapshot across a whole automatic retry sequence, preventing a changed source from silently becoming the next file revision.
- Keep the Windows/Linux Tauri main window hidden until the first React mount, initialize the first-frame dark/light canvas in HTML and permit a single main-window reveal; add negative startup regression tests and an installed-platform video acceptance checklist.
- Add regression tests for Cancel/Done races, short successful responses, terminal SQLite preservation, and security-audit guards. Native 4+ GiB/concurrent fault injection and credential-vault acceptance still require real hardware and hosts.

## 0.99.66 Preview — 14 November 2026 (published)

- Create each new SFTP staging file exclusively from byte zero even after Pause/Resume or Retry; never trust a prior attempt's saved progress on a newly named staging file.
- Block FTP/FTPS/SFTP upload promotion after ordinary source-file changes, symlink swaps or same-size replacement using source metadata and OS file identity.
- Avoid blindly auto-replaying cloud, Agent, WebDAV and SaaS uploads after ambiguous network failures until provider-level idempotency is proven; manual retry remains possible.
- Add source-integrity regression tests and an expanded large-file/parallel native OS acceptance matrix. Source metadata verification is not equivalent to cryptographic SHA-256 verification.

## 0.99.65 Preview — 14 November 2026 (published)

- Continue monitoring the health of opened FTP/FTPS/SFTP sessions while the application is running; recover a stale FTP/FTPS control connection with at most one fresh authenticated attempt per probe.
- Explicit Disconnect now prevents FTP and SSH transport resurrection from late reconnect requests.
- Stage FTP/FTPS/SFTP uploads in unique sibling files, verify size and bytes transferred before attempting a final server-side rename; preserve existing final destination during failed staging. Unsupported rename-over-existing fails safely rather than deleting the original.
- Record explicit overwrite intent in persisted/manual upload retries. Older saved upload retry records default to no overwrite permission.
- Add native liveness and staging tests; [security findings](docs/audits/SESSION_LIVENESS_REMOTE_UPLOAD_AUDIT_0.99.65.md) and [Windows/Linux acceptance matrix](docs/qa/LARGE_TRANSFER_AND_VAULT_ACCEPTANCE_0.99.65.md) distinguish implemented safeguards from unverified operating-system/server behavior.

## 0.99.64 Preview — 14 November 2026

- Create Agent delta-upload patch files exclusively, preventing truncation of preexisting local files or following planted symlinks.
- Restrict failed delta-upload cleanup to files owned by this attempt; never delete preexisting files when exclusive creation fails or the planner worker cannot prove ownership.
- Require exact per-chunk byte acknowledgements for Agent delta patch writes. Reject short and oversized acknowledgements.
- Verify a completed Agent delta upload against a fresh remote stat, the daemon's total reconstructed bytes, and the planned reused-byte count before reporting success.
- Add regression tests for existing files, symlinks, mismatched acknowledgements and incorrect completion reports. Extend security audit contracts to preserve these checks.
- Preserve profile persistence after restart, credential-vault integration, and the v0.99.63 transfer/folder safety checks; retain all Windows/Linux quality, protocol E2E and native build gates.

## 0.99.63 Preview — 14 November 2026

- Reject local symlinks and special files before scheduling any recursive folder upload; use symlink-aware filesystem metadata so selected directories cannot silently upload linked files from outside their tree.
- Stop swallowing remote folder-creation errors: verify that an already-existing directory is listable, otherwise abort before queuing file transfers.
- Never unlink an existing unowned staging file or symlink when exclusive download staging creation fails; add retry/cleanup regression tests.
- Fix the desktop startup path: explicitly reload previously saved profiles from the durable native store into the React connections list on every application launch; surface a clear error instead of silently showing an empty list.
- Verify that saved connection profiles, stable identifiers, startup settings and manual rail order survive dropping and recreating the profile store (app restart).
- Recover the previous valid profile snapshot read-only if an interrupted metadata commit temporarily removed profiles.json, preserving the last saved connections instead of silently displaying an older or empty list.
- Refuse dangling symbolic links at the profile store/backup location and preserve the original profile files for manual repair.
- Extend repository-wide static security gates and tests for folder preflight, safe staging cleanup and persistent-profile recovery. Keep OS credential-vault handling and user data schema unchanged.
- Continue immutable Preview release policy, exact-SHA CI, native Windows/Linux packaging and real FTP/FTPS/SFTP protocol acceptance gates.

## 0.99.62 Preview — 14 November 2026

- Harden native Agent daemon delta accounting against integer overflow, reject symlink/non-file destinations and preserve unowned staging paths on failure.
- Secure Agent delta reconstruction on both desktop and daemon: exclusively create output and preserve all pre-existing user files and symlinks, including on failed validation.
- Verify reconstructed delta bytes and durability, then atomically replace an existing real-file destination or use atomic no-replace promotion for a missing destination. This avoids a missing-file window during updates while refusing existing symlinks.
- Refuse empty or oversized Agent delta chunks before writing beyond the requested byte range.
- Use exclusively created Agent patch files and remove only temporary files owned by the current operation after errors.
- Extract download staging, local no-replace promotion, durability verification and backup handling to `transfer/download_staging.rs` for maintainability.
- Add regression cases for colliding outputs, symlinks, incomplete staged delta data and invalid remote chunk lengths.
- Strengthen cross-platform security scanning rules and retain all existing quality, protocol E2E and native build release gates.

## 0.99.61 Preview — 13 November 2026

- Extract remote-path validation, safe filename checks and recursive directory safety into `transfer/path_safety.rs` without changing public transfer APIs.
- Fix a concurrent recursive-download directory creation race: accept an already-created directory only after checking it is a real directory, never a symlink.
- Extract profile credential-vault access and durable metadata export from `commands.rs` into `commands/profile_security.rs`, retaining legacy vault key identity and existing IPC commands.
- Move Agent Bridge localhost HTTP request framing into `bridge/http_request.rs`; reject lossy UTF-8 decoding, malformed request lines, folded/invalid headers, and non-numeric Content-Length.
- Limit concurrent Agent Bridge HTTP request handlers to 32 to bound slow-client resource consumption.
- Add regression tests for concurrent directory creation, symlink rejection, HTTP framing and connection-capacity behavior.
- Expand fail-closed static security contracts for the new modules and publish a scoped security/dead-code audit with unverified acceptance clearly marked.
- Retain Preview-only release semantics, immutable published tags and all Windows/Linux protocol and native build gates.

## 0.99.60 Preview — 13 November 2026

- Fix recursive folder downloads from remote filesystem root `/`: valid absolute descendants were previously rejected by normalized-prefix validation.
- Preserve fail-closed checks for unsafe child path components, traversal, duplicate separators, and reserved local device names.
- Add positive and negative regression tests for absolute remote-root downloads.
- Keep Preview publication, immutable tags, exact-SHA CI, Windows/Linux package verification, and Stable signing safeguards intact.

## 0.99.59 Preview — 13 November 2026

- Consolidate active Windows/Linux cloud and installer guidance; retire misleading current support claims for historical platforms without deleting archived QA evidence.
- Add exact-version desktop documentation regression checks in GitHub Actions.
- Refresh the production-readiness matrix with explicitly outstanding Authenticode, Linux package trust, vault, provider and installed-machine acceptance.
- Record a prioritized repository-wide inventory and security/dead-code/maintainability improvement plan with explicit evidence limitations.
- Preserve source and release security checks, immutable tags, real protocol E2E and native distribution gates.

## 0.99.58 Preview — 13 November 2026

- Harden Windows PE executable preflight using architecture-consistent optional headers and complete section-table bounds.
- Reject malformed Linux ELF executable metadata and incomplete program-header tables before publishing.
- Verify ZIP end-of-central-directory records and real directory-entry signatures, rejecting truncated or misleading archives.
- Open release artifacts with no-follow semantics on supported systems; compare the opened file identity and reject size/timestamp mutations during validation.
- Expand on-disk package-format regression tests while preserving immutable Preview releases, full SHA-256 verification, real platform builds and existing Stable signing requirements.

## 0.99.57 Preview — 13 November 2026

- Rebuild the public README around clear product benefits, genuine Windows/Linux screenshots and all portable/installer formats.
- Refresh desktop and installation documentation with SHA-256 checks, Linux runtime caveats and a straightforward package selector.
- Reject mislabeled or truncated Windows PE executables, MSI, Linux x86_64 ELF/AppImage binaries, DEB, RPM, ZIP and gzip packages before publishing.
- Add automated binary-format regression tests while preserving strict Preview/Stable signing and immutable release safeguards.

## 0.99.56 Preview — 13 November 2026

- Fail closed when full-file HTTP/WebDAV/cloud GET downloads return unsolicited 206 Partial Content, 204 No Content or any status other than 200 OK; also reject unexpected Content-Range on 200.
- Apply the complete-response guard to HTTP, WebDAV, Dropbox, OneDrive, Google Drive and Box before creating local staging files.
- Check declared Content-Length and u64 transfer counters before writing each chunk; sync downloaded staging bytes to disk and verify expected/received/on-disk lengths before promotion.
- Add unit regressions for partial, empty, unexpected ranged responses, oversize chunks and overflows, plus a real loopback HTTP 206 fixture.
- Generate a new UUID-scoped sibling staging file for each non-resumable download attempt, remove failed attempt files before retry, and create all whole-file staging files exclusively; protects existing files from accidental clobbering and pre-planted symlink targets.
- Add staging collision, retry isolation, destination preservation and Unix symlink regression tests without changing SFTP verified-byte resume.
- Preserve Skip/Rename overwrite policy through queueing, manual retry and crash recovery; enforce a final atomic no-replace promotion if another process creates the destination after the initial check. Agent non-overwrite mode bypasses destination-modifying delta sync and removes rejected staging files.
- Add regression tests for local creation races and legacy retry descriptors that default safely to no-replace.
- Continue the Windows/Linux production stability audit. Stable publication requires independently validated signing, upgrade/rollback and live-provider acceptance; this remains an unsigned Preview candidate.

## 0.99.55 Preview — 12 November 2026

- Retire mandatory design-reference pixel comparisons from active product documentation and release acceptance. Keep real native UI, interaction, responsive layout and accessibility verification.
- Create a concrete future Stable release policy: Windows/Linux signing, reproducible exact-commit gates, installed upgrades and rollback, credential/keyring behavior, trusted protocol/server validation, and release integrity. Stable cannot be declared until evidence exists.
- Remove obsolete mandatory visual-reference contract from documentation checks while preserving historical release provenance and genuine screenshot origin.
- No Stable classification has been granted; the source stays Preview until the independent release-security gates are implemented and passed.

## 0.99.54 Preview — 12 November 2026

- Validate S3/object-store streamed downloads against the exact GET response metadata rather than relying on a potentially stale or unavailable directory-listing estimate.
- Reject extra streamed bytes before writing them, reject truncated payloads and local persistence mismatches, and durably flush/sync the staged file before final promotion.
- Add Rust unit regressions for exact, truncated, oversized, zero-length and overflowing object download counters. Existing rollback and staging protection remain.
- No claims of independent live cloud-provider testing or pixel-perfect UI acceptance; Windows/Linux CI and real-protocol tests must pass before any publication.

## 0.99.53 Preview — 12 November 2026

- Protect Linux Secret Service credential operations from blocked stdin pipes and overlarge subprocess output by supervising processes and bounding reads.
- Preserve legacy keyutils migration, read-back verification and fail-closed vault behavior. Add Rust regression coverage for blocked helper I/O.
- Release with exact-source Rust/Clippy, frontend, protocol E2E and Windows/Linux native build checks; independent OS keyring tests remain outstanding.

## 0.99.52 Preview — 12 November 2026

- Fix leaking SSH PTY map entries after remote terminal closure and make the 32-session capacity limit atomic across concurrent opens.
- Preserve remote exit codes without duplicate `terminal://exit` events, and avoid awaiting channel sends while holding the terminal registry lock.
- Add a session capacity regression test; native/live SSH and complete security, dead-code and visual acceptance remain outstanding.

## 0.99.51 Preview — 12 November 2026

- Secure Shopify, HubSpot and Dynamics 365 REST calls before attaching bearer or Admin API credentials: reject cross-origin, downgraded, credentialed or fragment-bearing URLs; reject credential-bearing redirects. This also protects HubSpot task-status links supplied by API responses.
- Prevent automatic 429/5xx retries of POST, PUT, PATCH and DELETE in the shared cloud throttle. Only safe read methods can retry, avoiding duplicate creates, uploads or destructive operations after ambiguous provider responses. Add Rust regression coverage and a real loopback 503 POST test.
- Bound Shopify/Dynamics client-credentials token expiry to one day and reject blank bearer tokens, with a u64::MAX regression case.
- Improve Transfer Center responsiveness for large histories: a stable bounded top-k log selector replaces sorting and copying every persisted transfer on each update; preserve backend transfer identity, tie order and user selection. Add UI selector tests.
- Keep the authentic 14 Windows/Linux README images and link newer genuine v0.99.50 native CI captures, with 59/59 visual references explicitly pending pixel-diff acceptance. Maintain no new macOS distributions and preserve historical tags/assets.
- Full dead-code/security audit, Rust workspace tests/Clippy, TypeScript, FTP/FTPS/SFTP E2E, Windows hardening and native Windows/Linux builds remain mandatory release gates. v0.99.50 is the prior public Preview.

## 0.99.50 Preview — 12 November 2026

- Make GitHub release publication resilient to a newly pushed tag temporarily returning HTTP 404 from the Git-ref API. Retry only bounded 404 propagation; immediately fail on an unexpected error or visible different commit SHA. Never force-move a tag or bypass checksum/signing gates.
- Add executable regression tests for delayed tag visibility, wrong immutable SHA, permission failure and persistent 404 to the existing release-governance test suite.
- Rewrite the product README with clearer benefits, Windows/Linux installation formats, protocol/cloud safety boundaries, direct support links, and **14 preserved genuine Windows/Linux screenshots** with authenticated capture provenance and newer real QA artifact links. No synthetic images.
- Add a complete **59-screen Windows/Linux visual acceptance ledger** (30 Windows, 29 Linux) from the pinned reference inventory. Acceptance remains pending until actual installed screenshots and RGBA pixel differences can be measured; do not claim 0% mismatch.
- Update public-facing cloud/QA/production-readiness documentation. Keep previous release tags, binaries, SHA-256 history and deprecated-platform archives immutable.
- New release is allowed only after exact-source quality, Rust/Clippy, security/dead-code, protocol E2E, Windows hardening, native installer tests and checksummed artifact publication. Last public predecessor: v0.99.49.

## 0.99.49 Preview — 12 November 2026

- Guard OAuth token response parsing against provider-controlled extreme `expires_in` durations: use saturating timestamp arithmetic rather than an unchecked addition that could overflow or crash login/refresh.
- Reject blank access tokens; treat blank refresh tokens as absent so the caller preserves a valid existing refresh token when appropriate. Keep all token bytes private and preserve the OS keychain contract.
- Correct the browser callback text so it does not claim a successful cloud connection before the authorization code has been exchanged for a token.
- Add Rust regressions for blank credentials, extreme and negative token expiry, and empty refresh tokens.
- Preserve Windows/Linux-only distribution, existing genuine native screenshots and original historical release tags; no new macOS outputs. Required release artifacts remain 15, plus four optional signed-updater files only when complete.
- Full live-provider, long-duration stress, device pixel parity, accessibility and production signing remain unverified; publish only after exact-source CI and release integrity checks. Previous public Preview: v0.99.48.

## 0.99.48 Preview — 12 November 2026

- Fix immutable release-lineage CI failure caused by a post-publication README change retaining the already tagged v0.99.47 version. Preserve the historical tag, all published binaries and checksums unchanged.
- Synchronize Windows/Linux version information across Tauri/Rust, TypeScript, Go, installer and update metadata without third-party dependency upgrades.
- Clarify current README privacy/security guidance and current-version documentation while retaining authentic native screenshot provenance.
- Publication remains gated by exact-source native Windows/Linux builds, quality/security/dead-code checks, FTP/FTPS/SFTP E2E, Windows hardening, Preview metadata verification and real SHA-256 asset checks. This is an unsigned Preview, not verified pixel-perfect production software. Previous public release: v0.99.47.

## 0.99.47 Preview — 11 November 2026

- Fix four destructive desktop confirmation paths (saved Sites, duplicate files, disk usage deletion, and Snippets): return the real asynchronous operation to the shared ConfirmModal, so its busy state and close behavior match actual backend completion rather than closing before the request completes.
- Saved Sites deletion is pinned to the original profile ID across live selection/reload changes, and backend failures propagate to ConfirmModal for an in-place retry without duplicate error toasts. Keep the protected selected site visible until successful deletion.
- Prevent the Find Duplicates parent Escape handler from dismissing the workspace while the delete confirmation is visible or its backend delete is active.
- Extend UI hardening regression checks for awaited callbacks, failure propagation, and Escape handling.
- Add an authenticated manual GitHub Actions trigger for *metadata-only*, SHA-256-verified Preview classification recovery following external release record edits. Never rewrite tags, installer bytes, archive bodies, asset IDs, checksums or historical sources.
- Keep 59 Windows/Linux concept screenshots unverified pending real 1:1 acceptance; physical-device/provider and production signing checks remain necessary. Public predecessor: v0.99.46.

## 0.99.46 Preview — 11 November 2026

- Align Windows WebView2 and Linux WebKit/GTK **New Connection → Protocol** selector styling: same dark field surface, option foreground/background, and one shared decorative chevron while retaining the native keyboard-accessible `<select>` with real SFTP/FTP/FTPS values and the existing change handler.
- Preserve operating-system forced-colors/high-contrast accessibility by restoring the native dropdown arrow and system palette in that mode.
- Add regression assertions for the real native control, color scheme, options, non-interactive icon and forced-colors fallback. Preserve direct Files startup, credential protections and transfer behavior.
- The source mismatch baseline is the genuine Windows/Linux v0.99.43 New Connection screenshot pair (46.5378% different RGBA pixels across full 1290×852 images), **not** reference-art acceptance; a new installed v0.99.46 visual audit is still needed.
- Previous public Preview: v0.99.45. Release only after exact-head CI, authentic package SHA-256 inventory and post-publication validation. No claim of 59/59 pixel-perfect parity or production signing.

## 0.99.45 Preview — 10 November 2026

- Fix credential redaction in Windows/Linux desktop diagnostics when quoted JSON, plain assignment or CLI secret values contain escaped quotation marks; never expose the trailing portion of a password or OAuth token.
- Fail closed on unterminated quoted secret values by redacting through the end of the diagnostic instead of leaving a readable suffix.
- Add regression cases for escaped and malformed credential values, retaining existing 64 KiB input cap, signed cloud URL handling and sensitive log masking.
- Preserve FTP/FTPS/SFTP, direct Files startup without a splash, installed native packages and macOS compatibility. Previous public Preview: v0.99.44.
- Native CI, protocol, security, quality, device acceptance and 59-reference visual comparisons remain separate gates; do not infer stable/production certification.

## 0.99.44 Preview — 10 November 2026

- Fix a Windows/Linux recurring transfer scheduler edge case where a daily or weekly schedule started during a nonexistent spring DST local time (for example Europe/Zagreb 02:30 on 29 March 2026) and was previously blocked forever.
- Only the nonexistent wall-clock occurrence is skipped; later daily and weekly occurrences remain eligible on their chosen local time and weekday, while impossible one-time transfers remain blocked.
- Add real calendar regression tests for gap-day starts and following valid occurrences, retaining existing fall DST deduplication, wake/resume checks and direct Files startup without splash.
- Preview predecessor: public v0.99.43. Release requires full exact-head native, security, protocol, documentation and post-release checks; 59-screen pixel-perfect acceptance and production signing remain unverified.

## 0.99.43 Preview — 10 November 2026

- Redact OAuth client secrets, ID tokens, session tokens and client assertions in plaintext, JSON, command-line and URL diagnostic output.
- Treat an AWS security-token-bearing cloud URL as sensitive in its entirety to avoid exposing private resource paths.
- Add regression tests; preserve FTP/FTPS/SFTP behavior, Windows/Linux direct-to-Files startup and macOS compatibility.
- Previous published version: v0.99.42. New release requires exact-head cross-platform, protocol, security, dead-code and post-release checks.

## 0.99.42 Preview — 10 November 2026

- Advance source and release metadata past immutable public v0.99.41, preserving its tag and original build artifacts.
- Add a pinned, SHA-256-verified recovery for one modified historical macOS release asset filename; reject any mismatched size, ID, tag, digest or complete published checksum manifest before making a metadata-only correction.
- Retain strict Preview classification and full 21-artifact release integrity validation; add a regression test for unverified asset-name drift.
- Preserve Windows/Linux direct Files startup without splash; production signing, real-device acceptance and all 59 visual-reference comparisons remain unverified.

## 0.99.41 Preview — 10 November 2026

- Remove the Windows/Linux startup splash overlay and artificial 620 ms delay; show the real Files workspace on the first React paint. Keep Rust initialization, transfer listeners, settings migration, notifications, deep links and updater loading unchanged.
- Retire obsolete splash QA routing in Rust/Tauri, Linux Xvfb captures and Windows WebView2 captures. Seven genuine native workspace captures remain mandatory; historical splash pixels are preserved for provenance but not displayed as a current application view.
- Fix the HTML document's incorrect zh-CN default locale (`lang="en"`), allowing accessible language metadata to match the primary UI language.
- Improve scheduled transfer checks after wake, window focus, online reconnection and WebView pageshow; retain the existing in-flight/last-run deduplication rules, interval cleanup and DST-safe calendar logic. This does not promise execution when the app is closed.
- Add negative source/runtime QA checks that block splash reintroduction and validate the seven active screenshot contracts; do not invent screenshots or fake server data.
- This patch requires exact-head CI results and real installation QA before stable/production acceptance. Cloud accounts, package signing and 59-screen 1:1 alignment are separate remaining work.

## 0.99.40 Preview — 10 November 2026

- Correct the remaining P0 Preview metadata race: GitHub marked public v0.99.39 `prerelease:false` after its successful SHA-256 and post-release verification. All 21 assets remained present. The external actor or mechanism causing that later edit is not established.
- Repair recent fully checked desktop Previews not just immediately after release but also on main push, scheduled metadata checks and external release edits. Preserve published artifacts, tags and immutable SHA-256 provenance.
- Before PATCH, verify source version at immutable tag, exact release asset inventory and downloaded SHA256SUMS. Add strict separation between metadata-repair mode (accepts misclassified release only to correct it) and post-release acceptance (requires `prerelease:true`).
- Re-run post-release metadata check after a delay to detect late changes; keep a scheduled fallback. Do not label unsigned packages Stable or claim verified real-cloud/physical-device and pixel-perfect UI tests.

## 0.99.39 Preview — 10 November 2026

- Fixed the post-release CI mismatch: a canonical asset contract replaces the obsolete minimum of 25, supporting the 21 core desktop packages or the complete four-file optional signed updater group.
- Publication and post-release checks validate exactly the same asset inventory. The public checker downloads the actual SHA256SUMS file and verifies asset names, nonzero sizes, upload states and every remote SHA-256 digest.
- Regression tests cover complete/partial manifests, checksum corruption, unexpected packages, symlinks and missing artifacts.
- Preserved Windows/Linux client functionality, existing macOS preview packaging and immutable historical releases. Android remains retired.
- No claim of stable production signing, live-provider coverage, or 1:1 pixel-verification for 59 references.

## 0.99.38 Preview — 10 November 2026

- Prevent repeat release publication failure: skip directories and symlinks under `dist/` in BOTH upload and remote SHA-256 loops. Retain exact 21-file inventory, checksummed immutable drafts and no signed-updater fallback.
- Windows/Linux Transfer Center: last-hour and last-day filters now exclude future-dated and non-finite imported records; all-history view keeps entries available for support.
- Added targeted shell file-selection and transfer timestamp boundary regressions; existing FTP/FTPS/SFTP, Windows/Linux build, security and dead-code suites remain mandatory.
- README keeps genuine Windows WebView2 and Linux WebKit screenshots with original native-capture provenance; none are fabricated, and no 0% pixel-parity claim is made.
- v0.99.37 is the published predecessor with 21 desktop assets. Android remains removed.

## 0.99.37 Preview — 9 November 2026

- Windows/Linux scheduled transfer clock/date logic rejects nonexistent DST wall times rather than silently shifting an operation; stale checkpoints are rebased after editing a schedule.
- Release publishing resumes complete matching draft assets and checks every remote SHA-256; HTTP 422/retry ambiguity no longer requires wiping prior uploads.
- Exact-source release CI filters push-gate runs so a skipped downstream metadata workflow cannot invalidate an earlier successful push audit.
- Marketing README preserves authentic native Windows WebView2 and Linux WebKit captures and source-version provenance. No design mockups are presented as real application screenshots.
- v0.99.36 was successfully recovered and published without retargeting its immutable Git tag; Android remains retired.
- Production signing, real cloud-provider credentials, end-user hardware acceptance and pixel-perfect comparisons are not certified.

## 0.99.34 — Windows/Linux transfer byte integrity and full-code audit (Preview; 6 November 2026)

- SFTP download validates remote source byte length, recorded stream count, durable staging length and post-transfer source length before promoting any temporary file.
- SFTP upload validates source and transmitted byte counts, then confirms the server's final size.
- FTP/explicit FTPS download verifies persisted byte counts and server SIZE where available; upload also refuses incomplete sent-byte results.
- Shared transfer completion no longer fabricates successful progress for partial known-size transfers or zeros unknown-size downloads.
- Redact untrusted remote failure messages before persistence and UI events; signed cloud URLs and bearer tokens are not stored in the transfer history.
- Extend native Rust security regression and repository-wide security checks; document all 13 session variants, honest live E2E coverage, dead-code audit semantics, outstanding resume and cloud provider fault-injection gaps.
- Record exact Windows/Linux v0.99.33 native reference comparison for seven core screens. No unproven 1:1 pixel claims, no mock screenshots.

## 0.99.33 — usable unsigned Windows/Linux packages and honest manual updates (Preview; 6 November 2026)

- Windows and Linux desktop packages remain directly installable without purchased publisher certificates; the user must verify official release SHA-256 checksums.
- A missing *signed auto-updater* offer no longer generates a false “up to date” toast. The Updates view offers the exact official GitHub Releases page for manual desktop installers.
- Keep signed automatic update and downgrade-prevention policy enforced; do not permit arbitrary external URLs.
- Prevent a new update check from overwriting an installed update waiting for restart; redact updater diagnostic messages before logging.
- Add a native updater Zustand regression exercised in GitHub CI and Rust exact-path allowlist tests.
- Update Windows/Linux manual installation, backup, distro prerequisite and upgrade instructions with explicit device acceptance gaps.

## 0.99.32 — Windows/Linux session safety, honest health and native idle performance (Preview; 6 November 2026)

- Bound untrusted Ghost FTP grant manifest and key-install HTTP responses before JSON parsing, disabling proxy traversal that could bypass pinned DNS and expose one-time tokens.
- Reject malformed grant hosts, control characters, empty usernames and invalid ports, with Rust regression coverage.
- Files Quick Connect clears session passwords even after failed handshakes; the native connection banner distinguishes unhealthy, unknown/checking and verified healthy transport states.
- Windows/Linux status clock pauses one-second updates while minimized or backgrounded; explicit focus/visibility refresh retains accurate foreground times.
- Existing Windows setup/MSI, Linux DEB/RPM/AppImage, Android and macOS release/test policies remain unchanged. Pixel-perfect 1:1 and installed-device acceptance require independent native screenshot/interaction evidence.

## 0.99.31 — cross-platform security, privacy, stability and dead-code audit (Preview; 3 November 2026)

- Conservative static code inventory plus targeted runtime hardening across Windows/Linux, Android, macOS, Go compatibility services, CI and the release pipeline.
- Add regression coverage for unsafe local API JSON and symlink-sensitive permission changes; preserve OS keyrings and verified protocol trust policies.
- Maintain explicit limitations: no penetration-test attestation, all-features-on-all-platforms guarantee, or unattended deletion of presumed dead modules.

## 0.99.30 — Windows/Linux genuine UI evidence, Linux package names and secret handling (Preview; 2 November 2026)

- Repair GitHub CI version progression after v0.99.29 was publicly released, without rewriting published tags.
- Extend Linux native Tauri/WebKit screenshot coverage to seven real app workspaces, with CI capture digests and separate image promotion to README.
- Label target Linux distro families on release metadata and document x86_64 limitations.
- Clear inactive connection credentials on FTP/FTPS/SFTP or authentication-mode switches.
- Keep Windows/Linux pixel-accurate and security acceptance pending until exact-source native test and reference comparisons pass.
- [Development release notes](docs/releases/0.99.30.md).

## 0.99.29 — Windows/Linux Cloud Filter registration integrity (development Preview; 2 November 2026)

- Fail closed when the Windows Cloud Filter registration journal is corrupt or unreadable, rather than silently discarding historical sync-root identities.
- Add a regression test for absent, malformed and valid persisted virtual filesystem registration records.
- Review Windows/Linux desktop UI action contracts, existing security/dead-code scanners and release gate coverage. Exact-head validation is required before merge.
- See [0.99.29 release notes](docs/releases/0.99.29.md) and [audit findings](docs/audits/REPOSITORY_AUDIT_0.99.29.md).

## 0.99.28 — Windows/Linux Folder Sync and credential-service reliability (development Preview; 1 November 2026)

- Reject unsupported Windows/Linux on-demand sync in the backend and prevent enabling inert imported configurations.
- Surface unsupported imported on-demand pairs as errors and never register unsupported virtual filesystem roots.
- Bound Linux Secret Service helper processes to 30 seconds; clean up and report stalled credential-vault operations, with regression tests.
- See [0.99.28 release notes](docs/releases/0.99.28.md) and the [Windows](docs/handbook/WINDOWS.md)/[Linux](docs/handbook/LINUX.md) acceptance guides.

## 0.99.27 — post-merge release integrity fix (development Preview; 1 November 2026)

- Pin the 13 currently visible v0.99.24 historical release assets as an explicit unresolved integrity incident without mutating or relabeling the incomplete edition.
- Reclassify the fully source-verified v0.99.25 release as Preview, requiring unchanged SHA-256 asset inventories.
- Block new public releases on a failed release-metadata integrity workflow and exercise the fix with simulated GitHub API regression tests.
- See [release notes](docs/releases/0.99.27.md) and [audit incident](docs/audits/REPOSITORY_AUDIT_0.99.26.md).

## 0.99.26 — whole-repository security, dead-code and documentation review (development Preview; 1 November 2026)

- Reject ambiguous or truncated Agent Bridge HTTP request bodies, browser-origin calls and unbounded read delays.
- Extend whole-repository security code scanner and improve Kotlin/Swift dead-code candidate precision.
- Consolidate active documentation and remove 11 obsolete audit/phase reports, preserving canonical release notes and signed/hashed artifact history.
- See [release notes](docs/releases/0.99.26.md) and [audit report](docs/audits/REPOSITORY_AUDIT_0.99.26.md). Source-level tests are not production certification.

## 0.99.24 — client-only distribution and retired-component cleanup (30 October 2026)
- Remove the standalone Ghost FTP Server, Demo and CLI source trees, service installers, CLI workspace member and retired Windows/Linux packaging steps.
- Remove CLI shell integration and external CLI sync-script controls from the graphical desktop application; retain core client FTP/FTPS/SFTP transfer engines and installed user settings without destructive migrations.
- Narrow the release contract from 39 artifacts to 25 required client, Android/macOS and source/QA assets; keep checksums and immutable source provenance.
- Preserve v0.99.23 and older published releases. Production signing, notarization, real hardware tests, and any remaining macOS transport limitations are NOT asserted complete; version 0.99.24 remains Preview pending exact-head CI and release publication.

## 0.99.23 — native Windows server launch and distribution cleanup (30 October 2026)
- Add an embedded, real **Windows Forms Control Center** for Ghost FTP Server, launched by double-click/no-argument start or `-control-center`; real Start/Stop service management with no browser or WebView.
- Include a separately compiled **native Windows GUI Control Center EXE** and Start Menu shortcut in the Server Setup, with installer smoke tests. Existing secure daemon behavior and Linux systemd packaging remain.
- Restrict **Ghost FTP Demo** to one Windows portable EXE; remove the unsupported Demo Linux packages and the Demo Setup from future release requirements. Keep historical v0.99.22 artifacts immutable.
- Keep Ghost CLI independently distributed as Windows portable/Setup EXEs and Linux standalone/tar.gz/DEB/RPM, sharing the real desktop transfer engine.
- Update the fail-closed public artifact contract to **39 nonempty SHA-256 verified packages**, including the native server Control Center.
- Record explicit incomplete areas: Linux Server GUI, Demo 1:1 production frontend parity, fully WebView-free desktop engine, RBAC, SFTP server, secret synchronization, production signing and visual approval. No false completion claims.

## 0.99.22 — combined Ghost FTP Client + Server + CLI + Demo (development Preview; 29 October 2026)
- Preserve a single sequential release version for all supported clients, the standalone Ghost FTP Server, the official Ghost CLI and the self-contained Ghost FTP Demo.
- Package and verify six real Windows/Linux Ghost FTP Server artifacts in every release: Windows portable + unsigned setup, Linux standalone + tarball + DEB + RPM, with a hardened manually provisioned systemd unit and no default credentials.
- Fix an actual Windows PowerShell CRLF-versus-Linux `sha256sum` incompatibility that blocked the v0.99.22 release despite passing native server tests. Produce LF-only Windows checksums and normalize legacy manifest line endings **without changing executable bytes or hashes**.
- Add a fail-closed allowance for repairing an already-merged but **unpublished and untagged** source version, only with its canonical predecessor truly published; never rewrite a public tag or jump past a missing release.
- Publish real standalone **Ghost CLI Windows and Linux** binaries from the existing shared Rust FTP/FTPS/SFTP/cloud engine rather than implementing an insecure duplicate. CLI uses desktop saved profiles where available locally.
- Add a standalone portable **Windows Ghost FTP Demo EXE** with fictional connected-looking sites, files and responsive branded interface; upload/download/progress/cancel/sync previews execute only against in-memory demo fixtures and are visibly labeled simulated. No outgoing server connections or disk writes.
- Extend release acceptance to at least **43 nonempty verified public assets**, including Server, CLI and Demo, with SHA-256 and exact-source CI checks. No fake file, skipped test or forced release promotion is acceptable.
- Improve the local Ghost FTP Server dashboard with versioned authenticated status API, five responsive views, shared desktop palette/icons/navigation, local-only token isolation and accessibility controls.
- Resolve #246: v0.99.20 and v0.99.21 public GitHub releases are correctly marked Preview; immutable source SHAs and each edition's 25 SHA-256 asset digests verified; do not label unsigned Preview builds stable.
- Clarify Client/Server/CLI/Demo licensing and EULA, publish the security disclosure policy and distinguish real transfers from simulated demonstrations.
- **Still open:** complete multi-user server authorization, an SFTP **server** implementation, release signing/notarization, independently accepted per-screen 1:1 UI comparisons, encrypted cross-device sync of credentials and hardware/production acceptance. Successful source CI is not 100% production certification.

## 0.99.21 — Windows WebView2 native QA target recovery (Preview; 29 October 2026)
- Retry genuine Tauri/WebView2 capture once only when the page debugger target is temporarily missing; preserve all real visual, viewport, filesystem and SHA integrity gates.
- Coordinate an immutable v0.99.20 release before this postmerge hotfix is allowed to merge. No new screen is falsely marked pixel-perfect or stable.

## 0.99.20 — Ghost FTP Server / Windows SCM and secure FTPS (development Preview; 29 October 2026)
- Introduce independent `ghost-server/` Go 1.25 daemon: mandatory explicit FTPS, protected passive data channels, configured user/password and rooted real filesystem reads.
- Create-only FTPS `STOR` with TLS, private staging, upload limits, fsync and an atomic no-overwrite hardlink commit; `MKD` requires explicit write opt-in.
- Optional `-allow-destructive` (requires `-allow-uploads`) enables root-confined regular-file DELE, empty RMD and no-overwrite file-only RNFR/RNTO; default remains read-only and all unsupported operations fail closed.
- Add local-only bearer-token-gated monitoring dashboard with live session, uptime, TLS and write-policy metrics, strict Host/CSP checks, and no persistent browser token storage.
- Add real Windows Service Control Manager lifecycle, manual LocalService registration/unregistration, unsigned NSIS setup/uninstall and portable executable developer artifacts with SHA-256 checksums.
- Test actual Windows service install/start/FTP greeting/stop/unregister and unsigned installer install/uninstall preserving external user data. Validate upload boundaries, traversal, symlinks, passphrase/login throttling, read-only failures and concurrent state.
- Add direct Rust Ghost FTP desktop FTPS client ↔ Ghost FTP Server E2E suite alongside independent curl FTPS interoperability; the final exact-HEAD workflow must pass.
- This remains an unsigned development Preview: complete multi-user ACL, certificate lifecycle, immutable audit retention, supported Windows deployment matrix and production signing are outstanding. Earlier Phase 2/3 gaps (#223 and 0/75 accepted screens) remain separate.

## 0.99.19 — FTP/SFTP overwrite protection and authentic Android visual QA (development Preview; 29 October 2026)
- FTP, explicit FTPS and SFTP rename commands now refuse known existing destinations using a validated full parent inventory before sending a mutating remote request. Safety remains fail-closed when listing fails; server-side race windows still require an atomic rename-if-absent mechanism for complete guarantees.
- Add live FTP/FTPS/OpenSSH SFTP integration regressions that seed an occupied target, verify both byte streams survive rejected overwrites, then complete a non-colliding rename.
- Android Sites adds a functional full-width new-connection action and distinguishes genuinely empty local profiles from a search that returned no matches. Its instrumentation test opens the real editor and rejects nonempty user input in screenshots.
- Audit 7 genuine v0.99.18 Android 480×960 captures and 2 new v0.99.19 native Sync & Backup Windows/Linux captures against the actual user reference. **17/75 source concepts compared, 0/75 independently accepted** pending same-state interaction/accessibility and design review. Native Sync QA archives are attached to the successful previous-head v0.99.19 native build.
- Make real desktop Sync & Backup overview closer to the four-card premium hierarchy with metrics based solely on the existing private sync-store (no invented backups or transfers).
- Fix Clippy `redundant_guards` quality workflow failure in remote destination path validation while preserving strict lint.
- Preserve the legacy 0.99.18 release unchanged. Native Swift macOS identity-verified FTPS/SFTP (issue #223), production signing, fully operational Android mirror sync and 75-screen acceptance remain unfinished release gates; Phase 4 is not started.

## 0.99.18 — fail-closed fallback recovery (development Preview; 28 October 2026)
- Reject malformed saved-site/settings JSON and non-regular/symlinked state files; recover only from a validated backup.
- Prevent silent empty-workspace resets when the primary is missing but a corrupt backup exists. Only a genuinely absent primary **and** backup gets first-launch defaults.
- Retain unique content-addressed 0600 corruption snapshots without unbounded copies on repeated startups. Add corruption recovery, symlink, and concurrent writer/reader Go regressions; enforce `go test -race ./...` and document residual filesystem/atomicity risks.
- Faza 2: validate FTP/SFTP mutation destinations against traversal, control bytes and Windows path separators; treat case-only FTP filename aliases as potential overwrite conflicts. Native macOS FTP upload refuses incomplete hidden-file inventory while retaining fail-closed FTPS/SFTP behavior.
- Faza 3: upgrade 75-screen visual diff to exact RGBA channel accounting, including one-level opacity changes; record invalid PNG/symlink capture failures separately and support optional `--require-exact` test gate. Add independent Python regressions, preserve screenshot evidence as unverified until real installed-app capture review.
- Preserve original 0.99.17 storage format, all existing platform clients and the exact v8/v10 75-screen concept inventory.
- Keep this edition Preview pending exact-SHA CI, prior public 0.99.17 release, macOS issue #223, real visual evidence and separate Ghost FTP Server work.

## 0.99.17 — recoverable compatibility runtime state persistence (development Preview; 28 October 2026)
- Stage fallback state writes using unpredictable, private, fsynced temporary files; reject non-regular current and backup paths instead of following symlinks.
- Preserve the previous known-good backup until after a successful atomic current-state replacement; a corrupt former state cannot replace a valid backup.
- Add regressions for recovery, failed writes, symlink destinations and the former predictable .tmp overwrite surface.
- Confirm supplied GhostFTP-Premium-Brand-UI(10).zip is byte-identical to audited v8 reference (SHA-256 1cdaea3e60c0ec4b14c3e8fa515351ba0710ee9022060e7f107b8bb9fbf6e877); 75/75 pixel acceptance remains unverified.
- Source remains Preview. Native macOS secure FTPS/SFTP (#223), real 75-screen installed screenshot evidence, Ghost FTP Server, platform signing and full client/server E2E remain unfinished release gates.

## 0.99.16 — precise RGB screenshot diff counts and CI regression coverage (development Preview; 26 October 2026)
- Correct v8 screenshot difference counts for even one RGB-channel value change: compare channel maxima without grayscale conversion/rounding.
- Add synthetic red/green/blue, unchanged and wrong-size Python regression tests, and execute them in the exact-HEAD quality workflow with pinned Pillow dependency.
- Keep the source reference v8 SHA, 30 Windows + 29 Linux + 16 Android design inventory, mock-data exclusion and installed-capture acceptance gates unchanged.
- Synchronize 0.99.16 Preview metadata after verified public v0.99.15. No 75/75 pixel-perfect or production signing claims; native macOS FTPS/SFTP issue #223 remains open.

## 0.99.15 — Android safe filename search (development Preview; 26 October 2026)
- Fix potentially excessive wildcard-regex backtracking in local/remote Android filename search with a bounded glob matcher.
- Preserve filename case options, local-directory traversal bounds, symlink protections, and stale-query cancellation; add JVM security/stability regression tests.
- Update Android, Rust/Tauri, Windows/Linux, macOS shared metadata, installer metadata, release notes, and version lineage from published v0.99.14.
- Remain Preview. Real 75-screen pixel acceptance, native macOS identity-verified FTPS/SFTP (#223), signed Android Play, Windows and macOS production installers remain independent gates; no unsupported certification claims.

## 0.99.14 — 75-screen real-capture pixel audit tooling (development Preview; 25 October 2026)
- Add strict, offline, per-screen RGB pixel-comparison tooling for the existing v8 reference archive covering 30 Windows, 29 Linux and 16 Android concepts.
- Reject unmatched dimensions, duplicate/missing screens and ungrounded screenshot comparisons rather than reporting fabricated 1:1 parity.
- Document the reference archive, exact geometry, real installed capture requirements and the unresolved visual acceptance gaps. Illustrative mockup server names, passwords, connections and progress never become real application data.
- Keep FTP, FTPS and SFTP security, native macOS platform limitations (#223), private user profiles and the published v0.99.13 assets unchanged; 0.99.14 remains a development Preview until all exact-source cross-platform CI and release gates pass.

## 0.99.13 — user-supplied 75-screen v8 reference and cyan Android UI (development Preview; 25 October 2026)
- Adopt the exact newest GhostFTP-Premium-Brand-UI(8).zip with 30 Windows, 29 Linux and 16 Android references. This newer cyan-blue Android design supersedes the old violet mockups.
- Match Android launcher, splash, actual app accent, selection and ripples to #38ABFF and #7EDEFF, preserving verified connection security and private data.
- Add a persistent real 62dp icon-only navigation at the 480dp Android reference width; retain the accessible full drawer and the responsive narrow-phone/tablet modes.
- Add a verified 75-reference SHA256/geometry inventory and an honest per-screen RGB pixel-diff CLI for *real* installed screenshots; six authentic earlier Android captures show substantial remaining differences.
- Preserve functional desktop React Windows/Linux blue tokens, 214px sidebar and 43px navigation rows. Native macOS has no approved visual screens and still has open security protocol issue #223.
- Pixel exactness and production readiness remain unverified for all 75 screens; visual QA and real installed-state interaction tests are required. Preview does not imply macOS notarization or Android Play signing.

## 0.99.12 — Android responsive local search and locale-safe navigation (development Preview; 25 October 2026)
- Correct the Android top Back/Menu control after leaving Site editing by deriving its icon and accessible label from current UI state instead of comparing an English string; this prevents non-English menu regressions.
- Replace blocking main-thread local file enumeration with an asynchronous, bounded DirectoryStream search, with symlink and off-root exclusion, recursion/entry/result caps and cancellation when the user navigates or changes search options.
- Restore responsive selection styling for the Remote/Local search tabs and use 48dp accessible search buttons; show honest progress/unavailable/truncated results from verified app-owned storage.
- Translate four new Android local-search UI messages across 24 languages (96 messages) with placeholder verification, plus new JVM and emulator regression coverage.
- Preserve Ghost FTP v0.99.11 visual/icon and security improvements. Actual screen-by-screen 1:1 acceptance remains pending; native macOS verified FTPS/SFTP issue #223 is still open.

## 0.99.11 — visual brand consistency, accessibility and installer icon integrity (development Preview; 25 October 2026)
- Unify the Android launcher's adaptive foreground, system splash and in-app Ghost symbol with the reviewed violet Android logo geometry; align the adaptive backdrop with the approved midnight palette without replacing the desktop's distinct cyan branding.
- Increase native Android header Back/Add and standard action touch surfaces to a minimum of 48 dp, preserving keyboard/screen-reader action semantics and the approved 52 dp header reference.
- Localize six splash, navigation, status and protocol accessibility labels in all 24 advertised languages, validate placeholders and resource parity, and exercise the accessible touch targets in Android emulator tests.
- Require actual PNG image headers, expected square icon dimensions and bounded ICO directory entries before desktop installer packaging to catch invalid or corrupted branded assets.
- Add shared platform source-contract checks for screen geometry, icon silhouettes, palette tokens and accessibility semantics in Android/quality CI. Preserve all 75 desktop/mobile design entries as unverified until genuine installed captures and screen-by-screen pixel comparisons are completed.
- Preserve secure transport behavior and stored user data; native macOS identity-verified FTPS/SFTP remains blocked by issue #223 until real end-to-end acceptance. This is a development Preview, not full device parity or production signing certification.

## 0.99.10 — Android 24-language accessibility and localization improvements (development Preview; 24 October 2026)
- Translate 15 additional native Android accessibility and workflow strings across all 24 supported languages in dedicated XML resources, including saved sites, navigation, search, transfer controls and screen-reader descriptions.
- Replace another 21 hard-coded Kotlin UI references with Android resource lookups, reducing the measured Activity inline-text debt from 144 to 123 occurrences without changing sensitive protocol strings or saved connection data.
- Extend Android localization regression checks to enforce the same new keys across all 24 locales and prevent absent/empty text; tighten the code-inventory budget to block regressions.
- Preserve all validated 0.99.9 Windows PATH, FTP/FTPS/SFTP and cross-platform security fixes. Native macOS secure protocol issue #223 remains open; Android device-by-device UI and translation QA are not falsely certified complete.

## 0.99.9 — Android batch-rename collision hardening (development Preview; 24 October 2026)
- Start full 24-language native localization: macOS gets a shared 269-key multilingual runtime catalog and localized SwiftUI controls; Android gets 10 newly translated UI labels across 24 languages, resource-based source references and CI parity guards.
- Document unresolved native dynamic text and untranslated copy without claiming fully translated release readiness. Secure FTPS/SFTP issue #223 remains a production blocker for native macOS.
- Windows CLI PATH integration now fails closed on corrupt or non-string HKCU registry values to avoid overwriting user PATH content, with scratch-key regression tests.
- Linux/macOS CLI PATH integration avoids replacing an existing managed link with a symlink to itself, with Unix regression tests.
- Native macOS host validation rejects malformed IPv6 addresses before attempting a connection, with XCTest coverage.
- Prevent remote batch renames from overwriting existing files or directories when the server ignores filename case or normalizes Unicode. Fresh-listing preflight now includes every remote object.
- Reject duplicate/equivalent source selections and malformed relative/traversal-like path components before starting destructive operations.
- Cover case-folded, NFC/NFD, directory and malformed-source regressions in Kotlin unit tests.
- Preserve Ghost FTP identities and earlier public releases. Android 16-screen pixel acceptance, physical-device crash validation and production signing remain open.

## 0.99.8 — Android UI clipping, batch safety and all-platform dead-code scanner (development Preview; 24 October 2026)

- Fix clipped More action caption on live Android 480x960 Files screen with multi-viewport text-bound tests; replace the tiny white About glyph with the shared purple native Ghost vector.
- Reject batch rename number placeholder overflow and NFC/case-insensitive source collisions before remote modifications.
- Fix Rust `#[cfg(test)]` scoping in dead-code reports and extend advisory scan to TypeScript arrows and Go receiver methods.
- Continue all-platform audits and safe 16-screen Android design convergence without fictional user data.

## 0.99.7 — Android local Files crash prevention and cross-platform dead-code audit (development Preview; 23 October 2026)

- Replace unbounded synchronous Android local directory enumeration with a symlink-safe, bounded worker and stale-result cancellation; surface honest error and truncation messages.
- Add local-filesystem JVM regressions for large directories, path escapes, symbolic links and unavailable storage.
- Extend repository dead-code audit to review nonpublic Kotlin, Swift, Rust, TypeScript and Go symbols in addition to modules, Android resources, scripts and entrypoints; remove only the verified unused Go `decodeURLPath` helper/import, while excluding Rust test-only functions from production dead-code findings.
- Maintain the user's 16 Android reference screen acceptance as incomplete until physical-device and screenshot comparison tests prove parity.

## 0.99.6 — Android native UI responsiveness and reference alignment (development Preview; 23 October 2026)

- Adaptive Android phone/tablet layouts from 320 dp to landscape and split-screen: mobile navigation by smallest width, single/dual Files pane by actual content width, large-font Settings columns, touch-safe actions, Android 15+ IME insets and sticky native editor toolbar.
- Align Add Site General tab more closely with the sixteen-screen reference while keeping credential-safe Quick Connect under Advanced. Render real cloud-provider vectors rather than monograms.
- Add full native UTF-8 remote text editor (bounded 512 KiB reads, verified upload and failure recovery) and safe batch rename preview/confirmation with collision prevention; preserve real file data and private app-local storage boundaries.
- Expand source/unit and Android emulator screenshot QA to 320x640, 360x800, 393x852 at 1.4x text size, 480x960, 720x1280, 960x540 landscape. Captures are real idle UI, not golden-image parity proof.
- Continue to classify this as Preview: real-device reference comparisons, multi-transfer queue, cloud account OAuth and Play production certification are not complete.

## 0.99.5 — macOS Command/Control shortcut isolation (Preview development; 22 October 2026)

- Fix macOS shortcut dispatch so Control+K, Control+R and Control+Shift+D no longer masquerade as Command shortcuts and intercept shell/SSH terminal commands.
- Keep Windows/Linux Control shortcuts intact and distinguish the Windows/Super key; add executable cross-platform regression tests to the UI quality gate.
- Retain separate shared macOS ARM64/Intel Tauri Preview builds and the existing SwiftUI Preview. Physical Mac GUI/Keychain tests, Developer ID/notarization and migration acceptance remain open.
- Implement native macOS traffic-light window chrome and isolated, fail-closed Developer ID/notarization candidate pipeline; actual Apple credentials and physical Intel/Apple Silicon acceptance remain mandatory.
- Add no-Developer-ID, unsigned/unnotarized, installable DMG Preview installers for Apple Silicon and Intel. The apps retain a free ad-hoc code signature; ZIP alternatives, SHA-256 verification and per-app Gatekeeper install instructions remain available.

## 0.99.4 — Shared Rust/Tauri macOS desktop with Apple Keychain and secure-protocol parity (development Preview; 21 October 2026)

- Add a separate, runnable macOS shared desktop candidate built from the same React/Tauri/Rust application as Windows/Linux; no longer limit macOS security-protocol work to the FTP-only SwiftUI implementation.
- Enable the native Apple Keychain backend for the existing credentials vault, including the preserved stable service identity.
- Add locked macOS Rust security tests, frontend compile, a branded native .app build, ad-hoc signing, ZIP extraction and integrity verification. Publish separately as a macOS Shared Preview only when macOS shared CI and all existing release gates pass.
- Keep the original SwiftUI macOS Preview and its saved profiles intact. Distinct bundle identifiers and real-machine GUI/Keychain/upgrade testing remain acceptance blockers; do not claim notarization or stable readiness.

## 0.99.3 — macOS remote-name collision handling and Preview metadata repair (Preview development; 21 October 2026)

- Fail closed when FTP MLSD or Unix LIST inventories contain case/Unicode-normalization aliases: use the same stable remote identity as macOS upload-overwrite preflight, rather than exposing ambiguous file actions. Add targeted Swift regressions for both formats and distinct accented names.
- Reconcile the incorrectly stable-classified v0.99.1 GitHub Release to Preview **only after** verifying its immutable SHA and all original artifacts. Preserve its tag, binary bytes and 21 existing assets.
- Retain existing full security/dead-code and exact-source six-gate QA workflow. Native macOS FTPS/SFTP, production signing/notarization and real-device acceptance remain open.

## 0.99.2 — Public Releases discoverability and platform integrity (Preview development; 21 October 2026)

- Guarantee the newest verified Preview release appears on the permanent [Releases](https://github.com/bren-wp/Ghost-FTP/releases) page, with the matching immutable tag/source SHA, all required Windows/Linux/Android/macOS packages and GitHub-hosted SHA-256 digests.
- Add a post-publication first-page and complete-inventory check. GitHub's stable-only `/releases/latest` is deliberately not used for prerelease discovery.
- Replace the stale version-specific README download link with a permanent **Releases** link. Keep previously published editions and all matching tags intact.
- Synchronize the canonical 0.99.2 Preview version, Android code, Rust/Cargo.lock, Go, desktop, updater and operational documentation.
- Maintain full dead-code/security auditing and platform QA gates. macOS native FTPS/SFTP, production signing/notarization and physical device acceptance remain open work.

## 0.99.1 — Preview release metadata resilience and macOS interaction hardening (published 21 October 2026; metadata repair pending)

- Repair the GitHub Preview classification regression: verify public release tag source SHA, all 21 stored artifact digests, required unsigned Android and macOS preview packages, then correct release **metadata only**. Existing v0.95.53 and v0.99.0 asset bytes/tags are never deleted or modified.
- Enforce `make_latest=false` for Preview publishing and add a safe post-release reconciliation workflow with exact-source regression checks.
- Complete release metadata alignment for Android, Windows, Linux, macOS, CLI, updates, docs and Cargo.lock. Retain existing package identifiers, credentials and user data migration lineage.
- Disable macOS FTP actions while a listing or file transfer is active and explain the temporary state in the UI rather than presenting inoperative buttons.
- Preserve verified native macOS FTP integration, byte-count/overwriting safeguards, installation tests and security/dead-code audit checks. **Secure macOS FTPS/SFTP remains an open production blocker.**

## 0.99.0 — New Preview development train (published 21 October 2026)

- Permanently stop GitHub Release and tag deletion; remove the previous automatic latest-ten retention workflow and prune script and add regression tests forbidding their return.
- Align Windows, Linux, Android, macOS, updater, CLI, Cargo.lock, version metadata and release notes on the first 0.99.0 Preview source.
- Require precisely the sequence 0.99.0 → 0.99.1 → … → 0.99.20 → 1.0.0, with production acceptance as a separate gate for stable.
- Harden macOS FTP transfer integrity with strict RFC3659 SIZE parsing, exact received-byte staging before local publication, and post-STOR remote byte verification before reporting upload success.
- Refresh all seven genuine README Windows screenshots from the latest published v0.95.53 CI run and pin their original SHA-256 digests; remove completed one-time import tooling.
- Continue native macOS secure-protocol engineering, installation extraction/provenance tests, data-integrity hardening, security and full dead-code audits; do not claim macOS FTPS/SFTP as complete without live verified identity and transfer tests.
- Continue shipping immutable versioned installers and SHA-256 checksums automatically after all six exact-SHA quality gates succeed.

## 0.95.53 — Audited security, integrity and latest-ten release retention (UNRELEASED Preview) — 20 October 2026

- **Security hotfix (unpublished source recovery):** upgrade Vite build dependency from vulnerable 8.3.1 to patched 8.3.4 and regenerate the npm lockfile from the registry, keeping npm high/critical audit checks active. The first 0.95.53 main merge had no public tag or release after its quality gate failed; the corrected exact-SHA source is a narrowly bounded recovery, not a new stable release or an overwrite.

- Audit cross-platform source and release workflows for dangerous TLS/SSH bypass patterns, credentials, unsafe file replacement, recovery lineage, stale code, version drift and installer metadata. Static checks are not a substitute for penetration tests.
- README Windows screenshots updated to seven actual v0.95.52 running-application captures from exact release workflow SHA and SHA-256 manifest, rather than older v0.95.51 or v0.95.18 pixels.
- Verify original v0.95.51 release inventory and original tag before correcting misclassified Preview metadata; label retained unsigned/ad-hoc Preview releases accurately.
- Re-execute owner-authorized deletion of historical GitHub releases and matching tags only after the new release is fully published, with safeguards for ten retained editions and screenshot provenance.
- Strengthen macOS native FTP filesystem/data consistency and cancellation safety; native FTPS/SFTP remains a separately gated implementation until actual certified handshake and live E2E are complete.

## 0.95.52 — Recovery, original QA screenshots and data integrity (UNRELEASED Preview) — 20 October 2026

- Correct fail-closed draft release staging by immutable release ID, not a draft tag lookup that can return HTTP 404.
- Recover the incomplete public v0.95.51 as a verified Preview, preserving its exact source tag.
- Restore genuine Windows QA screenshot provenance and prepare controlled ten-release retention after verifying all required dependencies.
- Improve macOS FTP upload source consistency checks; FTPS and SFTP are still not supported in native macOS and cannot be claimed complete.
- Preserve existing profiles, database migration paths, credentials and public Brendigo branding.

## 0.95.51 — Automatic gated Preview promotion and integrity (UNRELEASED Preview) — 20 October 2026

- Automatically publish a new Preview prerelease after each versioned merge to main, including Android-only/macOS-only/documentation changes, only when all exact-SHA CI gates pass. Reject PRs without version bumps or when the preceding main version has not been published.
- Harden SSH `known_hosts` trust-record replacement to reject symlink/hardlink aliases and stale inode snapshots; preserve existing records on failure.
- Stage GitHub Releases as drafts and verify upload SHA-256, all remote digests, asset inventory and source SHA before public Preview status.
- Preserve public releases and published tags. Document the v0.95.50 metadata mismatch with Preview/unsigned assets.
- Stable release remains blocked by platform signing, notarization and real-device acceptance.

## 0.95.50 — Windows/Linux filesystem and protocol security fixes (published with Preview-grade assets) — 20 October 2026

- Correct SQLite snapshot preservation, encrypted backup verification and recovery copies, Linux PATH and SSH known_hosts no-follow safeguards.
- Guard Mirror sync roots and downloads from symlink/root confusion, Windows device filenames and traversal.
- Bound WebDAV XML and cloud JSON responses, restrict OAuth bearer requests to trusted origins, prevent cyclic Drive/OneDrive pagination.
- Expand isolated FTP/FTPS/SFTP and Windows filesystem regression checks; final protocol security, restart/recovery, vendor cloud accounts and branch-protection acceptance remain unverified.
- Keep all historical tags, published v0.95.49 and user data intact. This release contains **Preview-grade artifacts**, and restore is not globally atomic.

## 0.95.49 — Windows/Linux credential vault migration and recovery (unreleased security preview) — 19 October 2026

- Preserve published v0.95.48 and Windows Credential Manager service/account identifiers; reject silent partial vault deletes and fail-closed API-key status when the vault is locked.
- Gradual Linux keyutils → D-Bus Secret Service migration using private stdin and verified read-back; do not delete a previous secret before verification. New writes require available persistent Secret Service.
- Shared vault API for profile passwords, cloud OAuth tokens and encrypted backup/restore; manifest-first secret records and checked cleanup, with fault-injection regression cases.
- Preserve existing backup version-1 Argon2id/AES-256-GCM format and migration compatibility; improve staged restore validation and keychain rollback behavior.
- Live Windows and Linux secret vault/locked wallet, concurrent processes, crash injection and recovery acceptance remain REQUIRED before merge/release.

## 0.95.48 — Windows/Linux cloud connection wizard and defensive HTTP integration (development preview) — 19 October 2026

- Extend Sites → Connect Cloud with guided S3/S3-compatible, Backblaze B2, Cloudflare R2, Google Cloud Storage, WebDAV and Nextcloud credential forms, a GCS JSON file picker, automatic B2/Nextcloud endpoint assembly and read-only connection probes.
- Show MEGA and Proton Drive as official external tooling only, clearly marking their natively unsupported state; Proton SDK is not ready for third-party commercial production use.
- In Sites, connect a Google Drive, OneDrive, Dropbox or Box account using browser-based OAuth2 PKCE rather than providing account passwords to Ghost FTP.
- Detect whether the application build includes public provider OAuth Client IDs; show safe manual public Client ID setup where required. Keep tokens and per-account IDs in the OS credential store for post-restart refresh, with backward-compatible token JSON.
- Guard against failed profile-save keychain orphans, preserve existing saved accounts, and bound Box listing pagination.
- Redact provider HTTP response bodies and sensitive URL paths from Box, Google Drive and Shopify diagnostics; preserve existing connections and user data.
- Provider-console registrations, real cloud consent and restart/refresh tests remain unverified; this is a Preview and is not a claim of full end-to-end account acceptance.

## 0.95.47 — Repository-wide cross-platform source reachability and dead-code audit (development preview) — 19 October 2026

- Add conservative advisory source inventory for Windows/Linux Rust/React, Android Kotlin and resource files, macOS Swift, Go runtime/installer and operational scripts, with JSON evidence in CI.
- Add regression tests for symbol matching, false-positive candidate classification, OS entrypoint protection and symlink-safe scan traversal.
- Preserve all installed-release/upgrade, credential, migration, signed-bundle, native platform and dynamic runtime entrypoints. No unproven dead-code removal or full-device coverage claim.
- Continue Android Lint/R8, SwiftPM, Rust Clippy, TypeScript and Go regression gates; verify exact SHA before merge or release.

## 0.95.46 — Windows/Linux transfer reliability and bounded cloud uploads (development preview) — 19 October 2026

- Remove stale asynchronous concurrency shrink races when changing transfer parallelism between 1/4/8/16/32 active slots.
- Reject truncated S3-compatible multipart parts; abort multipart sessions on failure and verify exact source sizes instead of completing incomplete objects.
- Stream Box uploads without buffering whole multi-GiB files; limit legacy Google Drive buffered uploads to 32 MiB until resumable large-file upload receives real account verification.
- Verify OneDrive chunk-source lengths fail closed; retain existing TLS, SSH host-key and user-data security policy.
- Regression coverage for source mutation, >4 GiB offset arithmetic, cloud buffering limits and dynamic concurrency; provider-account, throughput, CPU/RSS and GUI responsiveness results remain unverified.
- Advance canonical preview source to 0.95.46 after the published immutable v0.95.45. No release or merge is claimed without exact final SHA CI success.

## 0.95.45 — Windows/Linux crash and encrypted-backup recovery hardening (development preview) — 19 October 2026

- Restore the canonical release train after the immutable published `v0.95.44` tag: version 0.95.45 follows published 0.95.44 without moving or deleting tags.
- Hardening on Windows/Linux desktop: atomic private backup writes; SQLite integrity validation before OS credential mutation; fail-closed staged restore and recovery of original database/WAL/SHM.
- Protect authentication information in Rust debug output, prevent duplicate editor IPC launches, and stop keyring-clear failures from being reported as success.
- Preserve existing profiles, migrations and Brendigo branding. Shared Android version metadata is synchronized for repository CI; Android and macOS feature implementations are unchanged.
- **Development preview only.** Claims of crash resolution or release readiness require real user-machine verification and all six CI workflows on a single exact final commit.

## 0.95.44 — Transfer Center safe selector extraction (development preview) — 19 October 2026

- Decouple Transfer Center status counts, tab/search/direction/time selectors and immutable recent-history projection from the 1,117-line React component into a pure reusable view-model.
- Keep actual backend queue/IPC actions untouched; the extracted logic retains references to source transfers, preserves original row order and does not change confirmed transfer state.
- Add negative/boundary Node tests for failed/retry selection, status counters, hour/day boundaries, immutability and 10,000 synthetic transfers. CI runs them in the desktop UI contract suite.
- Advance shared source metadata to 0.95.44 Preview following immutable public v0.95.43; no production signing, UI study, external E2E or new release is claimed.

## 0.95.43 — Fail-closed release readiness and Preview classification (development preview) — 18 October 2026

- Block any stable-channel release until independently verified Windows Authenticode, Android Play App Signing/upgrade and macOS Developer ID/notarization are wired into release gates.
- Classify future Preview GitHub releases as **prerelease**, not stable/latest. Use the latest public nondraft publication, including prereleases, for immutable release lineage.
- Add negative release-channel regression tests to quality CI; retain all-or-nothing desktop updater signature policy.
- Preserve approved brand/platform code and user data; 75-screen visual acceptance and signed physical installer lifecycle are still unverified. No release is created by this PR.

## 0.95.42 — Post-publication signing source alignment (development preview) — 18 October 2026

- Harden the desktop OAuth PKCE login with a per-login CSRF `state`, strict callback validation, duplicate-parameter rejection and token diagnostic redaction.
- Refuse provider authorization overrides of security-critical OAuth fields; negative tests cover missing/mismatching/duplicate state and callback errors.
- Preserve the single, protected Android Play-upload signing workflow already merged via PR #189, including six-family exact-SHA verification and fail-closed key handling.
- Align source/build version 0.95.42, Android versionCode 954200, Cargo and platform metadata after immutable v0.95.41 publication.
- No production keystore was provided; Play AAB acceptance, previous-version upgrade and secure macOS FTPS/SFTP remain unverified.
- This is a development Preview and does not open or modify any public release.

## 0.95.41 — Bounded fail-closed HTTP autoindex inventories (development preview) — 18 October 2026

- Stop accepting HTML login/error/partial pages as successful empty HTTP directory listings. Enforce recognizable complete directory-index markup.
- Bound the HTTP response while receiving chunks before allocating/parsing the full listing. Reject oversized JSON/HTML source inventories and large aggregate filename sets.
- Refuse duplicate names, malformed URL/Unicode names, nested traversal hrefs, invalid JSON entry types and truncated/multi-anchor HTML rows instead of silently omitting files.
- Add negative tests for malformed/index-shaped HTML, duplicate records, oversized listings and invalid JSON names, preserving valid nginx and Apache listing fixtures.
- Keep published v0.95.40 immutable and treat this as a preview PR candidate pending live HTTP compatibility and all six exact-SHA CI gates.

## 0.95.40 — OS vault backup/restore fail-closed security hardening (development preview) — 18 October 2026

- Abort encrypted backup export when the OS credential vault is unreadable or a manifest credential is missing instead of silently creating an incomplete backup.
- Reject legacy/plaintext profile auth values embedded in restored backup metadata; do not reintroduce secrets to profiles.json.
- Verify and restore OS credential records before staging backup configuration and database snapshots; fail on locked vault or write errors, with best-effort rollback of partially changed vault entries.
- Add fault-injection regression coverage for locked credential stores, partial restoration, invalid profile metadata and preservation of existing local profiles.
- Retain the v0.95.39 published tag and existing encrypted archive format. Full crash-atomic restore across multiple files, live vault tests and production release acceptance remain outstanding.

## 0.95.39 — Fail-closed WebDAV/HTTP directory inventory (development preview) — 18 October 2026

- Reject incomplete or malformed WebDAV XML and non-207 PROPFIND listings rather than returning partial or empty directory inventories that might enable unsafe synchronization.
- Reject malformed nginx JSON autoindex responses rather than treating them as empty folders; preserve legitimate empty JSON arrays.
- Add targeted regression coverage for truncated XML/JSON and update preview/release metadata without retargeting published v0.95.38.

## 0.95.38 — Atomic SQLite sync inventories and fail-closed folder scans (development preview) — 18 October 2026

- Reject unreadable or partial directory scans when planning synchronization; a missing/unreadable source subdirectory can no longer be silently interpreted as files that should be removed from the server.
- Refuse to plan from a fabricated empty SQLite sync history when the database is unavailable or corrupted.
- Replace an entire source inventory for one pair in a single SQLite transaction, with prepared INSERT statements and rollback on write failure. Refuse entries larger than SQLite signed 64-bit integer limits.
- Skip source index replacement and preserve prior last-synced timestamps when Mirror deletion guards withhold destructive work.
- Add Rust regression coverage for strict scans, per-pair isolation, malformed inventory size and transactional rollback.
- Retain existing Windows native OS credential storage, Linux Secret Service, live folder watching, CMD/.NET automation and built-in PHP/JS/HTML/CSS editor; they remain subject to independent native acceptance and throughput benchmarks.

## 0.95.37 — SQLite watched-sync settings and integrated remote source editor (development preview) — 18 October 2026

- Store continuous folder-sync configuration transactionally in the existing local `ghostftp.db` (SQLite); migrate legacy `foldersync.json` once without deleting it, and refuse to silently discard malformed configs.
- Add an in-app remote UTF-8 source editor (context menu → Edit code in Ghost FTP), including PHP, JavaScript, HTML and CSS token highlighting, search, automatic bracket pairs, indentation and Ctrl+S.
- Restrict editor file IPC to Rust-issued active edit session IDs, refuse binary/non-UTF-8 files and files over 2 MiB; remote save completion still requires a successful watcher upload event.
- Keep saved passwords/key passphrases in the native OS credential store; SQLite is for configuration metadata, **not** an encryption replacement.
- Add migration corruption and editor token-preservation regressions, with automated Windows/Linux build and protocol acceptance gates.

## 0.95.36 — Saved credential safety, reliable live sync and script automation (development preview) — 18 October 2026

- Enforce fail-closed profile serialization at the storage layer: new plaintext passwords and private-key passphrases cannot reach `profiles.json`. Existing keyring use remains unchanged (Windows-native and Linux-native).
- Fix a continuous-sync integrity bug: any failed/canceled/missing/timed-out transfer stops the sync from claiming success or advancing its source index; a later poll can retry.
- Ignore Ghost FTP's own incomplete download and delta staging files during continuous sync; notify watcher errors trigger an immediate rescan.
- Harden remote edit temp directory permissions on Linux; reject symlink/special-node auto-uploads; coalesce editor events using bounded memory, with a 10-second failed-save retry backstop.
- Add credential-free CMD, PowerShell and .NET FileSystemWatcher script generation in Sync & Backup; exclude-pattern, Mirror and on-demand pairs fail closed instead of silently changing semantics.
- Cover sync success/failure, profile plaintext refusal, staging exclusion and script injection behavior in automated regressions.

## 0.95.35 — Windows/Linux transfer safety, crash-resistant backups, cross-pane UI and audit (development preview) — 18 October 2026

- Use link-aware local destination and upload-source checks; refuse symlink/special-node transfers and unsafe Unix backslash basenames rather than silently following or renaming them.
- Preserve existing staged-download backups and use Windows/Linux atomic no-replace moves for staging, backups and restoration. Never silently overwrite a previously saved backup.
- Inventory directory uploads fully before creating remote directories; reject special entries, non-UTF-8/unsafe names, excessive nesting, entry counts and metadata size.
- Validate cross-pane drag/drop payload structure and originating session ID, preventing stale-source transfers when remote connections change.
- Add Windows/Linux automated regression coverage for occupied backup files, directories, staging links, dangling links, rename collisions and inventory boundaries.
- Document an evidence-based desktop QA/dead-code audit and explicit FileZilla feature gaps without claiming all 75 screen references are accepted.

## 0.95.34 — FTP directory inventory limits and safer SSH host verification (development preview) — 18 October 2026

- Bound FTP/FTPS LIST inventories to 100,000 rows, 32 MiB raw response bytes and 16 MiB aggregate filename bytes, refusing oversized server listings before parsing.
- FTP overwrite/existence decisions strictly validate the **whole** server inventory; later malformed or duplicate rows cannot be silently ignored after an earlier matching filename.
- Deduplicate SSH host-key prompt IDs, serialize decisions and dismiss only the completed request so double-clicks or slow IPC replies cannot answer the wrong host.
- Changed SSH host fingerprints now require explicit acknowledgement of verification with the server operator over a trusted channel.
- Preserve seven real historical Windows application screenshots and the published v0.95.33 predecessor. Manual pixel parity and universal FileZilla superiority are not claimed.

## 0.95.33 — Windows/Linux protocol security, privacy and transfer UI polish (unreleased preview) — 18 October 2026

- Fail closed on malformed, duplicate, oversized or ambiguous SFTP directory-listing names (100,000 entries / 16 MiB UTF-8 name bytes).
- Refuse implicit symbolic-link and unsupported-node transfers; guard duplicate basenames in one transfer batch when confirmation prompts are disabled.
- Redact diagnostics consistently in the shared File Manager, transfer failure notifications and Transfer Center.
- Add accessible transfer progress semantics and consistent transfer-history filtering.
- Correct the main README to show seven authentic Windows screenshots with the original captured-source/version provenance.
- Preserve published v0.95.32; CI and real-device review determine whether any new candidate may be released.

## 0.95.32 — SFTP recursive deletion safety (unreleased development preview) — 17 October 2026

- Use SFTP LSTAT to unlink directory symlinks without traversing their targets.
- Inventory SFTP recursive deletions before removing anything, with depth/entry/path-byte limits and type-recheck safety.
- Add Rust resource-limit regressions and real OpenSSH SFTP symlink-target preservation coverage.
- Previously published v0.95.31 is immutable; exact-head CI and manual Windows/Linux acceptance still required.

## 0.95.31 — bounded Windows/Linux local directory inventory (unreleased development preview) — 17 October 2026

- Prevent runaway memory growth and incomplete sync/conflict inventories: fail closed for more than 100,000 local entries or 16 MiB cumulative UTF-8 filename bytes.
- Regression tests cover the exact resource limits and international filename enumeration.
- Preserve Ghost FTP premium UI and published v0.95.30; candidate builds/CI pending.

## 0.95.30 — Windows/Linux sync safety, reliability and performance (unreleased Preview) — 17 October 2026

- Windows/Linux: coalesce filesystem watcher storms into a one-slot notification queue; repeated events no longer build an unbounded pending list.
- Windows/Linux: replace recursive, potentially exponentially costly exclude/glob matching with a linear-memory wildcard state machine while retaining existing '*', '**' and '?' semantics.
- Windows/Linux: bound stale delta-temp cleanup to 100,000 entries and 64 levels, skip symlinked folders/files and special nodes rather than following linked paths outside the sync root.
- Limit continuous watcher debounce to five seconds to prevent starvation; Mirror roots reject dot/parent traversal in remote/local paths before any sync plan.
- Add Rust tests for 50,000 coalesced notifications, adversarial globs, Unicode file names, Mirror root traversal and Unix symlink escapes.
- Canonical development metadata advances to v0.95.30 Preview; published v0.95.29 remains immutable. Exact-SHA CI and manual Windows/Linux acceptance remain pending.

## 0.95.29 — Windows/Linux atomic file actions, connection races and transfer UI performance (unreleased development preview) — 17 October 2026

- Windows/Linux: implement atomic local rename without replacing existing files, directories or symlinks. Linux uses renameat2(RENAME_NOREPLACE); Windows uses MoveFileW without replace flags. Protect the original source and destination on collision.
- Linux: replace path-based chmod preflight/set_permissions with O_NOFOLLOW opening, fd metadata validation and fchmod on the same opened inode, removing final-component symlink-swap races.
- Connection management: last user tab/connect intent wins over slower handshakes; stale connection health replies and profile reload snapshots cannot overwrite newer information; Agent Bridge focus updates are serialized and coalesced.
- Transfer rendering: maintain an exact active/queued/paused count in the Zustand transfer store rather than O(n) list scans on every progress event in both file-browser layouts.
- File browsing: reject stale directory responses after rapid navigation, refresh or connection switches; clear obsolete file rows/selections immediately so failed reads cannot expose actions targeting a previous directory.
- Add native Rust regressions for occupied rename destinations and dangling symlinks, and CI source contracts for concurrency and UI stability.
- This is unreleased Preview source pending full exact-SHA CI and manual Windows 10/11 / Linux distribution acceptance. Stable, signed and full FileZilla parity are not claimed.

## 0.95.28 — macOS FTP command argument safety parity (published preview) — 17 October 2026

- macOS native FTP: reject all ASCII C0 control codepoints and DEL in FTP control-channel arguments, including usernames, passwords, navigation and remote file transfer names; previously only CR, LF and NUL were refused.
- Preserve Unicode remote filenames and printable spaces without lossy normalization or changes to existing premium SwiftUI design.
- Expand native Swift XCTest regressions for TAB, ESC/ANSI sequences, BS, DEL and additional control bytes.
- Advance shared version metadata to 0.95.28 Preview after v0.95.27; this patch does not implement secure native FTPS/SFTP, signing/notarization or full FileZilla parity.

## 0.95.27 — bounded FTP recursive delete inventory and regression tests (published preview) — 17 October 2026

- Windows/Linux FTP and explicit FTPS: cap recursive delete tree inventory to 25,000 entries, 64 levels and 8 MiB cumulative target-path bytes before executing any DELE/RMD.
- Fail closed on duplicate paths, malformed directory-list entries or incomplete dotfile inventory; retain bottom-up deletion order for valid trees.
- Add Rust tests for nested/hidden files, duplicate or malformed entries, over-deep chains, excessive inventory entries and LIST -a rejection.
- Advance source/build metadata to 0.95.27 Preview while leaving the published 0.95.26 tag and assets immutable. Windows/Linux installer and real third-party FTP acceptance remain subject to exact-head CI.

## 0.95.26 — FTP command-path validation and security regressions (published preview) — 17 October 2026

- Windows/Linux: prevent control-character-bearing FTP paths from reaching LIST, existence probes, RNFR/RNTO, DELE/RMD, MKD or SITE CHMOD command construction.
- FTP: require nonempty command targets and reject CR/LF/NUL/TAB/DEL and other ASCII controls; preserve legitimate Unicode and spaces in filenames.
- QA: add Rust regressions in both the remote filesystem and low-level FTP stream modules for rejected protocol-control path operands and accepted international filenames. Actual third-party daemon interoperability and production acceptance remain pending.
- Development source version advances to 0.95.26 Preview without changing the immutable published v0.95.25 tag; no Android or native macOS feature change is implied.

## 0.95.25 — Windows/Linux filesystem safety and adaptive menus (published preview) — 17 October 2026

- Windows/Linux: fail closed on unreadable local directory entries and non-UTF-8 filenames instead of hiding files or creating lossy action targets; add native filesystem regressions for real files and symlinks.
- Windows/Linux: reject lexically root-equivalent local rename/delete targets; Linux chmod preflight refuses symbolic links, special nodes and root paths (race-free descriptor-level chmod remains outside this patch).
- Windows/Linux premium UI: reposition and constrain context menus using measured dimensions on window resize; serialize async menu actions to prevent rapid double-dispatch.
- CI: update Rust formatting and adaptive context-menu contract; preserve immutable published v0.95.24 and advance preview source metadata.
- Windows/Linux native installer and UI acceptance for this source remain under verification. This is not a production-stable claim.

## 0.95.24 — macOS FTP destination safety and first-party desktop metadata (published baseline) — 17 October 2026

- macOS: prevent unintended overwrite of existing downloaded files; publish private, completed FTP downloads using exclusive atomic creation, and replace regular files only with Save Panel confirmation.
- macOS: reject symbolic-link and special-file destinations; retain a healthy control session if completed downloads encounter local publication conflicts.
- macOS: validate FTP reply codes and add unit/real FTP fixture regressions for collision, confirmation and control-channel synchronization.
- Windows/Linux: Tauri installer homepage points to https://ghostftp.com and is enforced by the frontend metadata contract.
- Status: native macOS explicit FTPS and SFTP, FileZilla-equivalent workflows, Developer ID signing and notarization remain release blockers. This cycle is preview, not production stable.

## 0.95.23 — Android premium 16-screen reference: structural fidelity (preview candidate) — 17 October 2026

- Android: approved violet/navy native visual primitives and full-width phone drawer; searchable real Bookmarks list and safe site navigation from saved metadata; no mock site credentials.
- Android: reference Settings screen #15 now uses a 4-by-2 grid of eight functional categories; actual security/legal/transfer/reset actions are available under Advanced, not removed.
- Android: reference About #16 centers the real Ghost FTP logo and running version, and offers Licenses/resources, official Terms and current GitHub Releases updates.
- Android: Add/Edit Site #4 has functional General/Advanced/Sync tabs, safe existing-profile field prepopulation, and no credential restoration. Existing FTP/FTPS/SFTP validation remains active.
- Tests must confirm the interactive transitions, honest empty states and privacy guards. 16/16 pixel-for-pixel and device acceptance remain PENDING. Release must remain preview until actually proven.

## 0.95.22 — Android 16-screen premium reference implementation (unreleased) — 16 October 2026

- Align native phone UI with the two user-supplied sixteen-screen Android reference images: full-width content, a slide-over site/navigation drawer, a 52dp contextual title bar, an Android-only violet premium action palette, real dual-pane Files layout and a five-action fixed footer.
- Replace the old Sites-first editor with a searchable list of real saved-site metadata and an Add/Edit route, without ever inventing sites or persisting passwords.
- Keep remote FTP/FTPS/SFTP file interactions wired to their existing safe controllers; browse app-owned local downloads rather than displaying fictitious access to system-wide storage.
- Update Android runtime UI contracts and real emulator visual/click-through tests. Remaining detailed screens, physical-device pixel comparison and complete all-six-workflow acceptance are NOT claimed.

## 0.95.21 — macOS FTP interoperability, desktop connect budget and Android workspace polish (unreleased) — 16 October 2026

- macOS: real navigation, create-folder and confirmation-protected file/empty-folder deletion (MKD, DELE, RMD) with live FTP fixture coverage; no recursive-delete shortcut.
- macOS: fall back to strict Unix LIST only after an explicit unsupported MLSD response; refuse unknown, ambiguous or hostile entries rather than returning an incomplete remote inventory.
- macOS: render arbitrary UInt64 remote file sizes without crashing on Int64 overflow.
- Windows/Linux: FTP/FTPS control TCP attempts share a bounded overall connect budget across DNS answers, with loopback regressions.
- Android: show Files-only remote-action toolbar only in the Files workspace, and session status only in Files and Sites; instrumented navigation assertions.
- No claim of Android 75-reference 1:1 pixel acceptance or complete macOS secure FTPS/SFTP feature parity; real device and third-party FTP/SSH matrix remain open.

## 0.95.20 — FileZilla SFTP key-auth migration (unreleased) — 15 October 2026

- Preserve FileZilla SFTP `Keyfile` path only when `Logontype=5`; do not read/copy private key material during import.
- Reject stale Keyfile on password/other protocol profiles as authentication settings. Explain unsupported PuTTY PPK files and missing keys in the existing import preview, avoiding false working-key claims.
- Add Rust regression tests for key login, field isolation, PPK and missing-key warnings. FileZilla XML protections introduced in 0.95.19 remain enabled.
- Not a claim of completed multi-server SFTP, SSH agent, or cross-platform parity.

## 0.95.19 — FileZilla Site Manager folder migration and XML safety (unreleased, CI pending) — 15 October 2026

- Preserve saved FileZilla folder breadcrumbs in Ghost FTP's Sites grouping, without changing the premium layout.
- Import FileZilla exported trailing Server display names; preserve explicit Name priority.
- Reject oversized input, excess sites/folder nesting, XML DTDs, malformed entities and incomplete folder/server data.
- Never import external passwords; retain explicit FTPS policy. Add Rust safety and migration regressions.
- **Not a completed FileZilla parity or cross-platform device acceptance claim.** Issues #127/#128 remain open.

## 0.95.18 — Strict IIS/MS-DOS FTP LIST compatibility (under verification) — 14 October 2026

- Rust desktop FTP/explicit FTPS listing parser now recognizes strict Windows IIS/MS-DOS file and directory listing records, including Unicode names and spaces, and preserves exact 64-bit file sizes.
- Invalid or unsupported server LIST rows fail the directory listing instead of silently hiding existing files from browsing, recursive operations and conflict detection.
- Regression tests cover Unix listing continuity, DOS dates/leap years, 12-hour clock, invalid paths, overflow, dot rows and mixed valid/invalid data.
- **Validation scope:** compatibility with a real Windows IIS FTP server remains UNVERIFIED until an independent IIS run is documented. No new UI artwork.
- #127 physical Android SAF acceptance and #128 Android/macOS authenticated cloud accounts remain OPEN; free FileZilla Client equivalence is NOT asserted.

## 0.95.17 — Android SAF recovery QA and real protocol binary edge cases — 14 October 2026

- **Safety:** Corrupted or tampered Android SAF download recovery journals now block new signed-object transfers until the user explicitly reviews and dismisses the warning. A second transfer can no longer overwrite a still-unresolved document record.
- **Android UI:** Explicit accessible descriptions for the two recovery actions, and on-emulator click-through tests for the valid/crash-restarted and damaged-record flows, including safe return to the cloud workspace.
- **Live protocol testing:** Real loopback FTP, explicit FTPS and SFTP servers receive deterministic binary data of 1, 65,535, 65,536, 65,537 and 262,147 bytes. Every case must pass upload, list, rename, download, exact-byte comparison and deletion. Existing multimegabyte pause/resume/cancel and host-key/certificate tests remain active.
- **Design QA:** Rechecked the new user-provided 75-screen `GhostFTP-Premium-Brand-UI(7).zip` mockup inventory and the existing real-app capture contract. No screenshots are generated from mockups and 1:1 pixel QA remains separately pending.
- **Limitations:** Full Android/macOS authenticated cloud account operations (#128), real Android 8–15 SAF provider acceptance (#127), and all 75 screen-by-screen installed-build comparisons are not certified. Do not claim FINAL or close these issues from a green CI job alone.

See [0.95.17 release notes](docs/releases/0.95.17.md).

## 0.95.16 — SAF document recovery and cloud authorization foundations — 14 October 2026

- Android: recover uncertain partial SAF download documents following process death with explicit user-controlled cleanup; journal only a bounded content URI in no-backup app storage.
- Android/macOS: implement S256-PKCE and single-use callback authorization primitives for future registered Google Drive OAuth clients, with regression tests.
- README: clarify that the checked-in screenshots were captured at v0.30.19 and must be replaced by verified current-build QA captures.
- Acceptance: #127 requires physical Android 8–15 SAF-provider tests; #128 requires full OAuth token storage, authorized account browsing, upload/download, expiry/revocation and real-provider E2E. Both remain open.

## 0.95.15 — official website support, stricter URL safety and localization improvements — 14 October 2026

- **Official help:** Windows, Linux, Android and macOS Help/About links now use verified ghostftp.com support, contact, getting-started, privacy and terms pages, instead of sending users to GitHub issues/legal markdown.
- **Security:** Exact HTTPS route allowlists prevent credential-bearing, redirected, off-domain or unknown URLs. GitHub remains a separately labelled source-code destination.
- **Language and UX:** Localized cloud/navigation/contact labels on all Android translations and eight official-resource texts on all desktop locales; other copy remains under review.
- **External file editing reliability:** Register native save/error event listeners exactly once when editing multiple files concurrently; preserve cleanup and retry when registration fails.
- **QA:** CI must pass on the exact commit before merge and public release. This release does not claim completed vendor OAuth, 75-screen pixel parity or exhaustive dead-code certification.

See [0.95.15 release notes](docs/releases/0.95.15.md).

## 0.95.14 — safer cloud cancellation and clearer transfer controls — 14 October 2026

- **Android cancellation safety:** Recheck cancellation immediately after each provider/network read, before processing a returned block; a regression test prevents late writes after cancellation.
- **Android cloud UX:** Upload/download picker actions disable while a document picker is pending or a transfer runs, and restore when the operation finishes. Invalid signed links are rejected and wiped from the input.
- **Documentation:** Keep the seven verified native Windows captures as the sole README gallery; advance version metadata and identify the remaining 75-screen pixel-parity and full function-level dead-code audit gaps.

See [0.95.14 release notes](docs/releases/0.95.14.md).

## 0.95.13 — privacy-first Settings and adaptive Android identity — 14 October 2026

- **Android privacy:** Privacy Policy and Terms of use now appear at the bottom of Settings, alongside the Brendigo author credit. These reuse the HTTPS-only allowlisted official links from Help & About.
- **Accessible QA:** Android instrumentation checks the legal links are visible and clickable in Settings and confirms the author row.
- **Adaptive app icon:** Android 8+ launcher icon now uses the approved Ghost FTP mark with the dark brand background; original in-app vector is preserved.
- **Localization:** Localized author attribution across English and 22 existing Android translation sets. Improved main English workspace messaging and Croatian privacy Settings introduction.
- **Production integrity:** Android API 36, separate installable Preview APK and intentionally unsigned release APK/AAB, real emulator/visual QA, desktop build and protocol E2E remain mandatory.
- **Privacy documentation:** Removed stale candidate language and clearly documented the Brendigo identity and account-free transfer architecture.

See [0.95.13 release notes](docs/releases/0.95.13.md).

## 0.95.12 — private profile export, Android 16 compatibility and premium README — 13 October 2026

- **Windows/Linux:** Export connection profile metadata using exclusive private staging, rollback during replacement, and symlink refusal. Added regressions for permissions and complete replacement.
- **Android:** Set API 36 compile/target, update Android Gradle Plugin and Gradle, test with an API 36 emulator; production bundles still require authorized signing and store acceptance.
- **Product:** Rewrite README for users with seven existing authentic desktop screenshots and honest platform compatibility details.
- **QA:** Validate source reachability, types, Rust/Swift/Kotlin tests, real protocol transfers and native installation artifacts on the exact commit before publication. Remaining #127/#128 are not marked resolved.
- **Release lineage:** Following published immutable v0.95.11 (21 artifacts).

See [0.95.12 release notes](docs/releases/0.95.12.md).

## 0.95.11 — post-release connection safety and review fixes (development candidate) — 13 October 2026

- **Windows/Linux:** Compact Files layouts retain Host, Username and a usable Quick Connect action; connection status shows real pending/success/failure/disconnected states.
- **macOS:** Opening an existing saved Site discards an abandoned unsaved New connection draft.
- **Android:** A saved connection's custom port is preserved across deferred protocol-spinner selection callbacks; saved Sites now support editing and confirmed removal, preserving all unrelated profiles and never persisting credentials.
- **Privacy:** The desktop UI store retains redacted metadata for a successful temporary session, not plaintext passwords or private-key passphrases.
- **Verification:** Extended premium Files contract checks. Installed native screenshots, Android physical-device port behavior and macOS selection acceptance remain pending.
- **Release lineage:** Follows published immutable v0.95.10 (21 assets). This source is not a published release.

See [0.95.11 release notes](docs/releases/0.95.11.md).

## 0.95.10 — direct Quick Connect and saved connection profiles (development candidate) — 13 October 2026

- **Windows/Linux:** The Files Quick Connect form now has an in-memory masked password input and connects using the existing ephemeral Rust FTP/FTPS/SFTP backend without opening the New Connection editor. The duplicate header New Connection action is removed.
- **Profile separation:** Sidebar New Connection is a save-only reusable Site editor. Save profile persists only after user action; Test Connection never persists. Saved Sites provide future one-click selection and connection.
- **macOS:** Creating a new Site no longer persists an empty profile. Files offers immediate temporary FTP Connect from the entered credentials, with existing FTPS/SFTP engine limitations stated plainly. Reusable profiles are saved only on Save and passwords use Keychain when explicitly remembered.
- **Android:** Sites supports locally saved reusable profile metadata (never passwords, tokens or key passphrases), selection repopulates the existing form, clears credentials and requires a fresh Connect action.
- **QA:** Static interaction contracts, product CI, platform-specific native build and real protocol testing are required. Real-device UI parity has not been independently certified.
- **Release lineage:** New source v0.95.10 follows published immutable v0.95.9; do not rewrite older tags.

See [0.95.10 release notes](docs/releases/0.95.10.md).

## 0.95.9 — Android/macOS signed-cloud public peer policy alignment (development candidate) — 13 October 2026

- **Security (#126 partial):** Disallow the RFC 7343 ORCHIDv2 `2001:20::/28` IPv6 address family as a signed-cloud socket destination on both Android OkHttp DNS and macOS peer-pinned curl.
- **Regression tests:** Cover the low and high nibble edges of that IPv6 prefix on each platform. Existing mixed-answer, direct-only, TLS-verifying transport and cancellation protections remain intact.
- **Visual QA:** Register the supplied 75-screen Windows/Linux/Android design concepts as explicit *references*, not application captures. Real installed-platform screenshots and behavior must be compared before claiming 1:1 parity.
- **Release lineage:** Advance package and source metadata to `0.95.9` after verified public `v0.95.8`; published tags are immutable. Issues #126–#128 remain open pending full device/provider acceptance.

See [docs/releases/0.95.9.md](docs/releases/0.95.9.md).

## 0.95.8 — Android private cloud stage recovery after process termination (development candidate) — 13 October 2026

- **Crash-residue cleanup:** On cold Android process start, remove strictly named app-private cloud download `*.part` staging files left if the process died before its `finally` block. Activity recreation in a live process never repeats the cleanup.
- **Privacy and safety:** Only regular stage files matching the internal prefix/suffix in `cacheDir` are eligible; no unrelated cache files, folders, symlinks, or SAF destinations are removed.
- **Regression tests:** Verify real temporary-file cleanup, unrelated-file and directory preservation, missing cache directory, and repeat-sweep idempotency; this does not replace physical Android 8–15/provider testing.
- **Release train:** Bump source metadata to `0.95.8` from the immutable verified public `v0.95.7` release. Windows/Linux/macOS/Android artifacts still require exact-head CI gates.

See [docs/releases/0.95.8.md](docs/releases/0.95.8.md).

## 0.95.7 — SAF provider cancellation isolation and release-lineage repair (development) — 13 October 2026

- **Android SAF cancellation (#127, partial):** Close each registered provider stream through a separate daemon worker. A blocked `close()` for one DocumentsProvider cannot prevent another active stream from receiving its close request.
- **Regression coverage:** Add a two-provider JVM cancellation test, alongside the existing lifecycle/race regressions.
- **Immutable release history:** The public v0.95.6 tag remains fixed at `a25403c78cb8d26e0dd57495c23598d81ed2860f`. PR #139 merged after that release; these changes advance the source to 0.95.7 from published v0.95.6, never rewriting published binaries or tags.
- **Acceptance limits:** Real Android 8–15 SAF device tests, provider DNS/proxy/VPN labs, OAuth integration, macOS secure FTPS/SFTP and 75-screen pixel comparisons still require evidence; no blanket 1:1 or production signing claim.

See [docs/releases/0.95.7.md](docs/releases/0.95.7.md).

## 0.95.6 — Android provider stream progress and SAF copy hardening (development) — 13 October 2026

- **Android cancellation stability:** When a transfer is canceled, attempt to close registered SAF provider input/output streams on a daemon worker instead of blocking the Android UI. Synchronize stream registration with cancellation to reject late stream opens; add three race-oriented JVM regressions.
- **Android reliability/security:** Add a bounded copy primitive for SAF uploads, signed cloud network download staging and SAF destination writes. Reject endless zero-byte reads from broken providers, early EOF, size growth and cancellation rather than allowing a hanging copy or optimistic success.
- **Android regression tests:** Add deterministic JVM tests for exact/empty files, truncated and oversized streams, eight recoverable zero-byte reads versus unbounded zero-byte responses, cancellation, impossible length metadata and write failures.
- **Multi-platform release discipline:** Windows/Linux/macOS continue from the merged v0.95.5 source, with no unrelated platform features removed. This is not a claim of full 1:1 parity or provider/device acceptance.
- **Security evidence limitation:** #126 real hostile DNS/proxy/VPN and signed cloud provider lab proof, #127 physical Android SAF failure injection and #128 OAuth browsing remain open.

See [docs/releases/0.95.6.md](docs/releases/0.95.6.md).

## 0.95.5 — cross-platform signed cloud URL privacy and SAF recovery (development) — 12 October 2026

- **Windows/Linux:** Treat signed S3, GCS and Azure SAS object URLs as bearer credentials in diagnostics; hide the entire signed URL and add executable redaction regression cases without removing ordinary URL diagnostics.
- **Android:** Clear signed URL fields before invoking system SAF document pickers, avoid bucket hostname exposure in transfer status, and remove newly created orphaned documents after Activity recreation when temporary authorization is unavailable; warn if provider deletion fails.
- **macOS:** Clear signed object URLs from SwiftUI input before open/save panels appear, including canceled selections, and keep transfer progress messages generic.
- **Version + QA:** Advance source to 0.95.5 without reusing immutable published v0.95.4; retain TS/Rust source-reachability, Kotlin/Swift private-symbol, native platform and signed-updater CI. This is not visual 1:1 or real-provider/device security acceptance.
- **Still open:** #126 network/provider lab, #127 physical Android SAF fault-injection, #128 real OAuth PKCE/account browsing.

See [docs/releases/0.95.5.md](docs/releases/0.95.5.md).

## 0.95.4 — Android post-write SAF integrity security fix (in development) — 12 October 2026

- **Security / Android:** Verify a newly created cloud download document after the SAF output stream closes, using exact byte count and SHA-256 of the destination readback against the staged transfer. Reject silent truncation, same-size corruption, extra bytes, unreadable destinations and cancellation rather than reporting success.
- **Recovery:** The existing Android failure path attempts to remove the new SAF document and warns when deletion fails; providers without atomic/transactional writes remain unverified.
- **Android/macOS cloud routing:** Close gaps in the public-address allowlist for reserved IPv6 benchmarking/documentation/retired ranges; recheck ASCII approved hostname policy at Android's connection-time DNS hook. Unit-test the rejection policy without weakening TLS or accepting private IPs.
- **Windows/Linux desktop security:** Patch the Tauri IPC core from 2.11.4 to 2.11.6, Rust updater to 2.12.0, npm updater to 2.12.0, and signing CLI to 2.12.2. Disable `allowDowngrades`, require cryptographically bound update versions with `requireSignedVersion`, regenerate Cargo/npm lockfiles in GitHub Actions and enforce these in Quality CI. The release still needs verified signed updater packages and all six exact-SHA gates.
- **Tests:** Add six JVM regression scenarios for actual byte integrity (no secrets or remote provider credentials).
- **Accurate acceptance:** Reopen #126, #127 and #128 because real DNS/VPN/provider, SAF physical device and OAuth end-to-end criteria are unmet. Do not confuse a green build with security acceptance.
- **Release lineage:** v0.95.3 remains public and immutable; 0.95.4 is unpublished source.

See [docs/releases/0.95.4.md](docs/releases/0.95.4.md).

## 0.95.3 — real cross-platform Transfers overview (in development) — 12 October 2026

- **Windows/Linux:** Interactive premium metric cards read active, completed and failed transfer counts directly from the existing backend queue; selected cards switch actual filters, with accessible keyboard states and responsive grid sizing.
- **macOS:** Credential-free persisted history supplies In progress, Completed, Failed and Cancelled counters; no synthetic file entries, progress, rate or provider claims.
- **Android:** Transfers workspace displays real, session-only remote-operation outcomes rather than mock transfer statistics.
- **QA:** Shared CI source-contract verification and mandatory platform builds; visual 1:1 acceptance remains pending until installed screenshots and real interactions are reviewed.
- **Release lineage:** Published v0.95.2 remains immutable; 0.95.3 starts a new source candidate.

See [docs/releases/0.95.3.md](docs/releases/0.95.3.md).

## 0.95.2 — post-release cloud cancellation safety and version lineage (in development) — 12 October 2026

- **macOS transfer cancellation:** Carry forward the race fix from the merged post-v0.95.1 PR #133. Curl launch and cancellation now share a process coordination lock; cancel before launch prevents a late network process, and cancellation after launch terminates the active process. Two XCTest regressions and a Quality contract guard this behavior.
- **Release integrity:** The immutable public v0.95.1 tag points to `ad3f9b546600dea53fbf5a9b14b1dd7799d84fcf`; the later merged `main` commit cannot reuse that tag. Advance the canonical source version, Android code, desktop/Rust/Go metadata and lockfiles to 0.95.2, and keep v0.95.1 unchanged.
- **Release gating:** This is source code in development, not a published 0.95.2 release. Require all six exact-head workflows, platform-package validation, security acceptance for #126/#127 and honest premium visual QA before publication. Vendor OAuth (#128) and UI parity (#131) remain outstanding.

See [docs/releases/0.95.2.md](docs/releases/0.95.2.md).

## 0.93.0 — private cloud storage transfer foundations — 10 October 2026

- **Windows/Linux:** Keep the existing S3, GCS, Azure Blob, WebDAV, Google Drive, OneDrive, Dropbox and Box account/file adapters. Custom S3/Azure endpoints now require HTTPS without embedded userinfo, query or fragment.
- **macOS:** A dedicated Cloud storage workspace supports direct signed HTTPS PUT/GET object upload/download, URLSession ephemeral mode, no redirects, a 1 GiB object limit and staged downloads. Signed link values are not persisted.
- **Android:** A Cloud storage workspace supports direct signed HTTPS PUT/GET object transfer through SAF documents, validates public endpoints, rejects redirects, stages downloads and limits each object to 1 GiB. Signed link values are not saved in Activity state or logs.
- **Scope boundary:** This is signed-object transfer on macOS/Android, not Google Drive OAuth or S3 bucket listing on those platforms. Real provider/device tests and exact-commit release CI remain mandatory.

See [docs/releases/0.93.0.md](docs/releases/0.93.0.md).

## 0.92.2 — macOS Keychain password write integrity — 10 October 2026

- **macOS:** Change saved-site passwords with `SecItemUpdate`, falling back to add only when no Keychain item exists; retry updates safely on concurrent duplicate inserts. Do not delete the existing secret ahead of a failed write.
- **macOS UI:** Failed password writes or removals no longer appear successful or remove an otherwise valid saved-site profile. Both the quick editor and Sites workspace report errors without exposing secrets.
- **FTP/FTPS:** When a late ABOR `225` response reaches the post-cancel SIZE check, force an unverified-offset restart rather than consuming a stale control reply as a fatal size error; all other unexpected server failures remain fatal.
- **Regression coverage:** Six XCTest cases exercise update, insert, concurrent collision and failure branches. This is scoped protection, not full device/UI or platform-protocol parity certification.
- **Release lineage:** Builds on publicly released v0.92.1. All six exact-SHA PR and merged-main checks plus verified package/checksum publication are required before publishing v0.92.2; published tags remain immutable.

See [docs/releases/0.92.2.md](docs/releases/0.92.2.md).

## 0.92.1 — macOS saved-site restore credential isolation — 10 October 2026

- **macOS privacy and safety:** Reject an imported saved-site UUID if its protocol, hostname, port or username differs from the already-saved connection. This closes a Keychain-credential reuse path where a backup could silently redirect an existing password to a different server.
- **Atomic restoration:** A conflicting backup changes no saved site, including unrelated entries in the same import. Metadata-only updates for the same connection identity remain supported.
- **User-facing feedback:** The Sync & Backup workspace explains why restoration was blocked without claiming any credentials were modified.
- **Regression coverage:** Swift XCTest cases cover host/protocol/port/username conflicts, full rollback and same-identity metadata updates.
- **Scope:** No change to FTP/FTPS/SFTP trust policy or existing release tags. Android production signing, macOS notarization and installed-device pixel parity remain unverified.

See [docs/releases/0.92.1.md](docs/releases/0.92.1.md).

## 0.92.0 — macOS saved-site duplicate discovery — 10 October 2026

- **macOS Sites:** Added a live **Possible duplicates** filter and per-site labels for saved connections that share protocol, normalized hostname, port and case-sensitive username.
- **macOS Files/editor:** Editing a saved connection now displays an accessible, non-destructive advisory when another saved profile uses the same endpoint and account.
- **Privacy:** Never compare or export Keychain passwords, SSH secrets, profile labels or file paths to infer duplicates; all profiles remain separate.
- **Quality:** Swift XCTest cases cover DNS host casing and trailing dots, username case, protocol/port differences, incomplete records and multiple matching entries.
- **No false parity:** Windows/Linux keep their existing filter; Android's saved-profile inventory differs; FTPS/SFTP remain unavailable for macOS file operations pending trusted identity verification. Pixel-perfect, signed/notarized and cross-device acceptance are not claimed.

See [docs/releases/0.92.0.md](docs/releases/0.92.0.md).

## 0.91.1 — cross-platform profile integrity, privacy and unsaved-edit safety — 9 October 2026

- **Windows/Linux:** Editing a saved site no longer silently drops an unsaved draft when the user switches sites or filters. The site editor has an explicit Cancel control; Escape preserves the draft until Save/Cancel.
- **Android:** Connection error redaction now hides URL usernames, including username-only FTP/FTPS/SFTP authority syntax; plain host diagnostics remain available.
- **macOS:** Corrupt/oversized persisted sites keep their original bytes under a separate recovery key before future writes; imports containing duplicate profile UUIDs fail without mutating saved data.
- **Regression tests:** Android JUnit, macOS XCTest and desktop interaction-contract checks target these failure paths.
- **Release boundary:** No previous release tag is moved, no mockups are presented as real screenshots, and 75-screen click/pixel certification is still pending.

See [docs/releases/0.91.1.md](docs/releases/0.91.1.md).

## 0.91.0 — saved-site duplicate discovery — 9 October 2026

- **Windows/Linux Sites:** New Duplicates filter and count identifies saved profiles sharing a protocol/host/port/username; details show a live advisory while editing.
- **Data preservation:** Duplicate detection never merges or deletes site profiles, bookmarks or separate OS-backed credentials. Ephemeral Quick Connect sessions are excluded.
- **Regression tests:** Production TypeScript identity-matching, case sensitivity, malformed site handling and UI wiring are exercised by the existing desktop quality gate.
- **Release limits:** Previous v0.90.1 remains immutable; existing real README images are preserved. Installed 75-screen acceptance and macOS FTPS/SFTP identity work remain open.

See [docs/releases/0.91.0.md](docs/releases/0.91.0.md).

## 0.90.1 — lossless settings migration and password-generation stability — 9 October 2026

- **Windows/Linux data integrity:** retain the legacy browser settings until every key's exact serialized value is returned by the database; wrong or partial writes cannot delete the recovery backup.
- **Startup reliability:** keep corrupt legacy settings for recovery, but ignore bad JSON without preventing app startup. Existing database preferences still take priority.
- **Security and performance:** reject invalid, non-finite and oversized password lengths before potentially blocking cryptographic generation.
- **Regression coverage:** executable tests cover incomplete/mismatched settings persistence, IPC failures, bad JSON, private legacy history cleanup, and password length boundaries.
- **Release safety:** published v0.90.0 remains immutable, original README gallery and image files are untouched. All exact-SHA workflows and genuine artifact verification remain required.
- **Acceptance limit:** the 75 reference screen pixel/click checks remain pending.

See [docs/releases/0.90.1.md](docs/releases/0.90.1.md).

## 0.90.0 — new version train and cross-platform privacy/transport hardening — 9 October 2026

- **Windows/Linux diagnostic privacy:** Mask credential-bearing FTP/SFTP URL userinfo (username as well as password) without hiding the useful server hostname; add executable regression coverage to the existing UI quality gate.
- **macOS protocol parser safety:** Reject EPSV replies that populate unexpected protocol/address fields; preserve valid alternate delimiter support and add Swift negative-case tests.
- **Release process:** Adopt 0.90.0 → 0.91.0 through 0.99.0 feature sequence; 0.90.1/0.91.1-style patch fixes, 0.99.x → 1.0.0 only after separate production acceptance, and 1.x semantic minor/patch progression. Enforce transitions and test them in CI.
- **Preservation:** Existing Windows/Linux/Android/macOS codebases, README gallery layout, seven verified screenshot files and their SHA256 provenance are unchanged.
- **Evidence limits:** Green source/build checks alone do not prove all 75 supplied reference screens are pixel-perfect or all interactions have passed real-device acceptance.

See [docs/releases/0.90.0.md](docs/releases/0.90.0.md).

## 0.30.21 — bounded desktop diagnostics and strict macOS FTP EPSV replies — 9 October 2026

- **Windows/Linux security & privacy:** Diagnostic redaction discards server-controlled text over 64 KiB before regex processing, masks macOS home-folder user names and hides unterminated private key blocks.
- **Executable regression coverage:** New desktop diagnostic privacy tests run in the existing UI check workflow for credential truncation, oversized responses, auth headers, private paths and private-key output.
- **macOS FTP safety:** Strict RFC 2428 EPSV port-reply structure rejects unexpected trailing fields from untrusted FTP servers, with added XCTest cases.
- **Release integrity:** v0.30.20 remains immutable. All six PR and merged-main CI workflows and canonical artifact verification are mandatory before v0.30.21 publication.
- **Limitations:** 75-screen installed-build visual parity and macOS notarization are not claimed.

See [docs/releases/0.30.21.md](docs/releases/0.30.21.md).

## 0.30.20 — cross-platform security, privacy, performance and verified screenshots — 9 October 2026

- **Windows / Linux:** Stop unnecessary 1-second status-clock refreshes in hidden desktop windows; refresh clock immediately upon return. Normal transfer, connection, and progress monitoring remain unchanged.
- **Android:** Mask passwords, tokens and credentials before clipping untrusted network error text to its 600-character UI budget; bound inspection cost and add regression tests for boundary-spanning secrets.
- **macOS:** Limit merged imported saved profiles to 512 without partial mutation; bound private transfer-history file names, migrate existing stored full-path history to basenames and regression-test recovery.
- **README visual fidelity:** Replace only seven existing Windows image assets with actual CI-verified 0.30.19 installed-Windows QA captures; keep the main README's image positions, HTML layout and written sections.
- **Dead-code audit:** Checked TypeScript import/reachability graph, Rust module graph, Kotlin/Swift private-symbol reachability and platform builds/tests. Removed the one-time screenshot importer after use. This does not justify deleting source only because it appears old.
- **Security and privacy review:** Verified fail-closed macOS unsupported FTPS/SFTP operations, file selection, release image SHA256 provenance and no intentionally seeded fake servers/transfer data. No independent penetration test is claimed.
- **Release integrity:** Corrected the previously merged-but-unpublished 0.30.20 source lineage from 0.30.19 to the correct new immutable v0.30.20 tag; existing v0.30.19 remains unchanged.
- **Acceptance limit:** Source-level checks and native build QA do not prove 75 screenshots are pixel-identical. Windows/Linux/Android 1:1 installed-build visual acceptance remains pending for unmatched screens. No macOS screenshot is present in the reference ZIP.

See [docs/releases/0.30.20.md](docs/releases/0.30.20.md).

## 0.30.19 — functional two-pane file manager and upload picker — 9 October 2026

- **Windows/Linux (Files UI):** With an active connection, Upload now opens a native OS file chooser if no local file is selected, in both single and dual-pane layouts. Existing selected-file upload remains one click.
- **Transfer consistency:** After an active transfer batch drains, both dual-pane file lists refresh actual local and remote directories; this matches existing single-pane refresh behavior.
- **Quality:** Regression checks protect the upload event bridge, connected Upload button, two refresh tokens and existing queue semantics.
- **Preservation:** Existing file operation permissions, overwrite/conflict prompts and secure protocols are unchanged. No demo servers/files/progress.
- **Reference status:** 75-screen visual acceptance is still pending installed-build comparisons; this improves real functionality, not certified 1:1 completion.

See [docs/releases/0.30.19.md](docs/releases/0.30.19.md).

## 0.30.18 — premium Help/About interface alignment — 9 October 2026

- Windows and Linux: Reference-shaped live Help/About product identity and resource cards, real version/build/date/platform values, approved tagline, genuine update action and responsive semantic-token styling; decorative mountain artwork removed.
- Android: Centered official icon/version, real product/security/privacy facts, and localized clickable official resources, accessible on compact screens.
- macOS: Installed app icon, responsive brand/resource panels, truthful FTP-only operation status and working external links. The concept ZIP has no macOS design screenshot.
- CI: New source-level reference-hierarchy regression guard; all existing workflow gates still mandatory.
- Limitation: 75 reference mockups remain pending installed-build pixel acceptance, not claimed as completed 1:1 layouts. No fake connection/activity data is shipped.

See [docs/releases/0.30.18.md](docs/releases/0.30.18.md).

## 0.30.17 — functional help resources and accurate cross-platform messaging — 9 October 2026

- **Windows/Linux:** About and Help now link to the canonical GitHub support, documentation, privacy policy and project releases instead of the retired public site; premium approved slogan restored throughout the real About workspace.
- **Android:** About hyperlinks use the same verified GitHub destinations and remain guarded by the existing HTTPS allowlist. Repository link title and description are localized for all 24 Android languages.
- **macOS:** Help/About links are functional project URLs. Security text distinguishes available FTP operations from FTPS/SFTP, still blocked pending identity verification.
- **CI:** checks the real in-app URLs, approved slogan and the unaffected official update endpoint; retains all six build/protocol/security gates.
- **Honest acceptance:** no pixel-perfect 75-screen claim without installed-build comparisons. macOS remains a non-notarized Preview.

See [docs/releases/0.30.17.md](docs/releases/0.30.17.md).

## 0.30.16 — unified premium live surface colors — 9 October 2026

- Windows/Linux primary sidebar now consumes the actual semantic panel token rather than a divergent hardcoded navy value; user-selected themes continue to work.
- macOS SwiftUI sidebar uses the same exact `#0D192B` panel shade as the canonical Android and desktop dark palette.
- Android rows and input surfaces derive from the existing shared Kotlin palette rather than duplicating RGB values.
- Extends mandatory CI branding checks to lock the shared live colors across all four supported platform implementations.
- No claim of complete 75-screen pixel acceptance: UI screenshots and functionality remain subject to installed-build checks. macOS FTPS/SFTP security limitations remain unchanged.

See [docs/releases/0.30.16.md](docs/releases/0.30.16.md).

## 0.30.15 — premium design parity and cross-platform hardening — 9 October 2026

- Windows/Linux: reference-width premium sidebar, consistent active/disabled keyboard focus states and preserved compact-window behaviour.
- Android: a single approved launcher/vector mark replaces the divergent Canvas ghost in the actual header and sidebar; Android 12–15 platform splash now uses the premium vector and navy canvas.
- macOS: refined SwiftUI connection action and sidebar brand lockup, compact-window minimum and previously merged exclusive `0600` private FTP staging protections.
- All 75 Windows/Linux/Android reference screen IDs are now mapped to live source components; the exact-head CI contract detects missing screens, but pixel acceptance remains pending.
- The source train advances from published v0.30.14 to v0.30.15 without retargeting any public release tags. macOS remains a Preview without FTPS/SFTP operations or notarization.

See [docs/releases/0.30.15.md](docs/releases/0.30.15.md).

## Unreleased — macOS FTP private download staging

- macOS plain-FTP downloads now create unique temporary files with exclusive, no-symlink POSIX creation and owner-only `0600` permissions before streaming any server data.
- Existing staging paths cannot be overwritten, even if an attacker substitutes a symlink. Transfer failures continue to remove incomplete data and close the FTP transport.
- Adds Swift regression coverage for private permissions, collision rejection and symlink protection.
- macOS FTPS/SFTP remain disabled pending complete certificate/hostname and SSH host-key verification; no protocol-security checks were bypassed.

## 0.30.14 — premium cross-platform brand foundations — 8 October 2026

- Applies the supplied premium navy/electric-blue design tokens to the real Windows/Linux, Android and macOS UI components rather than displaying mockups as application backgrounds.
- Refreshes the desktop brand mark frame, Android launcher vector and platform accent/status palettes; retains accessible focus states and reduced-motion behavior.
- Adds a shared design contract identifying screenshot/reference screens, platform-specific layout differences and the remaining measured parity/functional release blockers.
- This is a visual foundation, not a claim of 75 finished production screens or FTPS/SFTP macOS parity.

See [docs/releases/0.30.14.md](docs/releases/0.30.14.md).

## 0.30.13 — macOS FTP reliability and publication lineage — 8 October 2026

- Fixes actual macOS FTP RETR/STOR names and per-download unique staging filenames; adds hostile server-listing filtering, bounded FTP control replies and Swift regression tests.
- Locks the macOS FTP wire command and safety contracts into release-blocking CI.
- Distinguishes the preceding merged source version 0.30.12 from the latest **published** canonical release 0.30.10, and makes release publication verify the actual latest GitHub Release instead of waiting for missing 0.30.11/0.30.12 tags.
- Preserves Windows/Linux protocol and native build gates, Android emulator checks, and macOS Preview limitations without claiming unsupported cross-platform parity.

See [docs/releases/0.30.13.md](docs/releases/0.30.13.md).

## 0.30.12 — privacy and security hardening — 6 October 2026

- Hardens Windows/Linux encrypted backup restore with bounded input/decompression, Ghost FTP-only credential targets, private staging files, stronger new-backup password policy, explicit in-memory secret overwrites, command-layer secret wiping and guaranteed temporary snapshot cleanup.
- Prevents credential-bearing MCP child-process stderr from being reflected into UI diagnostics.
- Adds Android secure-window, tapjacking resistance and removal of persistent document grants while retaining memory-only passwords and strict FTPS/SFTP verification.
- Tightens macOS Keychain storage to unlocked, device-only, non-synchronizing items and validates/bounds password-free profile backup restore.
- Extends release-blocking security contracts and regression tests across desktop, Android and macOS.

See [docs/releases/0.30.12.md](docs/releases/0.30.12.md).

## 0.30.11 — cross-platform workspace parity and connection health — 6 October 2026

- Aligns macOS to the Windows/Linux six-workspace shell: Files, Sites, Transfers, Sync & Backup, Settings and Help & About, plus New connection.
- Removes the separate macOS Settings window and keeps primary navigation inside one persistent app shell.
- Adds credential-free macOS transfer history and password-free site profile backup/restore with regression tests.
- Fixes macOS transfer/save-panel interpolation so actual file names are displayed.
- Adds Android Sync & Backup with system-document JSON export/restore, a 256 KiB restore bound and explicit password exclusion.
- Extends Android emulator smoke to click through the new workspace.
- Adds Windows/Linux live connection-health status with visible Healthy / Checking / Needs attention states and visible-window periodic probes.
- Adds cross-platform workspace parity CI and a macOS private Swift dead-code audit while preserving existing TypeScript, Rust and Android audits.
- Bounds macOS profile restore input and recovers interrupted persisted transfers as Cancelled on the next launch.

See [docs/releases/0.30.11.md](docs/releases/0.30.11.md).

## 0.30.10 — streamed macOS FTP upload and download — 6 October 2026

- Adds real macOS plain-FTP `STOR` upload and `RETR` download over extended-passive data connections.
- Streams file payloads in 64 KiB chunks instead of buffering whole transfers in memory.
- Downloads to sibling `.ghostftp-*.part` staging files and promotes only after a successful FTP completion reply.
- Uses explicit macOS open/save panels and security-scoped URL access for user-selected files.
- Rejects invalid/traversal-style and command-injected remote transfer names before issuing FTP commands.
- Fails the FTP session closed after ambiguous transfer failure so stale control replies cannot contaminate later operations.
- Refreshes MLSD directory state after successful uploads and exposes transfer progress/state in the SwiftUI Preview.
- Keeps FTPS/SFTP on macOS explicitly unfinished until real TLS/SSH verification is implemented.
- Updates the locked `source-map-js` build dependency to 1.2.2 instead of suppressing the high-severity audit finding.
- Corrects npm dev-audit severity classification while keeping every unknown high/critical finding release-blocking.

See [docs/releases/0.30.10.md](docs/releases/0.30.10.md).

## 0.30.9 — real macOS FTP browsing and cross-platform connection health — 6 October 2026

- Hardens connection host parsing across desktop, Android and macOS so URL/credential/path/inline-port/control-character input fails before transport use.
- Adds a real macOS plain-FTP control session with greeting/authentication, TYPE I, PWD/CWD/NOOP/QUIT and bounded timeout/cancellation behavior.
- Adds real macOS EPSV + MLSD directory browsing, typed listing rows and an 8 MiB fail-closed listing-buffer limit.
- Adds live Windows/Linux FTP/FTPS NOOP and SFTP-channel health checks, including saved, Quick Connect and refocused sessions.
- Adds authenticated Android FTP/FTPS NOOP and SFTP PWD health probes without relaxing TLS or SSH host-key verification.
- Keeps macOS FTPS/SFTP, upload/download, Developer ID signing and notarization explicitly unfinished rather than presenting them as production-ready.
- Keeps exact-head Quality, protocol E2E, native build, Android, Windows hardening and macOS gates mandatory before canonical publication.

See [docs/releases/0.30.9.md](docs/releases/0.30.9.md).

## 0.30.8 — macOS foundation and cross-platform diagnostic hardening — 5 October 2026

- Starts the dedicated SwiftUI macOS client with Keychain-backed optional password storage, validated FTP/FTPS/SFTP profiles and a separate macOS CI/preview packaging gate.
- Keeps macOS transport checks honest: TCP reachability is not presented as protocol authentication, plain FTP is warned as unencrypted, and future FTPS/SFTP sessions must validate certificate/hostname or SSH host key before file operations.
- Redacts remaining user-visible Windows/Linux errors across Directory Diff, external editing, host-key prompts, Settings, Sync, Import, Agent Bridge and Skills.
- Adds Android runtime diagnostic sanitization with JVM and production-contract regression coverage while retaining lifecycle, SAF and credential-state protections.
- Extends canonical 0.30.8 publication to wait for the macOS gate and attach a clearly labeled ad-hoc-signed macOS Preview plus macOS source archive.
- Keeps exact-head Quality, real FTP/FTPS/SFTP E2E, Windows/Linux native build, Android and Windows hardening gates mandatory, with the macOS gate added for this release.

See [docs/releases/0.30.8.md](docs/releases/0.30.8.md).

## 0.30.7 — desktop production hardening, transfer safety and localization — 5 October 2026

- Prevents same-name batch transfer races by reserving destination names immediately after successful enqueue.
- Serializes Transfer Center pause/resume/cancel/retry/priority actions per transfer and queue-wide pause/resume actions.
- Makes Sync & Backup mutation failures propagate correctly so failed saves and actions cannot appear successful or close prematurely.
- Uses platform-neutral Sync path hints and strengthens Linux parity coverage for the shared Windows/Linux desktop UI.
- Removes raw Quick Connection and Site Manager connection diagnostics from the WebView console and clears quick-connect secrets before close.
- Replaces placeholder icon generation with fail-closed validation of reviewed production Ghost FTP brand assets.
- Completes Android resource-backed navigation/workspace/session localization parity and adds duplicate/missing resource enforcement.
- Excludes the Android session password field from Autofill in addition to saved Activity state.
- Keeps exact-head Quality, protocol E2E, Windows/Linux native build, Android and Windows hardening gates mandatory.

See [docs/releases/0.30.7.md](docs/releases/0.30.7.md).

## 0.30.6 — transfer integrity, mobile UX and security hardening — 4 October 2026

- Remote overwrite and rename existence probes now fail closed across Dynamics, Shopify, HubSpot, OneDrive, Dropbox, FTP, Agent and object-backed paths instead of treating transport, permission or API failures as proof that a target is absent.
- Agent protocol responses distinguish confirmed not-found conditions from operational failures so destructive overwrite decisions propagate ambiguous errors safely.
- Android now uses a responsive left navigation drawer on compact screens, preserves the persistent navigation rail on larger screens and replaces popup confirmation dialogs with inline in-app confirmation UI.
- Android networking disables global cleartext traffic, explicitly warns when plain FTP is selected and removes unused keyboard-interactive SSH authentication.
- Ghost FTP Agent identity/fingerprint handling now rejects malformed or incorrectly sized X25519 keys and identity-file I/O failures; Unix identity files are enforced as owner-only `0600` instead of ignoring permission-hardening failures.
- Desktop official Support, Documentation, Privacy and EULA destinations are centralized and restricted to approved external URLs.
- Advertised desktop locale coverage now has enforced reference-UI parity across all registered languages, including completion dictionaries for previously incomplete locales.
- Production CI regressions found during the hardening cycle were fixed without weakening formatting, protocol E2E, Android, native build or Windows hardening gates.

See [docs/releases/0.30.6.md](docs/releases/0.30.6.md).

## 0.30.5 — Settings ordering and Android URI lifecycle hardening — 4 October 2026

- Serializes Windows/Linux Settings persistence so rapid preference changes cannot complete durable database writes out of user-action order.
- Prevents failed older preference writes from rolling the UI back over a newer action by tracking per-setting revisions and the last durable value.
- Serializes live transfer-engine IPC updates for concurrency, retries, throttle and delta sync so native runtime state cannot finish out of user-action order.
- Gives Reset to Defaults, notification permission and shell PATH integration one shared async mutation lock and busy state.
- Keeps Reset to Defaults locked through recovery and restores the previous DB snapshot, live transfer-engine settings and shell PATH state before returning failure.
- Prevents Preferences from closing while an OS-level Settings mutation is still running.
- Rejects Android picker URIs that cannot actually be opened for reading instead of presenting an unusable file as selected.
- Revalidates saved Android upload URIs after Activity recreation and clears stale grants fail-closed.
- Adds desktop interaction-contract and Android instrumentation/production-contract coverage for the new lifecycle guards.
- Keeps exact-head Quality, real FTP/FTPS/SFTP E2E, Windows/Linux native build, Android and Windows hardening gates mandatory.

See [docs/releases/0.30.5.md](docs/releases/0.30.5.md).

## 0.30.4 — cross-platform interaction serialization — 4 October 2026

- Serializes Agent Bridge master, endpoint, session-access and approval-policy mutations on Windows/Linux so rapid or conflicting clicks cannot race backend IPC state.
- Disables Bridge mutation controls while an operation is in flight and exposes endpoint Start/Stop busy state.
- Prevents Android Pick file, Reset Transfers and Reset Connection from mutating visible transfer context while a transfer/remote operation is active.
- Makes Android Settings Disconnect reflect the real authenticated-session state instead of remaining clickable while disconnected.
- Adds desktop interaction-contract and Android instrumentation/production-contract coverage for the new state guards.
- Keeps the exact-head Quality, real FTP/FTPS/SFTP E2E, Windows/Linux native build, Android and Windows hardening release gates mandatory.

See [docs/releases/0.30.4.md](docs/releases/0.30.4.md).

## 0.30.3 — Android interaction-state and dead-code hardening — 3 October 2026

- Fixes Android action availability so disconnected sessions no longer expose Refresh, Disconnect or remote file operations as actionable controls.
- Keeps the local Android file picker available before connection while guarding remote Upload until a session exists.
- Adds click-by-click instrumentation for disconnected and invalid-session enabled states.
- Serializes Windows/Linux Sync pair toggle, Sync now and Remove actions so duplicate/conflicting IPC mutations cannot race from rapid clicks.
- Adds an Android private Kotlin symbol audit so declaration-only private functions and fields fail the production contract.
- Keeps runtime npm high/critical findings release-blocking while machine-checking the temporary dev-only upstream `braces` advisory exception.
- Preserves the existing cross-platform exact-head quality, real protocol E2E, native build, Android and Windows hardening release gates.

See [docs/releases/0.30.3.md](docs/releases/0.30.3.md).

## 0.30.2 — cross-platform UX and transfer-integrity hardening — 3 October 2026

0.30.2 follows published 0.30.1 and packages the safety and polish completed after that canonical tag.

- Protects desktop overwrite downloads with sibling staging, backup-before-promotion and rollback so failed/canceled transfers cannot truncate an existing local destination.
- Extends staged local replacement to Ghost FTP Agent whole-file fallback while preserving the hash-verified delta path.
- Makes desktop SFTP Rename conflict probing and directory-upload metadata handling fail closed on ambiguous errors.
- Keeps Android FTP/FTPS/SFTP staged replacement fail closed with explicit existence classification, backup, promotion and rollback recovery.
- Adds a bounded Android instrumentation retry only for the confirmed Package Manager split-APK `Broken pipe` transport failure; real test failures stay blocking.
- Makes the Android connection form protocol-aware: FTP/FTPS/SFTP default ports follow 21/21/22 without overwriting custom ports, and SFTP fingerprint input appears only when relevant.
- Adds click-through instrumentation and production-contract coverage for protocol switching, custom-port preservation and SFTP security-field visibility.
- Compacts the shared Windows/Linux Files toolbar at minimum native widths so all contextual actions remain reachable without horizontal panning.
- Gives the active-site desktop control an explicit accessible name with the current site and action.
- Removes the unused Android `MAX_QUEUE_ROWS` alias and confirms no declaration-only private symbols remain in the audited Android Activity/connection controller, while mandatory desktop source-reachability and unused-local checks remain active.
- Synchronizes the 0.30.2 version/build metadata across desktop, Rust workspace, Android, Go compatibility tools and updater templates.
- Splits npm security validation into a zero-tolerance runtime audit plus a machine-checked dev-only exception for the unresolved upstream `braces` advisory, rejecting any unrelated or runtime high/critical finding.

See [docs/releases/0.30.2.md](docs/releases/0.30.2.md).

## 0.30.1 — staged-upload safety and version-line hardening — 2 October 2026

0.30.1 follows published 0.20.10 and starts a broader hardening cycle.

- Makes Android FTP/FTPS/SFTP staged upload replacement fail closed when an existing remote target cannot be safely preserved.
- Requires explicit remote-target existence verification before promotion instead of interpreting backup-rename failure as target absence.
- Refuses promotion when a target appears during an in-progress upload.
- Reports failed backup restoration and preserves the remote backup path for manual recovery instead of silently discarding recovery failure.
- Adds Android regression coverage and production-contract checks for staged replacement safety.
- Centralizes staged remote replacement across FTP/FTPS/SFTP so backup, promotion, rollback and temporary cleanup use one fail-closed transaction.
- Adds JVM regressions for existence-check denial, backup/promotion failures, rollback success/failure, late target races and SFTP `NO_SUCH_FILE` versus permission/protocol failures.
- Makes desktop SFTP Rename candidate probing fail closed so permission, connection and protocol errors can never be mistaken for an available destination.
- Adds Rust regressions proving only a positively classified missing path may be selected by the bounded Rename candidate search.
- Stops directory uploads from silently skipping local entries whose metadata cannot be read; the operation now fails closed with the affected source path.
- Aligns Agent Bridge directory-upload preflight with the same metadata guard so its approval summary cannot authorize a silently incomplete source tree.
- Stages desktop whole-file downloads into transfer-specific sibling files and promotes them only after successful completion, so failed/canceled overwrite downloads cannot truncate an existing local destination.
- Uses backup-before-promotion rollback for local replacement and routes the Ghost FTP Agent whole-file fallback through the same staged protection while preserving its existing hash-verified delta path.
- Allows intentional forward SemVer jumps only when the new version is strictly newer and `previousVersion` matches the exact published base.
- Adds Windows-hardening concurrency so superseded PR/ref runs are canceled instead of consuming runners.

See [docs/releases/0.30.1.md](docs/releases/0.30.1.md).

## 0.20.10 — protocol edge cases and conflict safety — 2 October 2026

0.20.10 follows published 0.20.9 with real protocol edge-case coverage and stricter fail-closed conflict handling.

- Adds zero-byte, Unicode remote-name and permission-denied FTP/FTPS/SFTP E2E coverage.
- Proves changed SFTP host keys are surfaced as mismatches, rejected by default and replaced only after explicit trust.
- Expands pause/resume coverage to a non-aligned multi-MiB payload spanning repeated chunk boundaries.
- Fixes remote conflict rename semantics for dotfiles and Windows-style paths.
- Prevents exhausted Rename candidate searches from falling back to a colliding existing path.

## 0.20.9 — transfer history and release/updater hardening — 1 October 2026

0.20.9 follows published 0.20.8 with a real transfer-history export and hardened release/updater publication.

- Adds end-to-end desktop CSV transfer-history export through Transfer Center, state, IPC and the persisted Rust transfer ledger.
- Neutralizes spreadsheet-formula prefixes in exported path cells and excludes raw backend error text from the shareable CSV.
- Stable GitHub packages may publish without private updater keys; unsigned in-app updater metadata is never generated.
- When updater signing is enabled, signatures, exact-version manifest and Update-Service package are required as an all-or-nothing set and re-verified in the final publish script before tag mutation.
- Extends source reachability to Rust crate module graphs and referenced CI/update/Android helper scripts.
- Expands operational Node/MJS and shell syntax checks.
- Adds Android JVM unit tests for connection input/path safety and cooperative cancellation, and makes `testDebugUnitTest` part of the Android gate.
- Refreshes active documentation from stale RC/current-cycle claims to the 0.20.9 / previous 0.20.8 line.
- Keeps Android production and installable-preview signing semantics explicitly separate.

See [docs/releases/0.20.9.md](docs/releases/0.20.9.md).

# Changelog

## 0.20.8 — cross-app action parity hardening — 1 October 2026

0.20.8 follows published 0.20.7 with Android action parity and stronger click-through enforcement.

- Adds remote Rename on Android for FTP, explicit FTPS and SFTP using the real protocol clients.
- Expands Android Delete to remove either a remote file or an empty remote folder; non-empty folders are never removed recursively.
- Adds long-press folder selection so directory rename/delete actions can target a folder without navigating into it first.
- Replaces the informational-only Android Settings workspace with working Clear Activity, Reset Transfers, Reset Connection and Disconnect controls.
- Persists the non-secret rename target across Activity recreation while continuing to clear passwords and authenticated session state.
- Expands instrumentation smoke coverage and the Android production contract so these actions cannot silently regress into dead UI.

See [docs/releases/0.20.8.md](docs/releases/0.20.8.md).

## 0.20.7 — dead-code and source-reachability hardening — 1 October 2026

0.20.7 follows published 0.20.6 with repository-wide TypeScript dead-code enforcement and source reachability checks.

- Enables TypeScript unused-local diagnostics for the desktop application and shared file-ui package.
- Adds a production Quality gate that walks desktop TypeScript entrypoints and fails on source files that are not reachable from the active application/package graph.
- Keeps cleanup evidence compiler- and entrypoint-driven so files are deleted only when they are demonstrably unused.
- Preserves the 0.20.6 production bundle budget and all exact-SHA release gates.

The audit removed 11 unreachable frontend files: `IconPicker.tsx`, `KeyboardSettings.tsx`, `ProfileEditor.tsx`, `PromptModal.tsx`, `RemoteControlSettings.tsx`, `ui/Badge.tsx`, `ui/Skeleton.tsx`, `ui/Tooltip.tsx`, `brandIconData.ts`, `brandIcons.tsx` and the legacy host `lib/fileIcons.tsx` shim.

TypeScript also identified 21 unused imports/declarations across active files. Those were removed from FilePane, Settings, Site Manager, Terminal and settingsStore, together with the now-unreferenced breadcrumb parser/helper chain.

See [docs/releases/0.20.7.md](docs/releases/0.20.7.md).

## 0.20.6 — frontend bundle-size hardening — 1 October 2026

0.20.6 follows published 0.20.5 with measurable desktop frontend bundle-size hardening.

- Replaced the eager full Material Icon Theme manifest and ~900-icon glob with a curated offline icon set for common development, document, media, archive and creative file types.
- Preserved Ghost FTP's existing Lucide fallback for file types outside the curated branded set.
- Split file-browser, i18n and generated brand-icon data into dedicated stable production chunks instead of keeping them in the main application chunk.
- Added a hard production JavaScript bundle budget: any emitted JS chunk above 500 KiB fails the desktop build instead of only producing a Vite warning.
- Kept all file icons local to the application; no runtime icon network requests were introduced.

See [docs/releases/0.20.6.md](docs/releases/0.20.6.md).

## 0.20.5 — Android API and edge-to-edge hardening — 1 October 2026

0.20.5 follows published 0.20.4 with Android 15 system-bar compatibility and SFTP credential API hardening.

- Replaced the deprecated JSch String password setter with the byte-array API and zeroed the temporary UTF-8 password buffer immediately after JSch copied it.
- Removed direct deprecated Android status/navigation bar color assignments from the Activity.
- Added Android 15 system-bar inset handling so the programmatic root layout remains clear of enforced edge-to-edge system UI on API 35+.
- Added an API 35 theme override that keeps Ghost FTP's dark system-bar icon contract without deprecated status/navigation bar color attributes.
- Added Android production-contract checks that reject reintroduction of deprecated SFTP password and system-bar APIs.
- Preserved the existing FTP/FTPS/SFTP behavior, Android emulator click-through smoke, clean install/reinstall checks and exact-SHA release gates.

See [docs/releases/0.20.5.md](docs/releases/0.20.5.md).

## 0.20.4 — CI runtime and build-config hardening — 1 October 2026

0.20.4 follows published 0.20.3 with CI runtime modernization and build-configuration cleanup.

- Updated first-party GitHub Actions used by the release-relevant workflows to their current supported major trains: checkout/setup-node/setup-go v7, setup-java v6, setup-android v4, Gradle Actions v6 and upload-artifact v7.
- Disabled setup-go dependency caching in the two helper-tool workflows because the helper modules intentionally have no `go.sum`, eliminating the recurring false cache warning.
- Replaced Vite config `__dirname` usage with ESM-safe `fileURLToPath(import.meta.url)` directory resolution so Vite 8 native config loading no longer reports the compatibility warning.
- Added a CI/runtime regression contract that rejects stale action majors, re-enabled unsupported Go cache behavior and reintroduction of Vite `__dirname`.
- Preserved the existing exact-SHA Quality, protocol E2E, native build, Android and Windows hardening release gates.

See [docs/releases/0.20.4.md](docs/releases/0.20.4.md).

## 0.20.3 — file-action reliability hardening — 1 October 2026

0.20.3 follows published 0.20.2 with shared file-browser interaction hardening and release-documentation alignment.

- Serialized shared file-browser confirmation and prompt actions so asynchronous operations cannot be submitted twice while still running.
- Kept rename, new-folder, chmod and delete dialogs open when the underlying filesystem operation fails, allowing a safe retry instead of presenting a premature close as success.
- Added generic in-dialog failure feedback without exposing raw backend errors; detailed errors continue through the existing file-pane error path.
- Removed redundant prompt focus logic and kept focus trapping/restoration under the shared dialog hook.
- Added interaction-contract guards for shared file-ui async action locking and failure propagation.
- Corrected Android release documentation to match the current unsigned production APK plus separate installable-preview validation policy.

See [docs/releases/0.20.3.md](docs/releases/0.20.3.md).

## 0.20.2 — UI and launch-smoke hardening — 1 October 2026

0.20.2 follows published 0.20.1 and carries the post-0.20.1 Android/desktop polish that was merged after the 0.20.1 tag.

- Reworked Android into exclusive Files, Sites, Transfers, Settings and Help & About workspaces behind a persistent left navigation rail instead of one long stacked screen.
- Preserved only non-secret Android workspace state across Activity recreation while keeping passwords and authenticated sessions out of saved state.
- Fixed Android workspace navigation so the selected workspace is scrolled into the visible content area, including the Transfers viewport case caught by emulator instrumentation.
- Made the Android launcher smoke verify the real package-specific RESUMED Activity state and live PID instead of depending on unstable human-readable `am start -W` output formatting.
- Kept Android production contract, lint/APK build, click-through instrumentation, clean install, reinstall and launch proof as release blockers.
- Hardened the shared Windows/Linux Disconnect action so async disconnect errors are surfaced through the normal redacted error path.
- Centralized Windows/Linux workspace resolution for the app shell, primary sidebar and title bar to remove duplicated navigation-state mapping.
- Retained the 0.20.1 transfer worker-registration race fix and exact-SHA Quality, protocol E2E, native build, Android and Windows hardening gates.

See [docs/releases/0.20.2.md](docs/releases/0.20.2.md).

## 0.20.1 — patch cycle — 30 September 2026

0.20.1 follows canonical 0.20.0. It is not considered published until the exact-source GitHub Release and required assets exist.

- Closed a desktop transfer worker-registration/finalization race where an immediately completed worker could finish before its `JoinHandle` was recorded, leaving stale completed task state in memory.
- Added Tokio regression coverage for the completed-before-registration interleaving and routed download, upload and manual-retry workers through the race-safe registration helper.
- Advanced desktop, Rust workspace, Android, compatibility-tool and updater metadata to 0.20.1 with Android `versionCode` 211030.
- Simplified Android release packaging so it no longer depends on private `ANDROID_RELEASE_*` secrets or a second optional signing branch.
- The Android gate now always verifies an intentionally unsigned production `com.ghostftp.android` APK plus a non-debuggable installable preview used for clean-install/reinstall/launch smoke; canonical release naming keeps the unsigned production artifact explicitly marked `.unsigned`.
- Reworked the Android shell into separate Files, Sites, Transfers, Settings and Help & About workspaces behind a persistent left navigation rail, with workspace state preserved across Activity recreation without persisting credentials.
- Hardened the shared Windows/Linux title-bar Disconnect action so asynchronous disconnect failures are caught locally, redacted through the normal error path and surfaced to the user instead of falling through to the global async handler.
- Centralized the Windows/Linux workspace resolver used by the app shell, primary sidebar and title bar, removing three independent copies of workspace-state mapping and adding a regression guard against reintroduction.
- Refreshed build, QA, product, versioning and release documentation for the patch cycle while keeping documentation imagery pinned to the latest published release until new release-proven captures can replace it.

See [docs/releases/0.20.1.md](docs/releases/0.20.1.md).

## 0.20.0 — release cycle — 30 September 2026

0.20.0 follows canonical 0.19.0; live publication status is determined by GitHub Releases.

- Added a durable, credential-free desktop transfer ledger in SQLite so interrupted queue/history state survives process restart and application updates.
- Recovered transfers now reconnect through the saved profile and OS credential store; cross-process retries restart safely from byte zero when source identity cannot be proven, preventing hybrid/corrupted files.
- Bounded terminal transfer history during runtime while preserving active transfers, avoiding unbounded in-memory and SQLite growth in long-running clients.
- Made FTP and explicit FTPS pause/resume byte-accurate, including cooperative ABOR cleanup, fresh authenticated control-session recovery after interrupted transfers, and verified resumed uploads with safe full-restart fallback when the remote final size is wrong.
- Expanded real FTP/explicit-FTPS protocol E2E coverage for pause/resume, cancellation, ABOR race recovery, control-channel isolation and I/O failure cleanup, plus real OpenSSH SFTP non-zero-offset resume primitive verification.
- Hardened Android transfers with staged upload/download replacement, lifecycle-aware cancellation for upload/download/delete/new-folder actions, and deterministic stream cleanup.
- Corrected Android SAF persisted-permission handling so the picker keeps persistable access while `takePersistableUriPermission` receives only valid READ/WRITE grant modes.
- Tightened Android stable-signing continuity so an existing stable APK must be downloadable, inspectable and signed by the same certificate; failures now block release rather than silently skipping the check.
- Kept Windows console-free helper hardening, Windows NSIS/MSI lifecycle smoke, Linux AppImage/DEB/RPM lifecycle smoke and exact-head release gates mandatory.
- Hardened release CI against transient Ubuntu APT stalls with bounded retries/timeouts and extended exact-SHA gate waiting so valid Windows/Linux/Android release candidates are not dropped by a premature orchestration timeout.
- Updated release/version metadata, documentation and updater templates for 0.20.0.

See [docs/releases/0.20.0.md](docs/releases/0.20.0.md).

## 0.19.0 — release cycle — 27 September 2026

0.19.0 follows canonical 0.18.0; live publication status is determined by GitHub Releases.

- Branded the canonical Windows NSIS Setup with Ghost FTP installer/uninstaller icons, header/sidebar artwork and the root EULA as the interactive licence page.
- Added real silent Setup install/uninstall smoke coverage to the canonical Windows native build.
- Added Linux AppImage/DEB/RPM lifecycle and package metadata checks.
- Updated Android FTP/FTPS and SFTP libraries to maintained releases.
- Switched native release codegen to size-focused `opt-level = "s"` while retaining LTO, one codegen unit, panic abort and stripped symbols.
- Explicitly disabled optional AppImage media-framework bundling because Ghost FTP does not require audio/video playback.
- Reduced CI native artifact staging to final package files instead of expanded bundle directories.
- Added artifact size budgets and build-summary size reporting.
- Fixed updater note synchronization and hardened version-sync against concurrent branch pushes.
- Kept README/documentation imagery pinned to the newest published release tag.
- Removed the obsolete website application source, website CI/release packaging and active website roadmap/docs.
- Added release-proven real native application screenshot gallery to the root README.
- Added Android emulator click-through instrumentation and desktop-aligned Files/Sites/Transfers/Settings/Help & About navigation.
- Made Android run on every `main` push so exact-SHA release orchestration always has a mobile gate.
- Removed a dead preview verifier that depended on a non-existent mock runtime.
- Updated EULA, commercial licence, privacy, security, support and third-party notices for the app-only distribution model.

See [docs/releases/0.19.0.md](docs/releases/0.19.0.md).

## 0.18.0 — published — 27 September 2026

0.18.0 was published after 0.17.0 and established the canonical release-image provenance/native-build flow.

- Added CI provenance validation that keeps README/documentation images byte-identical to the newest published Ghost FTP release tag.
- Consolidated duplicate Windows/Linux Tauri build paths into one canonical production native build.
- Kept Windows native-window screenshot QA in the canonical build and added its evidence archive to release packaging.
- Removed the obsolete duplicate native build workflow and stale RC-era workflow references.
- Removed hard-coded `v2.1.1-Preview` source package naming from the active build path.
- Fixed version synchronization so ignored release-note paths no longer break the bot commit.
- Made version synchronization refresh and commit the canonical Cargo.lock atomically with Cargo metadata changes.
- Kept exact-SHA quality, real protocol E2E, Android and Windows hardening around the canonical native build.
- Continued the no-version-only policy.

See [docs/releases/0.18.0.md](docs/releases/0.18.0.md).

## 0.17.0 — published — 27 September 2026

- Completed the canonical public-history migration.
- Hardened Windows background helper processes against unintended console flashes.
- Added Windows helper-process regression checks.
- Made Android validation run on every pull request to `main`.
- Allowed meaningful fixes to remain within the active development version without forcing a version-only bump.
- Published normalized Windows, Linux, Android, source, documentation and SHA-256 assets.

See [docs/releases/0.17.0.md](docs/releases/0.17.0.md).

## Older canonical history

Canonical release notes for `0.1.0` through `0.16.0` are retained under `docs/releases/`.

The older `2.1.1-rc.*` identifiers are historical aliases only. Their verified mapping/provenance is recorded in `docs/releases/version-map.json`; they are not the active version scheme.


- Candidate: persist portable consistency proof JSON for indexed recovery transitions and add an offline, explicitly provisioned independent witness with monotonic SQLite commits and negative proof tests. Operator authorization and a separately authenticated initial root are mandatory; application enforcement, trusted-root export UI, streaming archive and native rollback are not yet integrated.
