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
const ADMISSION_SERVICE: &str = "com.ghostftp.transfer-admission.v1";
static KEY_INIT: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Authorization {
    nonce: [u8; 12],
    tag: [u8; 16],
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
    seal(payload, &key)
}

pub(super) fn verify(payload: &[u8], proof: &Authorization) -> Result<()> {
    let key = load_key(false)?;
    verify_with_key(payload, proof, &key)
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

fn receipt_value(proof: &Authorization, consumed: bool) -> Result<String> {
    let state = if consumed { "consumed" } else { "ready" };
    Ok(serde_json::to_string(&(state, proof))?)
}

fn write_receipt(account: &str, value: &str) -> Result<()> {
    crate::credentials::vault_set(ADMISSION_SERVICE, account, value)?;
    let actual = crate::credentials::vault_get_strict(ADMISSION_SERVICE, account)?;
    anyhow::ensure!(
        actual.as_deref() == Some(value),
        "Transfer recovery admission readback failed"
    );
    Ok(())
}

// Only called on newly created transfers. The existing OS-level recovery
// lock serializes this with admission in another process using the same DB.
pub(super) fn enroll(
    db: &crate::db::Db,
    id: &str,
    payload: &[u8],
    proof: &Authorization,
) -> Result<()> {
    let _lock = db.recovery_lock()?;
    verify(payload, proof)?;
    let account = admission_account(db, id)?;
    anyhow::ensure!(
        crate::credentials::vault_get_strict(ADMISSION_SERVICE, &account)?.is_none(),
        "Transfer recovery admission already exists"
    );
    write_receipt(&account, &receipt_value(proof, false)?)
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
    let account = admission_account(db, id)?;
    let expected = receipt_value(proof, false)?;
    let stored = crate::credentials::vault_get_strict(ADMISSION_SERVICE, &account)?;
    anyhow::ensure!(
        stored.as_deref() == Some(expected.as_str()),
        "Recovery admission is unavailable or already consumed; start a new transfer"
    );
    if consume {
        write_receipt(&account, &receipt_value(proof, true)?)?;
    }
    Ok(())
}

// Never use a mutable SQLite status to retire a ready authorization.
// Only the live completion path may do so. History collection can remove
// an already-consumed receipt, but must preserve a still-ready receipt.
fn remove_admission(
    db: &crate::db::Db,
    id: &str,
    payload: &[u8],
    proof: &Authorization,
    live_completion: bool,
) -> Result<()> {
    let _lock = db.recovery_lock()?;
    verify(payload, proof)?;
    let account = admission_account(db, id)?;
    let Some(stored) = crate::credentials::vault_get_strict(ADMISSION_SERVICE, &account)? else {
        return Ok(());
    };
    let consumed = receipt_value(proof, true)?;
    let ready = receipt_value(proof, false)?;
    anyhow::ensure!(
        stored == consumed || (live_completion && stored == ready),
        "Recovery admission is still active or does not match the transfer"
    );
    crate::credentials::vault_delete_strict(ADMISSION_SERVICE, &account)?;
    anyhow::ensure!(
        crate::credentials::vault_get_strict(ADMISSION_SERVICE, &account)?.is_none(),
        "Recovery admission removal could not be verified"
    );
    Ok(())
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
        enroll(&db, "a", payload, &proof).unwrap();
        assert!(enroll(&db, "a", payload, &proof).is_err());
        assert!(check_admission(&other, "a", payload, &proof, false).is_err());
        assert!(check_admission(&db, "b", payload, &proof, false).is_err());
        assert!(check_admission(&db, "a", b"modified", &proof, false).is_err());
        check_admission(&db, "a", payload, &proof, false).unwrap();
        check_admission(&db, "a", payload, &proof, true).unwrap();
        drop(db);
        let reopened = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        assert!(check_admission(&reopened, "a", payload, &proof, true).is_err());
        assert!(enroll(&reopened, "a", payload, &proof).is_err());
        let account = admission_account(&reopened, "a").unwrap();
        crate::credentials::vault_delete_strict(ADMISSION_SERVICE, &account).unwrap();
        assert!(check_admission(&reopened, "a", payload, &proof, true).is_err());
        assert!(
            crate::credentials::vault_get_strict(ADMISSION_SERVICE, &account)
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
        let root = std::env::temp_dir().join(format!(
            "ghostftp-transfer-gc-{}",
            uuid::Uuid::new_v4()
        ));
        crate::credentials::configure_recovery_test_vault(root.join("vault"), None);
        let db = crate::db::Db::open(&root.join("ghostftp.db")).unwrap();
        let payload = b"immutable retry for transfer-a";
        let proof = seal_new(payload).unwrap();
        let other_proof = seal_new(payload).unwrap();
        enroll(&db, "a", payload, &proof).unwrap();
        enroll(&db, "other", payload, &other_proof).unwrap();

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
