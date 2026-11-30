import json
from pathlib import Path
import tempfile
import unittest

import signed_receipt as signed
import witness


class SignedReceiptTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.directory = Path(temp.name)
        self.db = self.directory / "witness.db"
        self.scope, self.root, self.challenge = "a" * 64, "b" * 64, "c" * 64
        self.count = 2**64 - 1
        witness.provision(self.db, self.scope, self.count, self.root)
        self.private = self.directory / "private.pem"
        signed.openssl("genpkey", "-algorithm", "ED25519", "-out", self.private)
        self.public = signed.openssl("pkey", "-in", self.private, "-pubout", "-outform", "DER")
        self.pin = signed.key_id(self.public)
        self.receipt = signed.issue(self.db, self.private, self.challenge)

    def verify(self, receipt=None, **changes):
        arguments = dict(public_der=self.public, pinned_key_id=self.pin, challenge=self.challenge,
                         scope=self.scope, count=self.count, root=self.root)
        arguments.update(changes)
        return signed.verify(self.receipt if receipt is None else receipt, **arguments)

    def test_roundtrip_unsigned_counter_limit(self):
        self.assertEqual(self.verify(), self.receipt)

    def test_wrong_expected_state_and_pin(self):
        for field, value in [("challenge", "d" * 64), ("scope", "d" * 64),
                             ("root", "d" * 64), ("count", self.count - 1),
                             ("pinned_key_id", "d" * 64)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.verify(**{field: value})

    def test_signature_and_signed_field_tampering(self):
        receipt = dict(self.receipt, signature="00" * 64)
        with self.assertRaises(ValueError):
            self.verify(receipt)
        receipt = dict(self.receipt, challenge="d" * 64)
        with self.assertRaises(ValueError):
            self.verify(receipt, challenge="d" * 64)
        for value in [True, 2, "1"]:
            with self.assertRaises(ValueError):
                self.verify(dict(self.receipt, format=value))

    def test_substitute_key_and_missing_witness(self):
        other = self.directory / "other.pem"
        signed.openssl("genpkey", "-algorithm", "ED25519", "-out", other)
        public = signed.openssl("pkey", "-in", other, "-pubout", "-outform", "DER")
        forged = signed.issue(self.db, other, self.challenge)
        with self.assertRaises(ValueError):
            self.verify(forged, public_der=public)
        with self.assertRaises(witness.sqlite3.Error):
            signed.issue(self.directory / "missing.db", self.private, self.challenge)
        self.assertFalse((self.directory / "missing.db").exists())

    def test_bounded_strict_json(self):
        path = self.directory / "receipt.json"
        path.write_text(json.dumps(self.receipt), encoding="utf-8")
        self.assertEqual(self.verify(signed.read_receipt(path)), self.receipt)
        path.write_text('{"format":1,"format":1}', encoding="utf-8")
        with self.assertRaises(ValueError):
            signed.read_receipt(path)
        path.write_bytes(b" " * (signed.LIMIT + 1))
        with self.assertRaises(ValueError):
            signed.read_receipt(path)


if __name__ == "__main__":
    unittest.main()
