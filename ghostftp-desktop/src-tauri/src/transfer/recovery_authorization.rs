// Ghost FTP by Brendigo
//! Authenticates immutable retry inputs. The mutable ledger state and the
//! remote peer/source identity are not authenticated by this proof.
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use zeroize::Zeroizing;

const SERVICE: &str = "com.ghostftp.transfer-authorization.v1";
const ACCOUNT: &str = "retry-key";
const CATALOG_SERVICE: &str = "com.ghostftp.transfer-catalog.v3";
const WITNESS_SERVICE: &str = "com.ghostftp.transfer-catalog-witness.v1";
// Each shard fits even the Windows generic credential UTF-16 blob limit.
// Full shards fail closed for recovery without blocking live transfers.
const MAX_SHARD_ENTRIES: usize = 6;
const MAX_SHARD_BYTES: usize = 1200;
static KEY_INIT: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Authorization {
    nonce: [u8; 12],
    tag: [u8; 16],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    catalog: Option<u8>,
}

fn decode_key(encoded: String) -> Result<Zeroizing<[u8; 32]>> {
    let encoded = Zeroizing::new(encoded);
    let bytes = Zeroizing::new(
        STANDARD
            .decode(encoded.as_bytes())
            .context("Invalid transfer authorization key encoding")?,
    );
    let mut key = Zeroizing::new([0u8; 32]);
    anyhow::ensure!(
        bytes.len() == key.len(),
        "Invalid transfer authorization key"
    );
    key.copy_from_slice(&bytes);
    Ok(key)
}

fn load_key(create: bool) -> Result<Zeroizing<[u8; 32]>> {
    #[cfg(test)]
    anyhow::ensure!(
        crate::credentials::transfer_authorization_test_vault_configured(),
        "Test vault not configured"
    );
    let _guard = KEY_INIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(encoded) = crate::credentials::vault_get_strict(SERVICE, ACCOUNT)? {
        return decode_key(encoded);
    }
    anyhow::ensure!(create, "Transfer recovery authorization key is unavailable");
    let mut key = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.try_fill_bytes(&mut *key)?;
    let encoded = Zeroizing::new(STANDARD.encode(key.as_slice()));
    crate::credentials::vault_set(SERVICE, ACCOUNT, &encoded)?;
    let readback = crate::credentials::vault_get_strict(SERVICE, ACCOUNT)?
        .context("Transfer authorization key readback failed")?;
    let readback = decode_key(readback)?;
    anyhow::ensure!(
        *readback == *key,
        "Transfer authorization key changed during creation"
    );
    Ok(key)
}

fn seal(payload: &[u8], key: &[u8; 32]) -> Result<Authorization> {
    let mut nonce = [0u8; 12];
    rand::rngs::OsRng.try_fill_bytes(&mut nonce)?;
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("Invalid transfer authorization key"))?;
    let tag = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &[],
                aad: payload,
            },
        )
        .map_err(|_| anyhow::anyhow!("Transfer recovery authorization failed"))?;
    Ok(Authorization {
        nonce,
        tag: tag
            .try_into()
            .map_err(|_| anyhow::anyhow!("Invalid authorization tag"))?,
        catalog: None,
    })
}

fn verify_with_key(payload: &[u8], proof: &Authorization, key: &[u8; 32]) -> Result<()> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("Invalid transfer authorization key"))?;
    cipher
        .decrypt(
            Nonce::from_slice(&proof.nonce),
            Payload {
                msg: &proof.tag,
                aad: payload,
            },
        )
        .map_err(|_| anyhow::anyhow!("Transfer recovery authorization failed"))?;
    Ok(())
}

pub(super) fn seal_new(payload: &[u8]) -> Result<Authorization> {
    let key = load_key(true)?;
    let mut proof = seal(payload, &key)?;
    proof.catalog = Some(3);
    Ok(proof)
}

pub(super) fn verify(payload: &[u8], proof: &Authorization) -> Result<()> {
    let key = load_key(false)?;
    verify_with_key(payload, proof, &key)
}

/// A short-lived authentication context for a single journal operation.
/// Never cache a vault key globally or recreate a missing recovery key.
pub(super) struct JournalAuthenticator(Zeroizing<[u8; 32]>);

impl JournalAuthenticator {
    pub(super) fn load_existing() -> Result<Self> {
        Ok(Self(load_key(false)?))
    }

