from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch

import persistent_verifier as verifier
import signed_receipt as signed
import witness


class PersistentVerifierTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        directory = Path(temp.name)
        self.db = directory / "verifier.db"
        self.witness = directory / "witness.db"
        self.scope, self.root, self.count = "a" * 64, "b" * 64, 2**64 - 1
        witness.provision(self.witness, self.scope, self.count, self.root)
        self.key = directory / "private.pem"
        signed.openssl("genpkey", "-algorithm", "ED25519", "-out", self.key)
        self.public = signed.openssl("pkey", "-in", self.key, "-pubout", "-outform", "DER")
        self.pin = signed.key_id(self.public)
        verifier.provision(self.db, self.scope, self.pin)

    def issue(self, ttl=300):
        request = verifier.begin(self.db, self.count, self.root, ttl)
        return signed.issue(self.witness, self.key, request["challenge"])

    def consume(self, receipt, root=None):
        verifier.consume(self.db, receipt, self.public, self.count,
                         self.root if root is None else root)

    def test_persistent_replay_and_new_challenge(self):
        receipt = self.issue()
        self.consume(receipt)
        with self.assertRaises(ValueError):
            self.consume(receipt)
        second = self.issue()
        self.assertNotEqual(second["challenge"], receipt["challenge"])
        with self.assertRaises(ValueError):
            self.consume(receipt)
        self.consume(second)

    def test_tampering_does_not_consume(self):
        receipt = self.issue()
        with self.assertRaises(ValueError):
            self.consume(dict(receipt, signature="00" * 64))
        with self.assertRaises(ValueError):
            self.consume(receipt, root="c" * 64)
        with self.assertRaises(ValueError):
            verifier.begin(self.db, self.count, self.root)
        self.consume(receipt)

    def test_expiry_and_clock_rollback(self):
        with patch.object(verifier.time, "time", return_value=1000):
            receipt = self.issue(ttl=10)
        with patch.object(verifier.time, "time", return_value=999):
            with self.assertRaisesRegex(ValueError, "clock"):
                self.consume(receipt)
        with patch.object(verifier.time, "time", return_value=1010):
            with self.assertRaisesRegex(ValueError, "expired"):
                self.consume(receipt)
        with patch.object(verifier.time, "time", return_value=1009):
            with self.assertRaisesRegex(ValueError, "clock"):
                verifier.begin(self.db, self.count, self.root)
        with patch.object(verifier.time, "time", return_value=1011):
            with self.assertRaisesRegex(ValueError, "no outstanding"):
                self.consume(receipt)

    def test_missing_database_and_duplicate_enrollment(self):
        with self.assertRaises(FileExistsError):
            verifier.provision(self.db, self.scope, "c" * 64)
        missing = self.db.with_name("missing.db")
        with self.assertRaises(sqlite3.Error):
            verifier.begin(missing, self.count, self.root)
        self.assertFalse(missing.exists())

    def test_concurrent_consumption(self):
        receipt = self.issue()

        def attempt(_):
            try:
                self.consume(receipt)
                return True
            except ValueError:
                return False

        with ThreadPoolExecutor(max_workers=2) as pool:
            self.assertEqual(sorted(pool.map(attempt, range(2))), [False, True])


if __name__ == "__main__":
    unittest.main()
