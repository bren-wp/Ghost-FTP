# Ghost FTP 1.0.1 — production acceptance register

Baseline: `c37ecb38914dc35400b8ccf744bc789a16752086` (merged PR #379). GitHub Releases reports v1.0.0 published with 19 assets; this is distribution evidence, not proof of full functional acceptance. No existing release bytes or tags are changed.

Status semantics: PASS = exact candidate execution evidence for the stated scope; FAIL = demonstrated defect; PARTIAL = existing implementation or narrower/historical evidence, full required acceptance incomplete; NOT TESTED = no current candidate execution evidence. A proposed correction remains unverified until its regression and native acceptance run. This register is an initial subsystem inventory, not the complete per-control UI/IPC/native matrix.

| # | Required acceptance | Initial status | Evidence / remaining gate |
|---|---|---|---|
| 1 | Repository audit | PARTIAL | Recursive tree inventoried (933 entries); complete source review outstanding. |
| 2 | Every functional option | PARTIAL | Existing FUNCTIONAL_OPTION_MATRIX.md is incomplete; enumerate each UI/IPC/native route. |
| 3 | Bug remediation | FAIL | Legacy migration deleted both keys after importing one; targeted candidate and regressions added; run exact-head tests. |
| 4 | Native file manager | PARTIAL | Existing file-ui and native routes; 10k entries, conflicts, permissions, destructive actions on installed OS builds. |
| 5 | Connection lifecycle | PARTIAL | Previous session regressions; real reconnect, timeout and network interruption. |
| 6 | Protocol interoperability | PARTIAL | Baseline protocol E2E run 47964650526 succeeded; diverse real servers, all protocol actions and >4 GiB integrity outstanding. |
| 7 | Cloud providers | NOT TESTED | Authorized accounts, refresh/revoke and actual remote operations required. |
| 8 | Transfer engine | PARTIAL | Existing queue and transfer manager; 1/4/8/16/32 jobs, cancellation/resume and SHA-256 evidence required. |
| 9 | Cross-restart recovery | PARTIAL | Prior release notes document witness/catalog limitations; real restart and power-loss tests. |
| 10 | Authenticated ledger | PARTIAL | Recovery catalog and admission receipts exist; authenticated state transitions, anti-rollback and reconciliation outstanding. |
| 11 | Native background service | PARTIAL | In-process Rust scheduler is not an OS service; Windows/Linux service lifecycle and least privilege required. |
| 12 | Multi-job scheduler | PARTIAL | SQLite CAS, max 128 jobs and execution receipts exist; current loop awaits jobs serially; independent admissions, timezone/missed-run policy and native tests outstanding. |
| 13 | Bidirectional synchronization | PARTIAL | Existing sync implementation; three-way conflict, dry-run, deletion safety and native failure tests. |
| 14 | Editor | PARTIAL | Existing native editor; revision checks, crash recovery and overwrite conflict acceptance. |
| 15 | Search and analysis | NOT TESTED | Search/filter/duplicate/disk usage and large-tree native acceptance. |
| 16 | Preview | PARTIAL | Prior resource lifecycle audit; cache integrity, memory and crash tests. |
| 17 | SSH terminal and Agent | PARTIAL | Existing terminal/Agent routes; real authentication, isolation and lifecycle tests. |
| 18 | Site manager | NOT TESTED | Native profile CRUD, organization, import/export and credential safety. |
| 19 | Credential protection | PARTIAL | Baseline native-vault candidate/failure workflows successful; real locked/unavailable Windows/Linux vaults and no plaintext fallback acceptance. |
| 20 | Backup and restore | NOT TESTED | Authenticated backup, atomic restoration, migration and preservation on both OSes. |
| 21 | Update engine | PARTIAL | Existing signed-update policy; invalid signature, downgrade, interrupted install and rollback tests; manual unsigned release policy unchanged. |
| 22 | Performance | NOT TESTED | Same-environment before/after CPU, RAM, disk, network and latency measurements. |
| 23 | Security/backdoor audit | PARTIAL | Baseline quality checks; complete threat model, dependencies, IPC, TLS/SSH, privileges and independent security testing. |
| 24 | Dead code/semantic clones | PARTIAL | Existing audits; review current tree and remove only demonstrated dead code. |
| 25 | Modular architecture | PARTIAL | Existing Rust/React/TypeScript modules; complete complexity and duplication review. |
| 26 | Branding | NOT TESTED | Preserve existing assets; compare genuine candidate captures with approved references. |
| 27 | 59 native visual references | NOT TESTED | Existing current visual document reports 0/59 verified; require 30 Windows and 29 Linux controlled captures. |
| 28 | 24 languages | NOT TESTED | Locale completeness, proofreading and actual UI acceptance. |
| 29 | Installed distributions | PARTIAL | Baseline build succeeded; test install/upgrade/uninstall/rollback and user-data preservation for all formats. |
| 30 | Stable publication | NOT TESTED | v1.0.1 not published; exact-head and post-merge gates, 19 validated assets, checksum/provenance and published release verification required. |

## Baseline workflow evidence (not candidate evidence)

- Quality #5140: https://github.com/bren-wp/Ghost-FTP/actions/runs/47964650639
- Native build #4976: https://github.com/bren-wp/Ghost-FTP/actions/runs/47964650509
- Protocol E2E #4986: https://github.com/bren-wp/Ghost-FTP/actions/runs/47964650526
- Windows hardening #4171: https://github.com/bren-wp/Ghost-FTP/actions/runs/47964650584
- Release #4861: https://github.com/bren-wp/Ghost-FTP/actions/runs/47966041882

## Targeted migration correction

The frontend previously imported v2 (or v1 if v2 was absent) and removed both localStorage keys after native save. Distinct non-imported data could be lost; a changed source snapshot could also be deleted after the asynchronous IPC call. Retire only the selected source key if it still matches the snapshot. An empty string is invalid data rather than a missing record. Existing native initialization remains authoritative; no legacy data is automatically armed. This is not a cross-process atomic localStorage transaction, nor a complete native scheduler/service acceptance.

Candidate tests in `ghostftp-desktop/scripts/check-transfer-schedule.mjs`: distinct keys; changed source during save; empty malformed snapshot; existing migration, retry and deletion regressions. Execution pending.

All 24 development phases, 18 production criteria, 24 languages, 59 references and 19 assets remain required. Do not merge or publish until mandatory verification is complete. Historical visual evidence and published v1.0.0 remain unchanged.

## Scheduler native arming and lossless legacy validation

Baseline `c92a968812718a6ddbd2e2798e25586ffc306bdd`: Quality #5143 (48144272014), Protocol E2E #4989 (48144272001), Windows hardening #4174 (48144272320), native vault integration #155 (48144272008) and failure injection #154 (48144271870) succeeded. Quality #5142 had failed the screenshot provenance check; the intervening pinned-provenance correction resolved it. These are historical exact-head CI results, not evidence for the next candidate.

- FAIL (static reproduction): IPC accepted caller-controlled lastRunAt on arming, allowing stale or artificially future occurrence markers. Native arming now sets its own clock marker after asynchronous connection validation; elapsed or nonexistent one-shot times are rejected. Disarmed migration retains the historical marker. Regression tests exercise low/high markers, a future/elapsed one-shot and disarmed history.
- FAIL (static reproduction): migration silently normalized malformed object fields and removed the original. Validate the known legacy schema before import, reject unknown fields and preserve the original bytes on invalid data; retain a valid repeatCompleted preference while migrating disarmed. Regression coverage extended.
- Remaining: per-job scheduling is still serial and retry admission uses a shared retry mutex. No OS service, timezone persistence, authenticated ledger completion, or native UI end-to-end pass is claimed. New tests require candidate CI; real-device power-loss and authorized cloud acceptance remain pending.

## Bounded independent scheduler admissions

The next candidate replaces the global Retry/Cancel mutex with a weak-reference registry of transfer-scoped gates; same-ID operations remain mutually exclusive. Different transfer IDs can prepare independently. The durable ledger lock, native maintenance gate and recovery authorization checks are unchanged.

The in-process scheduler polls a bounded set of up to eight asynchronous admissions, excludes already in-flight and unresolved claims, and keeps polling even while another job waits for network I/O. The transfer worker concurrency limit remains separate (existing 1–32 setting). Added deterministic native tests for same-ID exclusion, unrelated-ID availability, gate collection and due-job selection; extended the security source contract to cover the replacement guards. Exact-head test execution pending. The bound of eight admissions is an engineering choice, not a measured optimum. Shared session/ledger/vault operations can still serialize. This is not a standalone OS service, end-to-end scheduler proof, or benchmark.

## Required durable Retry/Repeat admission

Baseline `f3514c48f84358582ff544b7921cbbdf39c9ce24`: Quality #5146 (48148371179), Native Build #4982 (48148371120), Protocol E2E #4992 (48148371249), Windows Hardening #4177 (48148371254), native vault integration #158 (48148371230), and failure injection #157 (48148371276) passed. Quality #5145 failed Rust formatting; the subsequent formatting-only commit resolved the failure. Rust workspace tests and frontend production build passed on the baseline.

Static finding: the terminal-to-Queued transition mutated the live transfer before a best-effort SQLite write; serialization or database failure could still report successful admission. The revised transition builds a new snapshot, requires the existing recovery descriptor for durable managers, commits the envelope before publishing the new in-memory status, and propagates errors to the existing Retry/Repeat caller before queue insertion and worker registration. The ledger transition lock remains held throughout. Test-only SQLite trigger rejects inserts/upserts, preserving the previous row; regression tests check both retry and repeat failure, successful recovery of the database write, and missing descriptor. Exact-head tests pending.

Limitations: earlier recovery authorization consumption remains fail-closed, so an authorization consumed before a failed SQLite reset is not automatically restored. Progress and other terminal snapshots remain best-effort; complete authenticated ledger reconciliation and physical crash/power-loss testing are not claimed.

## Required durable initial transfer admission

Initial Upload/Download also previously published a live transfer after a best-effort snapshot write. Both production paths now use the same strict initial-admission method: check for an existing ID, persist the envelope, then publish descriptor and row. On failure no new live row, queue entry or worker is registered. Hold the per-transfer Retry/Cancel gate through worker registration so Cancel cannot interleave with initial preparation after publication. The test-only former insert path remains available to fixture code. Added fault-injection coverage for a failed initial write, successful subsequent write, and duplicate ID rejection. Existing independent recovery enrollment may already have committed evidence before this admission; it is deliberately not deleted on a subsequent failure. This does not claim atomicity across the vault, SQLite and external filesystems. Candidate CI pending.

## Terminal state write failure and in-process reconciliation

Baseline `46ca710f5258b8e030bb19a6061050fc62982cce`: Quality #5148 (48152227722) passed including Rust formatting, workspace tests and native frontend production build. Protocol E2E #4994 and both vault candidate workflows also passed. Native build and Windows hardening were still running at the initial check.

Previous terminal transitions ignored database write failure and could emit Done with no confirmed durable status. The new path requires SQLite persistence, and successful completion also requires retirement of any existing recovery authorization. On failure it retains the actual terminal result in a process-local pending map, presents an actionable status/error instead of a successful Done, and blocks retry/repeat, history collection and update maintenance for unresolved results. Cancellation still signals the worker and cleans up the queue; an unresolved cancellation write returns an error. A separate native reconciliation loop retries the local status write every ten seconds and emits the repaired row; it does not replay the network operation. Added fault-injection regression covering success, failure and cancellation and eventual reconciliation. Exact-head tests pending.

Limitations: the pending map does not survive sudden process/power loss. If both independent authorization retirement and SQLite persistence fail before process exit, the old recovery evidence may remain. No guarantee of cross-store atomicity, zero data loss or crash-safe reconciliation is claimed. The ten-second interval is a conservative unbenchmarked engineering choice. Existing best-effort progress snapshots and cross-process recovery still require further audit.

## Terminal event ordering and progress checkpoint correction

Same-transfer finalization now holds the Retry/Cancel gate through event emission and old worker removal. Reconciliation acquires the same gate before taking the ledger lock. This prevents a repaired status from overtaking the first error event and an old finalizer from removing a newly registered worker after Retry. Different transfer IDs retain separate gates.

Best-effort progress checkpoints now advance their throttle timestamp only after SQLite acknowledges the write. Previously an unsuccessful write advanced the marker and suppressed a subsequent checkpoint. The static security contract now checks the terminal reconciliation methods, admission gate and fault-injection regression names. Exact-head tests pending; this does not add durable cross-restart pending results or OS service support.

## Failed progress checkpoint backoff

Separate successful-checkpoint and failed-attempt timestamps ensure an unavailable/full disk is not hammered on every progress chunk. Failed writes preserve the last committed marker, and non-forced progress writes remain limited to the existing one-second interval. Forced lifecycle checkpoints bypass that interval. Added a SQLite failure-injection regression verifying the previous payload and committed timestamp survive failure, and a successful forced checkpoint clears the failure marker. This is a bounded retry policy, not measured performance acceptance.

## Persistent terminal intent journal (v11 schema)

Baseline `addba85ccd45c803c0af4c6cf8df2de7ec18893a`: Quality #5152 (48155385074) passed Rust workspace tests, formatting, security audit and frontend build; Protocol E2E #4998, Windows Hardening #4183, both native vault workflows passed. Native build #4988 was still running at initial check.

Append a forward-only migration preserving existing tables. Before retiring a live Done authorization, insert the exact terminal envelope into a separate SQLite journal, refusing conflicting payloads. Persist the final ledger row and delete its matching journal record in one transaction. If that commit fails, both the previous ledger and intent survive. Startup quarantines unresolved IDs rather than trusting a mutable journal as authority to revoke credentials, report success, or retry network work. Retain the prior row and intent verbatim; block retry, recovery attachment, history pruning and update maintenance. Existing live-process reconciliation can retry the exact transaction. Added fault-injection regression that drops and reopens the database, confirms user settings and previous ledger are preserved, and checks restart isolation.

Limitations: both journal and ledger share the same database, so complete disk/database failure before intent commit can still lose the in-memory result. Startup quarantine does not automatically resolve previous-process intents; authenticated generation binding and explicit review/resolution workflow remain required. Schema v11 intentionally rejects downgrade to older builds that only support v10; installed upgrade/rollback acceptance remains pending. No power-loss, full anti-rollback or external filesystem atomicity claim. Exact-head tests pending.

The follow-up database guard makes ordinary ledger upserts refuse a journaled ID, protects direct deletion in an immediate transaction, and requires the original row for journal begin/commit. Added a database regression for conflicting intents, stale writes, deletion/pruning, rollback on injected failure, and exact commit. No untrusted intent is promoted on restart.

### Transfer startup fail-closed admission
Inspect all persisted ledger rows before normalizing or pruning. Unreadable/unsupported rows, a failed ledger read or failed normalization/collection stop new transfer and scheduler admission, retry attachment and update maintenance for this manager lifetime. Preserve invalid records, never interpret missing history as an empty healthy queue. Regression extends unreadable/future schema coverage and injects failed startup normalization, verifies original SQLite rows and blocked admission, then a healthy reopen. This is a conservative availability tradeoff, not authenticated terminal replay or an independent OS service.

### Real protocol stress extension
Extended existing authenticated loopback network roundtrips from 1/4/8 to 1/4/8/16/32 independent workers, with full SHA-256 and length checks on Linux FTP/FTPS/SFTP and Windows FTP. Increased only disposable fixture capacity; no security policy bypass. Real full-queue 32-job test, actual 10,000-file transfer, >4 GiB opt-in, physical disk/network interruption and native service remain unverified.

### Durable Pause/Resume control
Per-transfer lifecycle gate serializes pause and resume with cancel, retry and finalization. A shared native transition commits the exact ledger snapshot before updating the row and pause gate; queued membership is held stable. Late worker progress/dispatch no longer overwrites a committed Paused status. Fault injection asserts both rejected pause and rejected resume preserve previous durable bytes and gate state, then verifies successful retry. Pause is still a chunk-boundary request, not proof every socket has already parked; full queue pause and native service persistence remain open.

### Full local upload recovery identity
The authenticated immutable upload descriptor now carries a full SHA-256 of every source byte (128 KiB streaming buffer), captured before enrollment with regular-file/length/metadata checks. Recovery checks the digest before consuming the one-use vault admission and again before worker dispatch; a legacy upload without that digest cannot authorize cross-process retry. Live transfer fallback still possible when vault enrollment is unavailable. Test detects same-length same-mtime changes outside sampled windows and confirms digest inclusion in the signed authorization payload. Extra source I/O is intentional; throughput impact unmeasured. This is not remote hash attestation, a proof against concurrent mutation after verification, or automatic resumed byte-offset recovery. Fixed the old release-governance matrix assertion to require the expanded 1/4/8/16/32 case in both actual test functions; applied exact CI rustfmt patch.

### Native engine lifetime ownership
Production startup acquires an exclusive cross-process OS file lock in the canonical data directory **before** staged restore or ledger initialization; the TransferManager retains it for its lifetime. Uses the existing private, non-following recovery lock implementation with a separate filename, so short vault/recovery transactions still work under the long-lived owner. Tests cover two owner handles, separate recovery transaction and actual child process kill/reacquisition on Windows and Linux. This is a prerequisite for handing ownership to a dedicated native service, not an installed service or IPC handoff implementation. Older binaries and other nonparticipating writers are outside this lock contract.