    pub(super) fn seal(&self, payload: &[u8]) -> Result<Authorization> {
        let mut proof = seal(payload, &self.0)?;
        proof.catalog = Some(3);
        Ok(proof)
    }

    pub(super) fn verify(&self, payload: &[u8], proof: &Authorization) -> Result<()> {
        verify_with_key(payload, proof, &self.0)
    }
}

// The vault, not SQLite, is the authority for one recovery admission.
// Scope to the data directory and bind the receipt to the exact proof.
// Never recreate a missing receipt during recovery.
fn admission_account(db: &crate::db::Db, id: &str) -> Result<String> {
    use sha2::{Digest, Sha256};

    let scope = db.recovery_scope()?;
    let bytes = serde_json::to_vec(&("ghostftp-transfer-admission-v1", scope, id))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

type Catalog = std::collections::BTreeMap<String, (String, bool)>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogEnvelope {
    generation: u64,
    predecessor: String,
    entries: Catalog,
    proof: Authorization,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogWitness {
    generation: u64,
    digest: String,
    proof: Authorization,
}

fn digest_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};

    format!("{:x}", Sha256::digest(bytes))
}

fn catalog_payload(
    shard: &str,
    generation: u64,
    predecessor: &str,
    entries: &Catalog,
) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "ghostftp-transfer-catalog-v3",
        shard,
        generation,
        predecessor,
        entries,
    ))?)
}

fn witness_payload(shard: &str, generation: u64, digest: &str) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "ghostftp-transfer-catalog-witness-v1",
        shard,
        generation,
        digest,
    ))?)
}

fn shard_account(db: &crate::db::Db, account: &str) -> Result<String> {
    Ok(format!("{}-{}", db.recovery_scope()?, &account[..2]))
}

fn proof_digest(proof: &Authorization) -> Result<String> {
    use sha2::{Digest, Sha256};

    anyhow::ensure!(
        proof.catalog == Some(3),
        "Legacy recovery proof is history-only"
    );
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(proof)?)))
}

// Read both records under the existing cross-process recovery lock.
// A partially committed transition is deliberately unavailable, never
// repaired by trusting or re-signing a previous catalog.
fn load_catalog_state(shard: &str) -> Result<(Catalog, u64, String)> {
    let raw = crate::credentials::vault_get_strict(CATALOG_SERVICE, shard)?;
    let witness = crate::credentials::vault_get_strict(WITNESS_SERVICE, shard)?;
    let (raw, witness) = match (raw, witness) {
        (None, None) => return Ok((Catalog::new(), 0, String::new())),
        (Some(raw), Some(witness)) => (raw, witness),
        _ => anyhow::bail!("Recovery catalog or generation witness is missing"),
    };
    anyhow::ensure!(
        raw.len() <= MAX_SHARD_BYTES && witness.len() <= MAX_SHARD_BYTES,
        "Invalid recovery catalog size"
    );
    let envelope: CatalogEnvelope = serde_json::from_str(&raw)?;
    let witness: CatalogWitness = serde_json::from_str(&witness)?;
    let key = load_key(false)?;
    verify_with_key(
        &catalog_payload(
            shard,
            envelope.generation,
            &envelope.predecessor,
            &envelope.entries,
        )?,
        &envelope.proof,
        &key,
    )?;
    verify_with_key(
        &witness_payload(shard, witness.generation, &witness.digest)?,
        &witness.proof,
        &key,
    )?;
    anyhow::ensure!(
        envelope.generation > 0
            && envelope.generation == witness.generation
            && digest_bytes(raw.as_bytes()) == witness.digest,
        "Recovery catalog generation does not match its witness"
    );
    anyhow::ensure!(
        (envelope.generation == 1 && envelope.predecessor.is_empty())
            || (envelope.generation > 1
                && envelope.predecessor.len() == 64
                && envelope.predecessor.bytes().all(|b| b.is_ascii_hexdigit())),
        "Invalid recovery catalog predecessor"
    );
    let catalog = envelope.entries;
    let prefix = shard.rsplit_once('-').context("Invalid catalog shard")?.1;
    anyhow::ensure!(
        catalog.len() <= MAX_SHARD_ENTRIES
            && catalog.iter().all(|(id, (digest, _))| {
                id.len() == 64
                    && id.starts_with(prefix)
                    && digest.len() == 64
                    && id
                        .bytes()
                        .chain(digest.bytes())
                        .all(|b| b.is_ascii_hexdigit())
            }),
        "Invalid recovery catalog entries"
    );
    Ok((catalog, witness.generation, witness.digest))
}

