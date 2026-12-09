# Functional Option Matrix — initial targeted audit

Baseline: `722993682f7fadfe694adfb2f4a27e0eb453d578` (v0.99.95). Scope: session closure and reconnection. This is a partial inventory, not native acceptance. Static findings are distinct from execution evidence.

| Option | Frontend | IPC | Native implementation | Platform | Baseline | Candidate verification |
|---|---|---|---|---|---|---|
| Disconnect | connectionsStore.ts | disconnect | commands.rs → session/mod.rs | Windows/Linux | FAIL: duplicate IPC and success notification after rejection | check-session-disconnect.test.mjs; NOT RUN natively |
| Session health during disconnect | connectionsStore.ts / sessionHealthMonitoring.ts | checkSessionHealth | native session health command | Windows/Linux | FAIL: new probe may begin during teardown | check-session-disconnect.test.mjs; NOT RUN natively |
| Connect during disconnect | connectionsStore.ts | connect / connectEphemeral | commands.rs → session manager | Windows/Linux | PARTIAL: existing closing session can be focused instead of reopening | saved-profile regression test; ephemeral native test NOT RUN |
| File Manager, transfer queue, synchronization, editor, cloud, scheduler, settings, terminal and other controls | inventory pending | inventory pending | inventory pending | Windows/Linux | NOT RUN | full functional inventory and native E2E required |

The candidate preserves the existing local cleanup policy after IPC rejection, but does not claim that native closure succeeded. Native transport termination and OS-level behavior require independent integration evidence. No other functions are marked PASS.


## Expanded static inventory — candidate 31a92a6

