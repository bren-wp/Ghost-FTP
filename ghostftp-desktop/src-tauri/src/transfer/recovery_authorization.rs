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