fn load_catalog(shard: &str) -> Result<Catalog> {
    Ok(load_catalog_state(shard)?.0)
}

fn write_verified(service: &str, shard: &str, value: &str) -> Result<()> {
    crate::credentials::vault_set(service, shard, value)?;
    let actual = crate::credentials::vault_get_strict(service, shard)?;
    anyhow::ensure!(
        actual.as_deref() == Some(value),
        "Recovery catalog transition readback failed"
    );
    Ok(())
}

fn write_catalog(shard: &str, catalog: &Catalog) -> Result<()> {
    let (_, generation, predecessor) = load_catalog_state(shard)?;
    let generation = generation
        .checked_add(1)
        .context("Recovery generation exhausted")?;
    let key = load_key(false)?;
    let proof = seal(
        &catalog_payload(shard, generation, &predecessor, catalog)?,
        &key,
    )?;
    let value = serde_json::to_string(&CatalogEnvelope {
        generation,
        predecessor,
        entries: catalog.clone(),
        proof,
    })?;
    anyhow::ensure!(
        catalog.len() <= MAX_SHARD_ENTRIES && value.len() <= MAX_SHARD_BYTES,
        "Recovery catalog shard is full"
    );
    let digest = digest_bytes(value.as_bytes());
    let witness = serde_json::to_string(&CatalogWitness {
        generation,
        proof: seal(&witness_payload(shard, generation, &digest)?, &key)?,
        digest,
    })?;
    // Advance the witness first. If interrupted before publishing the new
    // catalog, the old generation is no longer executable. Never roll back
    // the witness in an error handler.
    write_verified(WITNESS_SERVICE, shard, &witness)?;
    write_verified(CATALOG_SERVICE, shard, &value)?;
    load_catalog_state(shard)?;
    Ok(())
}

// Only consumed entries can be collected solely because their SQLite row
// is absent. A missing row is not evidence that a ready transfer has ended.
// The caller holds the shared recovery lock. Read failures abort collection.
fn collect_consumed_orphans(db: &crate::db::Db, catalog: &mut Catalog) -> Result<()> {
    let present = db
        .transfer_ledger_list()?
        .into_iter()
        .map(|(id, _, _)| admission_account(db, &id))
        .collect::<Result<std::collections::HashSet<_>>>()?;
    catalog.retain(|account, (_, consumed)| !*consumed || present.contains(account));
    Ok(())
}

// The first SQLite snapshot must exist before publishing the authorization.
// The shared cross-process lock covers both writes. A crash before publishing
// the vault entry leaves history, not an executable orphan authorization.
// Only fresh transfer creation calls this method; recovery never enrolls.
pub(super) fn enroll(
    db: &crate::db::Db,
    id: &str,
    payload: &[u8],
    proof: &Authorization,
    initial: &str,
) -> Result<()> {
    let _lock = db.recovery_lock()?;
    verify(payload, proof)?;
    let digest = proof_digest(proof)?;
    let account = admission_account(db, id)?;
    let shard = shard_account(db, &account)?;
    let mut catalog = load_catalog(&shard)?;
    anyhow::ensure!(!initial.is_empty(), "Initial recovery snapshot is required");
    if catalog.len() >= MAX_SHARD_ENTRIES {
        collect_consumed_orphans(db, &mut catalog)?;
    }
    anyhow::ensure!(
        !catalog.contains_key(&account) && catalog.len() < MAX_SHARD_ENTRIES,
        "Recovery admission already exists or catalog shard is full"
    );
    db.transfer_ledger_upsert(id, initial)?;
    catalog.insert(account, (digest, false));
    write_catalog(&shard, &catalog)
}

