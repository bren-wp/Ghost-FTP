"""Offline Ed25519 witness status receipts; no automatic trust bootstrap."""
import argparse
import hashlib
import hmac
import json
from pathlib import Path
import subprocess
import tempfile

import witness

DOMAIN = b"ghostftp:recovery-witness:status-receipt:v1\0"
SPKI_PREFIX = bytes.fromhex("302a300506032b6570032100")
FIELDS = {"format", "scope", "count", "root", "challenge", "key_id", "signature"}
LIMIT = 4096


def require(condition, message):
    witness.require(condition, message)


def openssl(*args):
    try:
        result = subprocess.run(["openssl", *map(str, args)], capture_output=True,
                                check=True, timeout=60)
    except (subprocess.SubprocessError, OSError) as exc:
        raise ValueError("OpenSSL operation failed") from exc
    return result.stdout


def key_id(public_der):
    require(len(public_der) == 44 and public_der.startswith(SPKI_PREFIX),
            "expected canonical Ed25519 public key DER")
    return hashlib.sha256(public_der).hexdigest()


def payload(receipt):
    require(type(receipt) is dict and set(receipt) == FIELDS, "invalid receipt fields")
    require(type(receipt["format"]) is int and receipt["format"] == 1,
            "invalid receipt version")
    require(witness.counter(receipt["count"]), "invalid receipt count")
    for field in ("scope", "root", "challenge", "key_id"):
        require(witness.digest(receipt[field]), "invalid receipt digest")
    return DOMAIN + b"\0".join(str(receipt[field]).encode("ascii") for field in
                               ("scope", "count", "root", "challenge", "key_id"))


def issue(db, private_key, challenge):
    require(witness.digest(challenge), "invalid challenge")
    private_key = Path(private_key).resolve(strict=True)
    public_der = openssl("pkey", "-in", private_key, "-pubout", "-outform", "DER")
    receipt = dict(format=1, **witness.status(db), challenge=challenge,
                   key_id=key_id(public_der), signature="")
    with tempfile.TemporaryDirectory() as directory:
        message = Path(directory) / "message"
        message.write_bytes(payload(receipt))
        signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", private_key,
                            "-in", message)
    require(len(signature) == 64, "invalid Ed25519 signature length")
    receipt["signature"] = signature.hex()
    # Detect a changed signing key or unusable signature before returning it.
    verify(receipt, public_der, receipt["key_id"], challenge,
           receipt["scope"], receipt["count"], receipt["root"])
    return receipt


def verify(receipt, public_der, pinned_key_id, challenge, scope, count, root):
    message_bytes = payload(receipt)
    require(witness.digest(pinned_key_id) and witness.digest(challenge)
            and witness.digest(scope) and witness.counter(count) and witness.digest(root),
            "invalid expected receipt state")
    actual_id = key_id(public_der)
    require(hmac.compare_digest(actual_id, pinned_key_id)
            and hmac.compare_digest(actual_id, receipt["key_id"]), "witness key mismatch")
    require((receipt["challenge"], receipt["scope"], receipt["count"], receipt["root"])
            == (challenge, scope, count, root), "receipt does not match expected state")
    signature = receipt["signature"]
    require(isinstance(signature, str) and len(signature) == 128
            and all(c in "0123456789abcdef" for c in signature), "invalid signature encoding")
    with tempfile.TemporaryDirectory() as directory:
        message, key, sig = (Path(directory) / name for name in ("message", "key", "signature"))
        message.write_bytes(message_bytes)
        key.write_bytes(public_der)
        sig.write_bytes(bytes.fromhex(signature))
        openssl("pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER",
                "-inkey", key, "-in", message, "-sigfile", sig)
    return receipt


def bounded_read(path, limit):
    with open(path, "rb") as stream:
        data = stream.read(limit + 1)
    require(len(data) <= limit, "oversized receipt input")
    return data


def read_receipt(path):
    return json.loads(bounded_read(path, LIMIT), object_pairs_hook=witness.unique_object)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    sign = commands.add_parser("issue")
    sign.add_argument("--db", required=True, type=Path)
    sign.add_argument("--private-key", required=True, type=Path)
    sign.add_argument("--challenge", required=True)
    check = commands.add_parser("verify")
    check.add_argument("receipt", type=Path)
    check.add_argument("--public-key", required=True, type=Path)
    check.add_argument("--pin", required=True)
    check.add_argument("--challenge", required=True)
    check.add_argument("--scope", required=True)
    check.add_argument("--count", required=True, type=int)
    check.add_argument("--root", required=True)
    args = parser.parse_args()
    try:
        if args.action == "issue":
            print(json.dumps(issue(args.db, args.private_key, args.challenge), sort_keys=True))
        else:
            verify(read_receipt(args.receipt), bounded_read(args.public_key, 44),
                   args.pin, args.challenge, args.scope, args.count, args.root)
            print("Witness receipt verified")
    except (ValueError, OSError, witness.sqlite3.Error) as exc:
        parser.exit(1, f"Witness receipt refused: {exc}\n")


if __name__ == "__main__":
    main()
