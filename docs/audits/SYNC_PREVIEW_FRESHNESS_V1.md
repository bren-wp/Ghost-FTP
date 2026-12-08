# Manual sync preview freshness — v1.0.0 candidate

## Source review and implementation

- Existing `sync.rs` supports one-way LocalToRemote / RemoteToLocal and source-only indexed folder sync; this is not three-way bidirectional synchronization.
- Manual sync previously accepted the renderer's operation list directly. It now re-plans using the live session and both strict inventories, verifies session binding, metadata fingerprint and the complete operation list, and dispatches the reconstructed plan.
- Mirror pending deletes are revalidated after all copies finish, including destination size, reported mtime and ETag, and continued absence from source. Excluded delete candidates remain excluded.
- UI invalidates mismatched preview context and blocks simultaneous plan/execute requests. A rejected execution requires re-planning.
- Metadata fingerprints are not content hashes, authenticated receipts, or atomic remote conditional mutations. A file can still change after the final check. No claim of race-free remote deletion or full bidirectional sync.
- Native Rust regression exercises real temporary filesystem trees, changed session, modified operation list, and changed destination metadata without deletion. IMPLEMENTED — VERIFICATION PENDING.
- Real vendor OAuth acceptance remains BLOCKED: no authorized disposable accounts supplied. Existing provider inventory and protocol CI are not certification of live cloud accounts.