pub(super) fn check_admission(
    db: &crate::db::Db,
    id: &str,
    payload: &[u8],
    proof: &Authorization,
    consume: bool,
) -> Result<()> {
    let _lock = db.recovery_lock()?;
    verify(payload, proof)?;
    let digest = proof_digest(proof)?;
    let account = admission_account(db, id)?;
    let shard = shard_account(db, &account)?;
    let mut catalog = load_catalog(&shard)?;
    let entry = catalog
        .get_mut(&account)
        .context("Recovery admission is unavailable")?;
    anyhow::ensure!(
        entry.0 == digest && !entry.1,
        "Recovery admission is unavailable or already consumed; start a new transfer"
    );
    if consume {
        entry.1 = true;
        write_catalog(&shard, &catalog)?;
    }
    Ok(())
}

// SQLite status is not a trusted source of authorization state. Only the
// live completion path may remove a ready entry. History collection can
// remove a consumed entry; neither path recreates a missing entry.
fn remove_admission(
    db: &crate::db::Db,
    id: &str,
    payload: &[u8],
    proof: &Authorization,
    live_completion: bool,
) -> Result<()> {
    let _lock = db.recovery_lock()?;
    verify(payload, proof)?;
    let digest = proof_digest(proof)?;
    let account = admission_account(db, id)?;
    let shard = shard_account(db, &account)?;
    let mut catalog = load_catalog(&shard)?;
    let Some(entry) = catalog.get(&account) else {
        return Ok(());
    };
    anyhow::ensure!(
        entry.0 == digest && (entry.1 || live_completion),
        "Recovery admission is still active or does not match the transfer"
    );
    catalog.remove(&account);
    write_catalog(&shard, &catalog)
}

pub(super) fn retire_completed(
    db: &crate::db::Db,
    id: &str,
    payload: &[u8],
    proof: &Authorization,
) -> Result<()> {
    remove_admission(db, id, payload, proof, true)
}

