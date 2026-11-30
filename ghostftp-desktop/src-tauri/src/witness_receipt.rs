//! Native verification of the offline witness status-receipt v1 wire format.
//! Includes explicit OS-vault pin enrollment and verification; not update admission.
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"ghostftp:recovery-witness:status-receipt:v1\0";
const SPKI_PREFIX: &[u8] = b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00";
const MAX_RECEIPT_BYTES: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    format: u8,
    scope: String,
    count: u64,
    root: String,
    challenge: String,
    key_id: String,
    signature: String,
}

/// Independently authenticated expectations; never populate from the receipt.
pub struct ExpectedStatus<'a> {
    pub scope: &'a str,
    pub count: u64,
    pub root: &'a str,
    pub challenge: &'a str,
    pub pinned_key_id: &'a str,
}

fn digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(is_lower_hex)
}

fn is_lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn decode_signature(value: &str) -> Result<[u8; 64], &'static str> {
    if value.len() != 128 || !value.bytes().all(is_lower_hex) {
        return Err("invalid signature encoding");
    }
    let mut signature = [0; 64];
    for (index, byte) in signature.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)
            .map_err(|_| "invalid signature encoding")?;
    }
    Ok(signature)
}

/// Verify a signed snapshot against a pinned canonical DER public key.
/// Success does not consume a challenge, assert freshness, or permit installation.
pub fn verify_status_receipt(
    raw: &[u8],
    public_der: &[u8],
    expected: &ExpectedStatus<'_>,
) -> Result<(), &'static str> {
    if raw.len() > MAX_RECEIPT_BYTES {
        return Err("oversized receipt");
    }
    let receipt: Receipt = serde_json::from_slice(raw).map_err(|_| "invalid receipt JSON")?;
    if receipt.format != 1
        || receipt.count == 0
        || expected.count == 0
        || ![
            receipt.scope.as_str(),
            receipt.root.as_str(),
            receipt.challenge.as_str(),
            receipt.key_id.as_str(),
            expected.scope,
            expected.root,
            expected.challenge,
            expected.pinned_key_id,
        ]
        .into_iter()
        .all(digest)
    {
        return Err("invalid receipt fields");
    }
    if public_der.len() != 44 || !public_der.starts_with(SPKI_PREFIX) {
        return Err("invalid Ed25519 public key DER");
    }
    let key_id = format!("{:x}", Sha256::digest(public_der));
    if key_id != expected.pinned_key_id || key_id != receipt.key_id {
        return Err("witness key mismatch");
    }
    if receipt.scope != expected.scope
        || receipt.count != expected.count
        || receipt.root != expected.root
        || receipt.challenge != expected.challenge
    {
        return Err("receipt does not match expected state");
    }
    let signature = decode_signature(&receipt.signature)?;
    let mut payload = DOMAIN.to_vec();
    let count = receipt.count.to_string();
    payload.extend_from_slice(
        [
            receipt.scope.as_str(),
            count.as_str(),
            receipt.root.as_str(),
            receipt.challenge.as_str(),
            receipt.key_id.as_str(),
        ]
        .join("\0")
        .as_bytes(),
    );
    UnparsedPublicKey::new(&ED25519, &public_der[SPKI_PREFIX.len()..])
        .verify(&payload, &signature)
        .map_err(|_| "invalid witness signature")
}

const WITNESS_SERVICE: &str = "com.ghostftp.download-recovery.witness.v1";

/// The caller must independently obtain these expectations and explicitly
/// authorize the fingerprint out of band. This API is not exposed over IPC.
pub fn enroll_os_witness(
    db: &crate::db::Db,
    raw: &[u8],
    public_der: &[u8],
    expected: &ExpectedStatus<'_>,
) -> anyhow::Result<()> {
    let _lock = db.recovery_lock()?;
    let scope = db.recovery_scope()?;
    anyhow::ensure!(
        expected.scope == scope,
        "witness installation scope mismatch"
    );
    anyhow::ensure!(
        !db.witness_vault_initialized(false)?,
        "witness enrollment already attempted; recovery required"
    );
    anyhow::ensure!(
        crate::credentials::vault_get_strict(WITNESS_SERVICE, &scope)?.is_none(),
        "existing witness pin; recovery required"
    );
    verify_status_receipt(raw, public_der, expected).map_err(anyhow::Error::msg)?;
    // The marker is written first: a crash or failed vault write must never
    // silently reopen enrollment. Recovery/rotation require a separate policy.
    db.witness_vault_initialized(true)?;
    crate::credentials::vault_set(WITNESS_SERVICE, &scope, expected.pinned_key_id)?;
    let saved = crate::credentials::vault_get_strict(WITNESS_SERVICE, &scope)?;
    anyhow::ensure!(
        saved.as_deref() == Some(expected.pinned_key_id),
        "witness pin readback mismatch"
    );
    Ok(())
}

