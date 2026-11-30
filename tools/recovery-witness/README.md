# Offline recovery witness (candidate)

Run on an independently administered computer, with its own persistent storage and backups. No network service is required. The application writes `consistency-proof-v1.json` in the new pre-update generation directory for indexed transitions after the first generation.

1. Independently authenticate the installation scope, count and root (for example via a verified in-person inspection of the original committed state). Do not bootstrap trust from an unverified proof.
2. Run `python3 witness.py --db /trusted/storage/witness.db provision --scope SCOPE --count COUNT --root ROOT`. Provisioning refuses an existing file.
3. Transfer each subsequent proof through an authenticated, operator-controlled channel. Run `python3 witness.py --db /trusted/storage/witness.db advance consistency-proof-v1.json`. Submit proofs in order, and only for a locally committed generation.
4. Use `python3 witness.py --db /trusted/storage/witness.db status` to inspect the independent anchor.

The proof authenticates consistency relative to a pinned root, not the submitter. The operator must authorize submissions, protect the witness DB from rollback and verify independently that the local head agrees with the witness before an installation. The app does not yet contact or enforce this witness; there is no remote API, automatic enrollment, trusted-root export UI, or automatic rollback. This tool is not an end-to-end anti-rollback guarantee.

The witness stores only scope, counters and digests, not credentials or backup contents. Strict advancement and SQLite transactions preserve the previous anchor on rejected proofs. Do not copy the witness DB into the application's recovery directory. Backing up both on the same rollback domain defeats independence. Tests: `python3 -m unittest discover -s tools/recovery-witness -p 'test_*.py'`.

The witness also rejects a stale anchor when a newer receipt remains in the same database, including across decimal counter boundaries. This check is schema-compatible and uses a receipt scan without loading history into application memory. It does not detect coordinated rollback of the entire witness database, authenticate historical receipts, or replace independently protected witness storage.