pub(super) fn collect_retired(
    db: &crate::db::Db,
    id: &str,
    payload: &[u8],
    proof: &Authorization,
) -> Result<()> {
    remove_admission(db, id, payload, proof, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_rejects_modified_inputs_and_wrong_key() {
        let key = [42; 32];
        let proof = seal(b"transfer-a/source/destination/no-overwrite", &key).unwrap();
        assert!(
            verify_with_key(b"transfer-a/source/destination/no-overwrite", &proof, &key).is_ok()
        );
        assert!(
            verify_with_key(b"transfer-b/source/destination/no-overwrite", &proof, &key).is_err()
        );
        assert!(verify_with_key(b"transfer-a/source/destination/overwrite", &proof, &key).is_err());
        assert!(verify_with_key(
            b"transfer-a/source/destination/no-overwrite",
            &proof,
            &[43; 32]
        )
        .is_err());
    }

    #[test]
    fn independent_admission_rejects_replay_missing_receipt_and_other_db() {
        let root = std::env::temp_dir().join(format!(
            "ghostftp-transfer-admission-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("other")).unwrap();
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        let other = crate::db::Db::open(&root.join("other/ghostftp.db")).unwrap();
        let payload = b"immutable retry for transfer-a";
        let proof = seal_new(payload).unwrap();
        assert!(check_admission(&db, "a", payload, &proof, false).is_err());
        enroll(&db, "a", payload, &proof, "snapshot").unwrap();
        assert!(enroll(&db, "a", payload, &proof, "snapshot").is_err());
        assert!(check_admission(&other, "a", payload, &proof, false).is_err());
        assert!(check_admission(&db, "b", payload, &proof, false).is_err());
        assert!(check_admission(&db, "a", b"modified", &proof, false).is_err());
        check_admission(&db, "a", payload, &proof, false).unwrap();
        check_admission(&db, "a", payload, &proof, true).unwrap();
        drop(db);
        let reopened = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        assert!(check_admission(&reopened, "a", payload, &proof, true).is_err());
        assert!(enroll(&reopened, "a", payload, &proof, "snapshot").is_err());
        let account = admission_account(&reopened, "a").unwrap();
        let shard = shard_account(&reopened, &account).unwrap();
        crate::credentials::vault_delete_strict(CATALOG_SERVICE, &shard).unwrap();
        assert!(check_admission(&reopened, "a", payload, &proof, true).is_err());
        assert!(
            crate::credentials::vault_get_strict(CATALOG_SERVICE, &shard)
                .unwrap()
                .is_none()
        );
        drop(reopened);
        drop(other);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cleanup_preserves_ready_and_foreign_receipts_and_denies_sqlite_replay() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-transfer-gc-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        let payload = b"immutable retry for transfer-a";
        let proof = seal_new(payload).unwrap();
        let other_proof = seal_new(payload).unwrap();
        enroll(&db, "a", payload, &proof, "snapshot").unwrap();
        enroll(&db, "other", payload, &other_proof, "snapshot").unwrap();

        // A forged terminal status in SQLite cannot retire a ready receipt.
        assert!(collect_retired(&db, "a", payload, &proof).is_err());
        assert!(retire_completed(&db, "a", payload, &other_proof).is_err());
        assert!(retire_completed(&db, "a", b"modified", &proof).is_err());
        check_admission(&db, "a", payload, &proof, false).unwrap();
        retire_completed(&db, "a", payload, &proof).unwrap();
        assert!(check_admission(&db, "a", payload, &proof, true).is_err());
        collect_retired(&db, "a", payload, &proof).unwrap();
        check_admission(&db, "other", payload, &other_proof, true).unwrap();
        collect_retired(&db, "other", payload, &other_proof).unwrap();
        assert!(check_admission(&db, "other", payload, &other_proof, true).is_err());

        drop(db);
        let reopened = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        assert!(check_admission(&reopened, "a", payload, &proof, true).is_err());
        assert!(check_admission(&reopened, "other", payload, &other_proof, true).is_err());
        drop(reopened);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn catalog_requires_initial_snapshot_and_preserves_other_shard_entries() {
        let root = std::env::temp_dir().join(format!("ghostftp-catalog-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        let payload = b"retry";
        let proof = seal_new(payload).unwrap();
        let account = admission_account(&db, "a").unwrap();
        let shard = shard_account(&db, &account).unwrap();
        let other_id = (0..4096)
            .map(|index| format!("other-{index}"))
            .find(|id| {
                admission_account(&db, id)
                    .unwrap()
                    .starts_with(&account[..2])
            })
            .unwrap();
        let other_proof = seal_new(payload).unwrap();
        assert!(enroll(&db, "a", payload, &proof, "").is_err());
        assert!(db.transfer_ledger_list().unwrap().is_empty());
        assert!(load_catalog(&shard).unwrap().is_empty());
        enroll(&db, "a", payload, &proof, "first snapshot").unwrap();
        assert!(enroll(&db, "a", payload, &proof, "replacement").is_err());
        assert!(db
            .transfer_ledger_list()
            .unwrap()
            .iter()
            .any(|(id, snapshot, _)| id == "a" && snapshot == "first snapshot"));
        enroll(&db, &other_id, payload, &other_proof, "second snapshot").unwrap();
        assert_eq!(db.transfer_ledger_list().unwrap().len(), 2);
        assert_eq!(load_catalog(&shard).unwrap().len(), 2);
        retire_completed(&db, "a", payload, &proof).unwrap();
        assert!(check_admission(&db, "a", payload, &proof, true).is_err());
        check_admission(&db, &other_id, payload, &other_proof, false).unwrap();
        assert_eq!(load_catalog(&shard).unwrap().len(), 1);
        let mut legacy = seal_new(payload).unwrap();
        legacy.catalog = None;
        assert!(check_admission(&db, &other_id, payload, &legacy, true).is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn catalog_authentication_rejects_tampered_state_and_shard_substitution() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-catalog-mac-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        let payload = b"retry";
        let proof = seal_new(payload).unwrap();
        enroll(&db, "a", payload, &proof, "snapshot").unwrap();
        check_admission(&db, "a", payload, &proof, true).unwrap();
        let account = admission_account(&db, "a").unwrap();
        let shard = shard_account(&db, &account).unwrap();
        let raw = crate::credentials::vault_get_strict(CATALOG_SERVICE, &shard)
            .unwrap()
            .unwrap();
        let mut envelope: CatalogEnvelope = serde_json::from_str(&raw).unwrap();
        envelope.entries.get_mut(&account).unwrap().1 = false;
        let tampered = serde_json::to_string(&envelope).unwrap();
        crate::credentials::vault_set(CATALOG_SERVICE, &shard, &tampered).unwrap();
        assert!(check_admission(&db, "a", payload, &proof, true).is_err());
        assert!(load_catalog(&shard).is_err());
        let other = format!("other-{}", &account[..2]);
        crate::credentials::vault_set(CATALOG_SERVICE, &other, &raw).unwrap();
        assert!(load_catalog(&other).is_err());
        crate::credentials::vault_set(CATALOG_SERVICE, &shard, &raw).unwrap();
        assert!(check_admission(&db, "a", payload, &proof, true).is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn witness_rejects_valid_catalog_rollback_and_interrupted_publication() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-catalog-witness-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        let payload = b"retry";
        let proof = seal_new(payload).unwrap();
        enroll(&db, "a", payload, &proof, "snapshot").unwrap();
        let account = admission_account(&db, "a").unwrap();
        let shard = shard_account(&db, &account).unwrap();
        let old_catalog = crate::credentials::vault_get_strict(CATALOG_SERVICE, &shard)
            .unwrap()
            .unwrap();
        let old_witness = crate::credentials::vault_get_strict(WITNESS_SERVICE, &shard)
            .unwrap()
            .unwrap();
        assert_eq!(load_catalog_state(&shard).unwrap().1, 1);
        check_admission(&db, "a", payload, &proof, true).unwrap();
        let current_catalog = crate::credentials::vault_get_strict(CATALOG_SERVICE, &shard)
            .unwrap()
            .unwrap();
        let current_witness = crate::credentials::vault_get_strict(WITNESS_SERVICE, &shard)
            .unwrap()
            .unwrap();
        assert_eq!(load_catalog_state(&shard).unwrap().1, 2);
        // Valid old catalog with current witness: also models interruption
        // after advancing the witness but before publication.
        crate::credentials::vault_set(CATALOG_SERVICE, &shard, &old_catalog).unwrap();
        assert!(check_admission(&db, "a", payload, &proof, true).is_err());
        assert!(enroll(&db, "a", payload, &proof, "snapshot").is_err());
        crate::credentials::vault_set(CATALOG_SERVICE, &shard, &current_catalog).unwrap();
        crate::credentials::vault_set(WITNESS_SERVICE, &shard, &old_witness).unwrap();
        assert!(load_catalog(&shard).is_err());
        crate::credentials::vault_delete_strict(WITNESS_SERVICE, &shard).unwrap();
        assert!(load_catalog(&shard).is_err());
        crate::credentials::vault_set(WITNESS_SERVICE, &shard, &current_witness).unwrap();
        assert!(check_admission(&db, "a", payload, &proof, true).is_err());
        drop(db);
        let reopened = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        assert!(check_admission(&reopened, "a", payload, &proof, true).is_err());
        drop(reopened);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reconciliation_collects_only_consumed_orphans_and_keeps_malformed_rows() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-catalog-gc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let db = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        let absent = admission_account(&db, "absent").unwrap();
        let ready = admission_account(&db, "ready").unwrap();
        let present = admission_account(&db, "present").unwrap();
        db.transfer_ledger_upsert("present", "unreadable").unwrap();
        let mut catalog = Catalog::from([
            (absent.clone(), ("a".repeat(64), true)),
            (ready.clone(), ("b".repeat(64), false)),
            (present.clone(), ("c".repeat(64), true)),
        ]);
        let _lock = db.recovery_lock().unwrap();
        collect_consumed_orphans(&db, &mut catalog).unwrap();
        assert!(!catalog.contains_key(&absent));
        assert!(catalog.contains_key(&ready));
        assert!(catalog.contains_key(&present));
        drop(_lock);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn vault_bound_proof_requires_original_key_and_never_recreates_on_verify() {
        let root =
            std::env::temp_dir().join(format!("ghostftp-transfer-auth-{}", uuid::Uuid::new_v4()));
        crate::credentials::configure_recovery_test_vault(root.clone(), None);
        let proof = seal_new(b"immutable retry").unwrap();
        assert!(verify(b"immutable retry", &proof).is_ok());
        crate::credentials::vault_delete_strict(SERVICE, ACCOUNT).unwrap();
        assert!(verify(b"immutable retry", &proof).is_err());
        assert!(crate::credentials::vault_get_strict(SERVICE, ACCOUNT)
            .unwrap()
            .is_none());
        let next = seal_new(b"immutable retry").unwrap();
        assert!(verify(b"immutable retry", &next).is_ok());
        assert!(verify(b"immutable retry", &proof).is_err());
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(root).unwrap();
    }
}