/// Verify against the persistent OS pin, never against a receipt-supplied pin.
/// Does not consume the challenge or authorize installation.
pub fn verify_enrolled_status(
    db: &crate::db::Db,
    raw: &[u8],
    public_der: &[u8],
    count: u64,
    root: &str,
    challenge: &str,
) -> anyhow::Result<()> {
    let _lock = db.recovery_lock()?;
    let scope = db.recovery_scope()?;
    anyhow::ensure!(
        db.witness_vault_initialized(false)?,
        "missing witness enrollment marker"
    );
    let pin = crate::credentials::vault_get_strict(WITNESS_SERVICE, &scope)?
        .ok_or_else(|| anyhow::anyhow!("missing enrolled witness pin"))?;
    verify_status_receipt(
        raw,
        public_der,
        &ExpectedStatus {
            scope: &scope,
            count,
            root,
            challenge,
            pinned_key_id: &pin,
        },
    )
    .map_err(anyhow::Error::msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // OpenSSL 3.5.5 vector with the public RFC 8032 test key (not a user key).
    const DER: &str = concat!(
        "302a300506032b6570032100",
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
    );
    const PIN: &str = "06e3fd8fda29bb60ab59557de61edb0aecdb231134be30e75b455f8e1b792fa9";
    const SIGNATURE: &str = concat!(
        "ee3c5bd57dcefe59699fbf889ba14da138b7e7858ad616de0909294d2c6de257a9",
        "575d065683d86259db360ada075aeb5311321d0a873aeb59a64b8b59cab200"
    );

    fn der() -> Vec<u8> {
        (0..DER.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&DER[index..index + 2], 16).unwrap())
            .collect()
    }

    fn receipt() -> serde_json::Value {
        json!({
            "format": 1,
            "scope": "a".repeat(64),
            "count": u64::MAX,
            "root": "b".repeat(64),
            "challenge": "c".repeat(64),
            "key_id": PIN,
            "signature": SIGNATURE,
        })
    }

    fn check(value: &[u8], key: &[u8]) -> Result<(), &'static str> {
        verify_status_receipt(
            value,
            key,
            &ExpectedStatus {
                scope: &"a".repeat(64),
                count: u64::MAX,
                root: &"b".repeat(64),
                challenge: &"c".repeat(64),
                pinned_key_id: PIN,
            },
        )
    }

    #[test]
    fn openssl_wire_compatible_unsigned_counter() {
        assert_eq!(
            check(&serde_json::to_vec(&receipt()).unwrap(), &der()),
            Ok(())
        );
    }

    #[test]
    fn rejects_tampered_signature_and_state() {
        for (field, value) in [
            ("signature", json!("00".repeat(64))),
            ("root", json!("d".repeat(64))),
            ("challenge", json!("d".repeat(64))),
            ("key_id", json!("d".repeat(64))),
            ("scope", json!("d".repeat(64))),
            ("count", json!(u64::MAX - 1)),
            ("format", json!(2)),
        ] {
            let mut item = receipt();
            item[field] = value;
            assert!(check(&serde_json::to_vec(&item).unwrap(), &der()).is_err());
        }
    }

    #[test]
    fn rejects_substituted_or_noncanonical_key() {
        let bytes = serde_json::to_vec(&receipt()).unwrap();
        let mut key = der();
        key[43] ^= 1;
        assert!(check(&bytes, &key).is_err());
        assert!(check(&bytes, &key[..43]).is_err());
    }

    #[test]
    fn rejects_duplicate_unknown_and_oversized_input() {
        let raw = serde_json::to_string(&receipt()).unwrap();
        let duplicate = format!("{{\"format\":1,{}", &raw[1..]);
        assert!(check(duplicate.as_bytes(), &der()).is_err());
        let mut item = receipt();
        item["extra"] = json!(true);
        assert!(check(&serde_json::to_vec(&item).unwrap(), &der()).is_err());
        assert!(check(&vec![b' '; MAX_RECEIPT_BYTES + 1], &der()).is_err());
    }

    #[test]
    fn persistent_pin_enrollment_and_missing_state_fail_closed() {
        use ring::signature::{Ed25519KeyPair, KeyPair};

        let dir =
            std::env::temp_dir().join(format!("ghostftp-witness-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::credentials::configure_recovery_test_vault(dir.join("vault"), None);
        let db_path = dir.join("ghostftp.db");
        let db = crate::db::Db::open(&db_path).unwrap();
        let scope = db.recovery_scope().unwrap();
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let mut der = SPKI_PREFIX.to_vec();
        der.extend_from_slice(key.public_key().as_ref());
        let pin = format!("{:x}", Sha256::digest(&der));
        let root = "b".repeat(64);
        let challenge = "c".repeat(64);
        let mut payload = DOMAIN.to_vec();
        payload.extend_from_slice(
            [scope.as_str(), "1", &root, &challenge, &pin]
                .join("\\0")
                .as_bytes(),
        );
        let signature = key
            .sign(&payload)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join("");
        let raw = serde_json::to_vec(&json!({
            "format": 1, "scope": scope, "count": 1, "root": root,
            "challenge": challenge, "key_id": pin, "signature": signature,
        }))
        .unwrap();
        let expected = ExpectedStatus {
            scope: &scope,
            count: 1,
            root: &root,
            challenge: &challenge,
            pinned_key_id: &pin,
        };
        assert!(verify_enrolled_status(&db, &raw, &der, 1, &root, &challenge).is_err());
        let mut substituted = der.clone();
        substituted[43] ^= 1;
        assert!(enroll_os_witness(&db, &raw, &substituted, &expected).is_err());
        assert!(!db.witness_vault_initialized(false).unwrap());
        enroll_os_witness(&db, &raw, &der, &expected).unwrap();
        assert!(enroll_os_witness(&db, &raw, &der, &expected).is_err());
        drop(db);
        let db = crate::db::Db::open(&db_path).unwrap();
        verify_enrolled_status(&db, &raw, &der, 1, &root, &challenge).unwrap();
        assert!(verify_enrolled_status(&db, &raw, &substituted, 1, &root, &challenge).is_err());
        assert!(verify_enrolled_status(&db, &raw, &der, 2, &root, &challenge).is_err());
        crate::credentials::vault_delete_strict(WITNESS_SERVICE, &scope).unwrap();
        assert!(verify_enrolled_status(&db, &raw, &der, 1, &root, &challenge).is_err());
        assert!(enroll_os_witness(&db, &raw, &der, &expected).is_err());
        drop(db);
        crate::credentials::clear_recovery_test_vault();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
