# Offline recovery witness (candidate)

Run on an independently administered computer, with its own persistent storage and backups. No network service is required. The application writes `consistency-proof-v1.json` in the new pre-update generation directory for indexed transitions after the first generation.

1. Independently authenticate the installation scope, count and root (for example via a verified in-person inspection of the original committed state). Do not bootstrap trust from an unverified proof.
2. Run `python3 witness.py --db /trusted/storage/witness.db provision --scope SCOPE --count COUNT --root ROOT`. Provisioning refuses an existing file.
3. Transfer each subsequent proof through an authenticated, operator-controlled channel. Run `python3 witness.py --db /trusted/storage/witness.db advance consistency-proof-v1.json`. Submit proofs in order, and only for a locally committed generation.
4. Use `python3 witness.py --db /trusted/storage/witness.db status` to inspect the independent anchor.

The proof authenticates consistency relative to a pinned root, not the submitter. The operator must authorize submissions, protect the witness DB from rollback and verify independently that the local head agrees with the witness before an installation. The app does not yet contact or enforce this witness; there is no remote API, automatic enrollment, trusted-root export UI, or automatic rollback. This tool is not an end-to-end anti-rollback guarantee.

The witness stores only scope, counters and digests, not credentials or backup contents. Strict advancement and SQLite transactions preserve the previous anchor on rejected proofs. Do not copy the witness DB into the application's recovery directory. Backing up both on the same rollback domain defeats independence. Tests: `python3 -m unittest discover -s tools/recovery-witness -p 'test_*.py'`.

The witness also rejects a stale anchor when a newer receipt remains in the same database, including across decimal counter boundaries. This check is schema-compatible and uses a receipt scan without loading history into application memory. It does not detect coordinated rollback of the entire witness database, authenticate historical receipts, or replace independently protected witness storage.

## Optional signed status receipts (candidate)

Requires Python 3 and a trusted OpenSSL 3 executable on PATH. The independently administered witness operator generates and protects a dedicated Ed25519 private key; never put the private key in the application, repository, recovery archive or release signing infrastructure. Example for a protected POSIX directory (use equivalent restricted ACLs on Windows):

```sh
umask 077
openssl genpkey -algorithm ED25519 -out witness-private.pem
openssl pkey -in witness-private.pem -pubout -outform DER -out witness-public.der
openssl dgst -sha256 witness-public.der
```

Authenticate the public-key SHA-256 fingerprint independently and retain it in verifier-controlled storage. Never accept a key or fingerprint merely because a receipt claims it. Generate a fresh 32-byte random challenge for each check (for example `openssl rand -hex 32`) on the verifier, store it as an outstanding one-use challenge, and send it to the witness operator. Issue a signed snapshot:

```sh
python3 signed_receipt.py issue --db /trusted/storage/witness.db --private-key witness-private.pem --challenge CHALLENGE > receipt.json
python3 signed_receipt.py verify receipt.json --public-key witness-public.der --pin PIN --challenge CHALLENGE --scope SCOPE --count COUNT --root ROOT
```

The expected scope, count and root must come from the independently evaluated local state, not the receipt. Consume the challenge after verification and never reuse it. This CLI validates a supplied pin and challenge, but does not store them or enforce one-use semantics itself. The signed payload is the domain bytes `ghostftp:recovery-witness:status-receipt:v1\0` followed by ASCII scope, canonical decimal unsigned count, root, challenge and SHA-256 of canonical 44-byte DER SubjectPublicKeyInfo, separated by NUL bytes. Ed25519 signature is 64 bytes encoded as lowercase hex. This is a signed snapshot, not an authenticated advancement request or proof of the current witness state after the snapshot was read.

Keep the private key under independently managed access controls. The tool does not implement a key vault, automated enrollment, key rotation/revocation, persistent pinning, network service or native installer enforcement. The existing operator-approved advance flow and database schema are unchanged. Do not treat successful verification alone as permission to install an update.

## Persistent offline verifier (candidate)

Use a separate verifier database in a verifier-controlled, restricted directory.
Provision explicitly using independently authenticated scope and fingerprint;
this refuses replacement of an existing database. It is not an OS vault.

```sh
python3 persistent_verifier.py --db verifier.db provision --scope SCOPE --pin PIN
python3 persistent_verifier.py --db verifier.db begin --count COUNT --root ROOT --ttl 300
# Submit the returned challenge through the existing offline signed receipt flow.
python3 persistent_verifier.py --db verifier.db consume --count COUNT --root ROOT receipt.json --public-key witness-public.der
```

The operator must independently re-evaluate the local count and root before
consumption. A single pending 256-bit challenge is stored across restarts,
bound to the enrolled scope, fingerprint and expected anchor. SQLite
serializes consumption, commits before success is reported, and clears an
observed expired challenge. A persisted clock high-water mark detects
backward clock movement relative to successful state transitions. An expired
pending challenge may be replaced; an unexpired one may not. The standalone
stateless receipt CLI remains available for diagnostics only.

This is an offline operator tool, not mutual authentication, native installer
admission, protected pinning, or an end-to-end anti-rollback guarantee.
Protect the database against modification and coordinated rollback. No key
rotation or revocation is provided; do not silently recreate missing state.

## Native receipt verification primitive

The Rust desktop library exposes `witness_receipt::verify_status_receipt` using the existing locked ring Ed25519 implementation. It validates the same v1 domain, DER fingerprint and unsigned counter as the offline Python tool. The Rust regression suite includes a public RFC 8032 test-key vector signed using OpenSSL 3.5.5, malformed inputs and tampering. It is not yet wired to installer admission or persistent OS trust storage; callers must supply independently authenticated expectations and consume the challenge separately.