The original v0.99.96 session-store regressions passed in Quality CI run [46747228971](https://github.com/bren-wp/Ghost-FTP/actions/runs/46747228971); protocol E2E run [46747228572](https://github.com/bren-wp/Ghost-FTP/actions/runs/46747228572) passed. This does not certify every UI operation. Native Windows/Linux acceptance of the following options remains NOT RUN unless specifically documented.

| Option | UI / store | IPC | Native route | Status / next test |
|---|---|---|---|---|
| List / refresh directory | FilePane / fileUiAdapter | listDirectory | commands::list_directory → fs.list_dir | NOT RUN: navigation, errors, 10k entries |
| Capability gating | FilePane / fileUiAdapter | capabilities | commands::capabilities → fs.capabilities | NOT RUN: per-protocol capability matrix |
| Rename | FilePane / fileUiAdapter | renamePath | commands::rename_path → fs.rename | FAIL baseline: relative paths could become absolute; sibling resolver and leaf validation added; native no-overwrite/case-only acceptance NOT RUN |
| Delete | FilePane / fileUiAdapter | deletePath | commands::delete_path → fs.delete | FAIL baseline: partial batch failure left stale rows and original retry selection; sequential fail-stop/count + refresh and session scope guard added; native symlink and multi-select acceptance NOT RUN |
| New directory | FilePane / fileUiAdapter | createDirectory | commands::create_directory → fs.create_dir | FAIL baseline: arbitrary path fragments accepted by UI; leaf validation added; native permission errors NOT RUN |
| Permissions | FilePane / fileUiAdapter | chmodPath / chmodPathRecursive | commands::chmod_path / chmod_path_recursive | FAIL baseline: partial octal input accepted and mode zero displayed as 644; strict parser and zero handling added; native protocol support NOT RUN |
| Checksum | fileUiAdapter | checksumPath | commands::checksum_path | NOT RUN: known SHA-256, unsupported provider |
| Upload | FileBrowser / DualPaneBrowser / transfersStore | startUpload | commands::start_upload → transfers.start_upload | PARTIAL: protocol roundtrip PASS; native picker and conflict flow NOT RUN |
| Download | FileBrowser / DualPaneBrowser / transfersStore | startDownload | commands::start_download → transfers.start_download | PARTIAL: protocol roundtrip PASS; native picker / destination errors NOT RUN |
| Default Downloads directory | FileBrowser | Tauri path downloadDir | OS path resolution | FAIL baseline: transient rejection cached permanently; retryable resolver added in work branch; tests NOT RUN |
| Pause | transfersStore | transferPause | commands::transfer_pause → transfers.pause | NOT RUN: pause boundary, protocol-specific resume |
| Resume | transfersStore | transferResume | commands::transfer_resume → transfers.resume | NOT RUN: byte integrity, reconnect |
| Cancel | transfersStore | cancelTransfer | commands::cancel_transfer → transfers.cancel | NOT RUN: cancellation cleanup |
| Retry | transfersStore | transferRetry | commands::transfer_retry → recovery profile / transfers | NOT RUN: stale credentials, reconnect |
| Scheduled retry | transferScheduleStore | transferRetry | commands::transfer_retry | FAIL baseline: old pending occurrence may disarm edited schedule; revision guard added in work branch; tests NOT RUN |
| External / built-in editor | fileUiAdapter / editorStore | startEdit / stopEdit | native editor commands (full lifecycle audit pending) | PARTIAL: frontend mapping confirmed; crash draft and remote conflict NOT RUN |
| Sync pair CRUD / run | syncStore | folderSyncList / Upsert / Remove / SetEnabled / SyncNow | foldersync command surface (full backend audit pending) | FAIL baseline: overlapping whole-list snapshots can restore stale pairs; serialized operations, queued refresh coalescing and startup subscription added; 5/5 isolated production-store regression tests PASS (local Node; source/test Git blob SHA matched); full native acceptance NOT RUN |
| View modes and sort | FileUiBridge / settingsStore | settings persistence (full route audit pending) | native DB settings (full route audit pending) | NOT RUN: persistence, narrow window, keyboard |
| Remaining UI, cloud, security, updater, terminal, accessibility, localization | inventory pending | inventory pending | inventory pending | NOT RUN |

Native acceptance, all 24 development phases, 24 localizations and 19 package types remain mandatory. No claims of complete functionality or production readiness are made.

## File Properties and destructive actions — v0.99.97 candidate

- Properties: capability-gated permissions/duplicate, immediate operation lock, error formatter, old checksum clearing; native acceptance NOT RUN.
- Multi-delete: stop at first failure or changed scope, count completed operations, refresh real contents and require fresh selection; four isolated tests added (NOT RUN).
- Recursive chmod backend requires separate native security audit, including symlink handling. No claim of full security acceptance.

## Native recursive permissions — confined Linux candidate

The previous local recursive path followed links and applied parent permissions before children. New Linux implementation opens every root component without symlinks, uses pinned child descriptors and openat2 with NO_XDEV/NO_SYMLINKS/BENEATH, rejects special nodes and multiply-linked files, and applies directory permissions postorder. On an unsafe entry, unavailable kernel primitive, or OS failure, recursion returns an error; prior successful changes are not rolled back. Concurrent external namespace changes and hard-link creation remain limitations; this is not transactional. Remote recursion is explicitly unavailable until equivalent guarantees exist; ordinary chmod remains supported by existing backends. Three native regression tests added; NOT RUN pending CI. Windows/Linux end-to-end UI acceptance remains NOT RUN.

## v0.99.98 — scheduler migration and Agent permissions

- FAIL baseline: failed v2 scheduler storage write could delete v1; legacy removal is conditional on successful persistence and cleanup failure no longer discards loaded data. Two regression tests added (NOT RUN).
- FAIL baseline: non-POSIX Agent chmod reported success without mutation; Linux now validates the mode and target, opens each component without following symlinks, rejects special nodes/hard links and applies permissions to the pinned inode. Unsupported platforms return an error. Two platform-specific native test cases added (NOT RUN). Concurrent external rename/link creation and older agents remain limitations. Remote recursive permissions remain unavailable; no fabricated success.

## Remote recursive permissions — native Agent candidate

New explicit wire operation, capability defaults false for older agents, both global and peer write grants required, shared Linux pinned-descriptor engine, no SSH shell fallback. Controller sends at most once and reports unknown/partial result on transport failure. Real encrypted Agent integration tests now exercise success, symlink rejection and read-only denial (NOT RUN). SFTP/FTP and non-Linux agents remain unsupported; partial changes and concurrent external namespace changes remain limitations.

## Native background retry scheduler — v0.99.98 candidate

New Rust scheduler uses SQLite compare-and-set records, native local calendar, durable occurrence claim before transfer retry, update admission gate and conditional outcome publication. No replay of an already claimed occurrence after restart. Supports failed/canceled transfer retries only; no OS service when desktop process is closed. Native calendar and CAS tests added (NOT RUN). Full real-protocol scheduled transfer acceptance remains pending.

- Unknown claimed outcome blocks subsequent automatic occurrences until explicit user action; stale UI polling cannot replace a newer persisted revision. Existing protocol E2E and full native regression acceptance must be repeated at the new HEAD.

- Candidate CI failure: old static UI contract referenced the retired frontend scheduler control and rustfmt rejected formatting. Updated contract to require native arm/disarm and eligibility guards, applied reported formatting, and added real on-disk SQLite reopen regression for durable claims (NOT RUN).

- Secure completed-transfer recurrence candidate: explicit Schedule & Replace, original overwrite permission and same live session identity required, refresh source size and clear old progress/delta, no reconnect for recurrence, refuse unfinished prior worker, stop recurrence on admission failure. Retry of failed/canceled transfers retains separate behavior. Real recurring protocol E2E NOT RUN; restart requires a new schedule with original transfer session, multi-job and OS service remain open.

- Repeat schedules persist the exact ephemeral connection ID, not only the editable saved profile ID. A changed/recreated session requires a fresh schedule, and no new session is created automatically for this repeat path.

## Persistent multi-job scheduler candidate

The existing native single-record format is read losslessly, then atomically upgraded to a bounded collection (128 jobs, one job per transfer). Independent job revision CAS preserves concurrent changes to other jobs; scheduler claims each job independently before dispatch. Transfer Center supports selecting, creating, and disarming jobs. Reserved schedule state excluded from generic settings reads. Added native legacy-on-disk migration, multi-job revision and duplicate-target regression plus frontend job lifecycle test (NOT RUN). OS service and safe cross-restart successful recurrence remain open.

## v0.99.99 candidate — startup recovery and official product links

- Static finding: failed scheduler initialization leaves `ready=false`, and the previous refresh loop returned without retrying. The candidate retries initialization through the existing timer, uses one in-flight request, preserves failed migration input, and reports one error per failure streak. Regression test added; exact-head CI and native acceptance pending.
- Remove the Help & About repository row and unused frontend release URL; native external-link allowlist explicitly rejects the repository root and releases page. Retain the branded manual update center, official help and required third-party notices. Internal signed-update artifact validation is unchanged.
- Full acceptance remains open: OS service, cross-restart successful recurrence, complete native UI action coverage, all supported protocol failure paths, credential-vault recovery and installed update safety.

- Interrupted admission recovery candidate: persisted claims are paused atomically before first dispatch in a new desktop process; original target and occurrence marker survive, unrelated jobs are unchanged. Existing claimed jobs reject edits while unresolved, and recovery is idempotent. Native reopen and frontend guard regressions added (NOT RUN). This is not authenticated cross-restart transfer resumption or an OS background service.

## v1.0.0 — scheduled retry session binding

Static finding: the automatic retry path previously called the manual reconnect command, which can resolve a mutable saved profile by ID alone. The candidate binds scheduled retries to the original live connection and rejects recovered or unbound jobs, without automatic reconnect. Both retry and repeat stop on failed admission; the occurrence marker and CAS revision remain durable. Existing unbound retry schedules require manual review and re-arming against a live transfer. Two Rust state regressions and the dispatch source contract were added/updated; exact-head CI and actual protocol scheduling acceptance pending. Authenticated cross-restart execution and native OS service remain open. Manual transfer retry is unchanged and separately requires authenticated recovery hardening.

## v1.0.0 — recovered transfer destination binding and history preservation

New retry descriptors carry a versioned SHA-256 configuration binding (profile ID, protocol, host, port, user, authentication kind, provider routing and jump settings). Check before reconnect and again against the actual session. Legacy descriptors without a binding remain in history but require a new explicit transfer; no silently redirected recovery. Unreadable/unsupported transfer rows are retained rather than deleted on startup and are excluded from execution. This is a configuration consistency check, NOT cryptographic ledger authentication, server pin continuity, file identity proof or authenticated cross-restart resume. Three targeted regression tests added; exact-head CI pending.

## v1.0.0 — vault-bound immutable retry authorization

New transfer descriptors are authenticated with AES-256-GCM (random nonce, empty plaintext, retry descriptor and transfer ID as associated data). The per-user key is read from the strict native vault and created only when authorizing new transfers; verification never creates/replaces it. Reconnect, attachment and retry admission verify the proof. Legacy rows remain readable, but cannot be granted authorization by replay. Locked/unavailable vault allows ordinary live transfers without durable authorization. This does not authenticate mutable ledger status/progress, prevent rollback of a valid descriptor, prove peer/source identity, or complete unattended cross-restart execution. Unit tests cover changed inputs, different key and missing-key behavior with isolated test vault. Native vault acceptance for this new path remains pending.

## v1.0.0 — independent one-shot recovery admission

New transfer authorization enrolls a proof-bound admission receipt in the strict native vault, scoped to the canonical DB directory and transfer ID. Verification requires the original receipt; a consumed or missing receipt fails closed. Under the existing cross-process recovery lock, the receipt is durably consumed and read back before retry mutates queue/worker state. A crash after consumption requires a new transfer; old SQLite snapshots cannot restore the receipt. Older proofs lacking receipts remain history-only for cross-restart execution. Same-process retries are unchanged. Tests cover missing/consumed receipt, cross-directory/ID substitution, modified input and reopening the database. This protects one recovery admission against SQLite replay, not all mutable ledger transitions, full anti-rollback against vault rollback, or remote/source identity. Receipt retention is intentionally conservative; bounded authenticated garbage collection and native vault acceptance are pending.

## v1.0.0 — conservative recovery admission retirement and garbage collection

Fresh skipped transfers do not enroll recovery receipts. Live successful completion attempts to retire the exact matching receipt before publishing the terminal SQLite snapshot; the strict vault verifies deletion. History pruning may remove only an authenticated consumed or already absent receipt, not a ready receipt inferred from mutable SQLite status. Signed rows beyond the retention budget survive startup; runtime pruning preserves evidence if vault cleanup or SQLite deletion fails. Regression coverage exercises ready/foreign/mutated receipt rejection and replay after successful retirement and reopening. The live completion-to-vault crash window, orphaned receipts from interrupted enrollment, independent enumerable catalog, authenticated state transition chain and native acceptance remain open. Same-process repeats still execute, but the retired original receipt is not re-enrolled, so later runs cannot automatically regain cross-restart recovery authorization.

## v1.0.0 — sharded native recovery authorization catalog

New retry proofs identify catalog version 1. The authoritative native vault stores bounded directory-scoped shards keyed by a digest of transfer identity, with proof digests and one-shot consumed state. Fresh enrollment persists the first signed SQLite snapshot under the recovery lock before publishing the catalog entry; interruption before publication leaves an unauthorized history row rather than a ready orphan. Consumption and collection update the same shard and preserve unrelated entries. A full/corrupt/unavailable shard fails closed for recovery; normal live transfers remain possible. Previous individual receipt proofs are retained as history-only; their native receipt cleanup is not yet migrated. This is not a complete transition chain: a rollback of the vault itself, deletion of SQLite rows after catalog publication, complete orphan reconciliation, completion-to-revocation crash windows and peer/source identity remain open. Native platform acceptance and new regression tests are pending.

## v1.0.0 — authenticated catalog envelope and conservative orphan reconciliation

Catalog v2 authenticates each entire shard (including consumed flags and shard identity) with AES-256-GCM using the existing strict native key. Modified flags, foreign shard substitution and malformed envelopes fail closed. The separate v2 vault namespace avoids overwriting v1 unsigned catalog evidence; v1 proofs are history-only and are not promoted to trusted v2 state. At capacity, fresh enrollment reconciles consumed entries against the complete SQLite ID set under the recovery lock; a malformed but present row remains evidence, and ready entries are never removed based solely on row absence. Regression tests cover tampered consumed flags, shard substitution and selective orphan collection. This does not prevent rollback of a complete valid authenticated vault envelope, resolve ready orphans, or authenticate all transfer transitions. Native platform acceptance and exact-head CI remain pending.

## v1.0.0 — generation-bound recovery catalog v3

Each shard now carries an authenticated generation and predecessor digest. A separate authenticated native vault credential witnesses its exact current serialized digest and generation. Writes advance the witness before publishing the catalog under the existing recovery lock; a mismatch or single missing record blocks recovery and enrollment, without restoring the previous witness. Tests cover valid old catalog replay, old witness replay, missing witness and interrupted publication. This is a separate record in the same OS vault, not an independently protected hardware monotonic counter: coordinated rollback/deletion of both records is outside the protection, and interrupted publication can strand the shard. v1/v2 proofs remain history-only, with their original vault evidence preserved. Complete transition history, repair protocol, peer/source identity and native acceptance remain open. The shard capacity is reduced to six to accommodate authenticated generation metadata within credential size limits.

## Search & Filters — v1.0.0 candidate

Static trace: `FleetSearch.tsx` → `searchStore.ts` → `ipc.ts` (`search_start`, `search_result`, `search_cancel`, `search_forget`) → Rust `search.rs`. Confirmed defects: stale asynchronous completions could overwrite a reopened panel, pending cancellation was ignored, reopening leaked old runs, listener rejection escaped the UI, and the native done event omits the authoritative hit list. Candidate introduces generation-scoped cleanup and authoritative result retrieval; seven production-store regression cases are wired into `check:ui`. Status: IMPLEMENTED — VERIFICATION PENDING. Native Windows/Linux search execution and protocol-specific acceptance NOT RUN. Other functional options remain subject to the existing matrix.

## SSH Terminal pane ownership — v1.0.0 candidate

Static trace: `Terminal.tsx` → `terminalsStore.ts` → `terminalRegistry.ts` (`disposePane`) → `ipc.closeTerminal` → native terminal command. A stale/foreign pane close could dispose another tab's native terminal or close the final surviving pane; foreign focus could corrupt subsequent split placement, stale tab activation could select a nonexistent tab, and non-finite drag ratios could invalidate split geometry. Candidate checks ownership and finite ratios before mutation. Seven regression cases execute the actual production store with a disposal spy, wired into `check:ui`. IMPLEMENTED — VERIFICATION PENDING. Native PTY lifecycle and visual acceptance remain NOT RUN. Search store regressions 7/7 PASS on baseline `360b8dcf525f15b5e0813c09fcc34e99afb44521`, Quality run 47948104566 (not native search acceptance).

## v1.0.1 — focused functional control acceptance

Baseline `b3d523c0e711344eebdd7c1d12693bfe6706fe97`: Quality #5155 passed, protocol E2E #5001 and vault/Windows hardening passed; native build #4991 was running at first check.

| Control | UI → IPC → native route | Static finding / correction | Windows native | Linux native |
|---|---|---|---|---|
| Cloud Test Connection | CloudStorageConnect → probeCloudStorage → commands::probe_cloud_storage → object listing / WebDAV connect | FAIL: duplicate same-render actions and late picker result; common synchronous lock, verified state invalidation, guarded close/back | NOT RUN | NOT RUN |
| Cloud Save Connection | CloudStorageConnect → connectionsStore.saveProfile → save_profile → protect_profile_secrets / ProfileStore::upsert | Same lock; save uses current verified ref, releases on rejection | NOT RUN | NOT RUN |
| GCS Browse | CloudStorageConnect → Tauri native dialog plugin | Picker now owns same action lock; cancel preserves prior input | NOT RUN | NOT RUN |
| Built-in Editor Save / Ctrl+S | BuiltinCodeEditor → editorWriteText → commands::editor_write_text → EditManager::write_text → watcher upload | FAIL: second local write could supersede unacknowledged save; synchronous lock held until acknowledgement, no Saved label on failed read | NOT RUN | NOT RUN |
| Built-in Editor Close | BuiltinCodeEditor → editorStore.stopEditing → stop_edit → EditManager::stop | Blocks close during local write; remote upload/discard semantics still require audit | NOT RUN | NOT RUN |

Extended existing CI source-contract checks. They do not prove native runtime behavior. Full controls inventory and real endpoint acceptance still open. No branding/layout redesign.

| Editor open / View Edit | fileUiAdapter → editorStore → start_edit → EditManager::start | Shared portable download filename validation rejects parent/device/ADS names before creating the workspace; native regression added | NOT RUN | NOT RUN |
| Agent editor upload acknowledgement | BuiltinCodeEditor / external watcher → EditManager upload_from → Agent WriteChunk / Stat | FAIL: empty save previously sent no write, accepted any Written count; now explicitly truncates empty destination, validates every acknowledgement and final source/destination length | NOT RUN | NOT RUN |

The Agent editor change checks lengths, not cryptographic source identity or atomic remote promotion. Other editor providers still require separate failure/conflict acceptance. Existing native tests extended; new CI pending.

## Per-control inventory and runtime evidence

CI now parses the production desktop and shared file-ui TS/TSX sources, emits JSX controls and event expressions, direct IPC call sites, literal keyboard listener locations, typed IPC wrappers and registered Rust handlers into the `GhostFTP-Functional-Control-Inventory` artifact. It rejects unregistered literal commands or unknown direct wrapper calls. Indirect handlers, store actions and dynamic behavior require trace review; the inventory deliberately defaults both native platform statuses to NOT_RUN. Same-file IPC candidates are not claimed as resolved per-control dataflow. The actual cloud wizard callbacks are additionally exercised with mocked delayed IPC and picker results (double click, cross-action exclusion, rejection, retry, stale verification and picker isolation); native endpoint/UI execution remains pending.

## Sync & Backup control isolation

| Control | UI → IPC → native route | Static finding / correction | Windows native | Linux native |
|---|---|---|---|---|
| Sync Plan / Re-plan / Execute | SyncDialog → syncPlan/syncExecute → commands::sync_execute → validate_manual_preview / execute_sync_plan → TransferManager | Close/Escape previously dismissed in-flight execution while destructive work continued; direction/strategy could change during request. Guard dismissal and plan inputs, invalidate plan on changes. Existing native plan revalidation remains mandatory. | NOT RUN | NOT RUN |
| On-demand Free up space | SyncSettings → virtualFsFreeUpSpace → virtualfs_free_up_space → virtual filesystem | Eviction used only render-state guard, could overlap a pair mutation; shares synchronous per-row mutation gate now. | NOT RUN (Windows feature builds) | N/A for native Windows-only on-demand provider |

Existing check-sync-ordering suite extended with source contracts; no claim of native mirror/eviction execution. The static inventory is bound to the exact checked-out Git HEAD.

## v1.0.1 — Site Manager, File Manager and Transfer Center increment

Baseline `75660ad8c368847e71cd7be3ee9e16fa1b6f8b8a`: #5160 frontend and inventory passed, native Rust job canceled by superseding commit; #5161 frontend and workspace tests passed at first observation (remaining checks running).

| Control | UI → IPC → native route | Correction | Windows native | Linux native |
|---|---|---|---|---|
| Export Sites | SiteManagerDialog → native save picker → exportProfiles → commands::export_profiles | Shared action gate prevents duplicate picker and overlap with site mutations | NOT RUN | NOT RUN |
| Site bandwidth Apply limit | SiteBandwidthLimit → transferProfileThrottle → commands::transfer_profile_throttle | Synchronous write guard; IPC rejection unlocks retry | NOT RUN | NOT RUN |
| Group rename / reorder | connectionsStore.saveProfiles/reorderProfiles → save_profile/reorder_profiles | Partial durable writes now trigger reload, preserve original rejection; missing re-home target rejected. Not an atomic multi-profile transaction. | NOT RUN | NOT RUN |
| Add file / folder transfer and Export History | TransferCenterDialog → native picker → enqueueUploads/exportHistory → start_upload/export_transfer_history | Common synchronous picker gate held through native operation; cancellation and errors release; existing session identity check retained | NOT RUN | NOT RUN |
| File permissions / duplicate | shared FilePane → fileUiAdapter → chmodPath/duplicate | Chmod hidden unless capabilities explicitly permit it; delayed duplicate failure cannot overwrite another directory's error | NOT RUN | NOT RUN |

Three actual connection-store failure/recovery regressions added to the existing test suite. No destructive history clearing, credential changes or layout redesign. Full runtime coverage remains open.

## SSH Terminal startup correlation

| Control | UI → IPC → native route | Correction | Windows native | Linux native |
|---|---|---|---|---|
| Open shell / split / Open terminal here | terminalRegistry.acquirePane → ipc.openTerminal → commands::open_terminal → PtyManager::open | Native prompt and exit can precede IPC resolution. Fresh UUID request correlation carried by data/exit events; an early exit must not be overwritten by Ready or dispatch the initial command. Exited pane clears its native terminal ID. | NOT RUN | NOT RUN |

Rust event serialization regression and frontend source contract added. This is not a real SSH timing test; native PTY closure and full keyboard/paste/resize acceptance remain open.

## Credential-free site organization

| Control | UI → IPC → native | Correction | Windows native | Linux native |
|---|---|---|---|---|
| Favorite, Bookmark, Add Tag, Assign Folder | SiteManagerDialog → updateSiteOrganization → update_site_organization → ProfileStore::update_organization | Narrow typed changes on latest mutex-protected metadata, no full stale profile replacement or credential vault mutation. Reject missing IDs and invalid labels; merge tags without duplicates. Publish in-memory snapshot after write. | NOT RUN | NOT RUN |

Native regression covers preserved host, port, last-used, key reference, tags, failed write and reopen. This is a single metadata write, not a full power-loss or cross-process transaction guarantee: existing profile-file promotion/backup rotation and vault+metadata saves still require independent acceptance.

Combined re-home and reorder now call one native `reorder_profiles` transaction over the latest metadata snapshot. Reject duplicate/stale IDs and a moved site absent from the requested order; preserve unrelated metadata and avoid credential operations. Native tests verify failure before promotion, identical previous on-disk bytes, and successful reopen. Frontend mocked IPC regression verifies rejection leaves group/order unchanged and subsequent retry commits both. Existing multi-profile full save and post-promotion recovery remain independent work.

Profile promotion ambiguity guard: if file promotion or subsequent backup rotation/durability steps fail after the promotion boundary, the same ProfileStore instance refuses stale reads and further writes. Regression injects a post-promotion failure, verifies both the new primary and old predecessor bytes survive, rejects stale read/delete, and reopens the primary. Conservative lockout requires restart and review; no automatic recovery of conflicting predecessor snapshots, multi-process writer lock, vault rollback, or power-loss certification is claimed.


## PR #383 — editor recovery and cross-platform evidence (2026-12-10)

Evidence baseline: `2c18e6812a04a4875a789c1f27579d549afaf1c1`. Linux [Rust workspace](https://github.com/bren-wp/Ghost-FTP/actions/runs/48428833809/job/148749723832) and [Product + compatibility tooling](https://github.com/bren-wp/Ghost-FTP/actions/runs/48428833809/job/148749724313); Windows [native + frontend checks](https://github.com/bren-wp/Ghost-FTP/actions/runs/48428833766/job/148749661042). Both platform builds passed ([Linux](https://github.com/bren-wp/Ghost-FTP/actions/runs/48428833756/job/148749674418), [Windows](https://github.com/bren-wp/Ghost-FTP/actions/runs/48428833756/job/148749673948)). These are previous-head execution results, NOT acceptance of the new editor candidate. A successful build or a source-contract check does not establish a native interactive UI workflow.

| Option / scope | UI / IPC / native route | Windows / Linux evidence at evidence baseline | Remaining acceptance |
|---|---|---|---|
| File Manager / Dual Pane / batch operations | FileBrowser, DualPaneBrowser, FilePane / fileUiAdapter / commands.rs | Frontend file-operation-paths, file-delete-batch, conflict-prompt checks executed; [Windows FTP](https://github.com/bren-wp/Ghost-FTP/actions/runs/48428833932/job/148749716136) and [Linux FTP/FTPS/SFTP](https://github.com/bren-wp/Ghost-FTP/actions/runs/48428833932/job/148749716863) roundtrip jobs passed | Native UI drag/drop, multi-selection, permission and partial failures across every provider NOT RUN |
| Remote editor | BuiltinCodeEditor / editorStore / start_edit, editor_write_text, stop_edit / editor.rs | Atomic local save, unsafe leaf refusal, equal-mtime content fingerprint and Agent chunk acknowledgement tests PASS on both; symlink test PASS on Linux | New durable workspace, conditional update, conflict and restart UI acceptance NOT RUN on candidate |
| Site Manager | SiteManagerDialog / profile commands / ProfileStore | site-duplicates and sites-layout frontend scripts executed on both platforms | Native credential editing, account switching, restart and permission failures NOT RUN |
| SSH Terminal | Terminal / terminal registry and store / terminal.rs | terminal-pane-ownership frontend tests; terminal_journal_rejects_conflicts_and_commits_atomically native test PASS on both | Interactive SSH PTY, disconnect/reconnect, permissions and native shortcuts NOT RUN |
| Agent / Bridge | AgentConsole, AgentBridge / bridgeStore / bridge.rs | agent_file_reply_rejects_corruption_oversize_and_false_byte_counts, bridge_connection_gate_bounds_slow_clients, revoke_all_access_clears_runtime_profiles_and_approval_policy PASS on both | Real encrypted peer lifecycle, interactive approval, remote editor bridge mutations NOT RUN for this candidate |
| Search / Duplicates / Disk Usage | FleetSearch, FindDuplicates, DiskUsage / searchStore / native scan and dedupe | search-lifecycle and disk-treemap frontend tests; dedupe::tests::duplicate_paths_excludes_keepers PASS on both | Native permission failures, cancellation, large trees, stale search result actions NOT RUN |
| Preview / Thumbnail | FilePane / previewSlots / native preview and thumbnail cache | preview-slots frontend tests; thumbnail_eviction_failure_rolls_back_insert_and_preserves_old_rows PASS on both | Native image decoding, unsupported files and provider error handling NOT RUN |
| Backup / Restore | Settings / backup commands / backup.rs | round_trips_export_import and corrupt_staged_database_never_removes_live_database PASS on both; locked-vault, rollback and symlink platform-specific tests in logs | Installed UI restore, real vault and power loss; editor recovery inclusion NOT RUN |
| Update engine | updaterStore / update commands / manual_update.rs | update_checkpoint_preserves_user_settings_and_durable_intent PASS on both | Installed package update, rollback and user-data preservation for all 19 artifacts NOT RUN |
| Settings | Settings / settingsStore / DB settings | settings_round_trip_and_bulk_import PASS on both; frontend settings-migration scripts executed | Every setting, OS restart and migration UI NOT RUN |
| Shortcuts / accessibility | KeyboardShortcutsDialog / shortcuts.ts, fileBrowserKeys.ts, terminalChords.ts | Frontend interaction and UI contract scripts executed | Native keyboard focus, screen reader, platform-specific shortcuts NOT RUN |

Editor candidate starts at [0a9534c](https://github.com/bren-wp/Ghost-FTP/commit/0a9534cbec8ff788ee594a76c846ae0d10b80a50). Static findings: watcher used unconditional remote replacement and retried on error; stop removed the entire workspace even with unacknowledged edits; closing the built-in editor could discard text never written to disk. Candidate stores workspaces under app-data/editor-recovery with descriptive manifest (not replay authorization); close retains all copies and writes the current text before stopping. Standard Azure uses the revision from the same object GET and PutMode::Update, with full content and revision readback. Unsupported backends explicitly retain a local-only copy rather than perform unsafe remote autosave. Conflicts or ambiguous acknowledgements stop automatic saves. Existing Agent Bridge upload_from is a separate mutation surface and remains open for audit. New tests exercise stale revision refusal and preserved local/remote contents using a real local file and in-memory object store; no real Azure service or native GUI acceptance claimed. Subsequent commits [0139627](https://github.com/bren-wp/Ghost-FTP/commit/013962710142fb88545371ff72cd421bd542e7a3) and [b12d9dd](https://github.com/bren-wp/Ghost-FTP/commit/b12d9dd70b762d7d7f6406370b3eaa68fde66bae) add a fixed native recovery-folder action under Settings > Advanced and a separate generation-ordered draft.txt outside the upload watcher. Built-in typing is locally checkpointed after 350 ms of inactivity, and Save/Close flush the latest draft. The ordering lock stays inside the disk worker even if the IPC future is canceled. Tests for stale draft generations, directory reopen and Unix redirect rejection are added but not yet verified by latest-head CI. A crash before the debounce/flush may still lose the newest keystrokes. Full in-app recovery catalog and conflict resolution, safe cleanup, encrypted recovery storage/backup inclusion, Windows directory durability and conditional remote saves for other protocols are open release blockers. All 24 development phases, 18 production criteria, 30 acceptance areas, 24 localizations, 59 visual references and 19 distribution assets remain mandatory. No stable release or full acceptance claimed.
