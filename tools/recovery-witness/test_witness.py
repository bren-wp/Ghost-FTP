import hashlib
import sqlite3
import tempfile
import unittest
from pathlib import Path

import witness


class WitnessTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.db = Path(self.temp.name) / "witness.db"
        self.scope = "a" * 64
        self.leaves = [hashlib.sha256(bytes([i])).hexdigest() for i in range(1, 10)]

    def root(self, leaves):
        if len(leaves) == 1:
            return leaves[0]
        split = 1 << ((len(leaves) - 1).bit_length() - 1)
        return witness.pair(self.scope, self.root(leaves[:split]), self.root(leaves[split:]))

    def proof(self, m, n):
        nodes = []

        def collect(old, leaves):
            if old == len(leaves):
                nodes.append(self.root(leaves))
                return
            split = 1 << ((len(leaves) - 1).bit_length() - 1)
            if old <= split:
                collect(old, leaves[:split])
                nodes.append(self.root(leaves[split:]))
            else:
                nodes.append(self.root(leaves[:split]))
                collect(old - split, leaves[split:])

        collect(m, self.leaves[:n])
        return dict(format=1, scope=self.scope, old_count=m, new_count=n,
                    old_root=self.root(self.leaves[:m]), new_root=self.root(self.leaves[:n]),
                    nodes=nodes)

    def test_all_prefixes(self):
        for n in range(1, 10):
            for m in range(1, n + 1):
                witness.verify(self.proof(m, n))

    def test_monotonic_persistence_and_replay(self):
        witness.provision(self.db, self.scope, 1, self.leaves[0])
        proof = self.proof(1, 3)
        witness.advance(self.db, proof)
        self.assertEqual(witness.status(self.db)["count"], 3)
        with self.assertRaises(ValueError):
            witness.advance(self.db, proof)
        with self.assertRaises(FileExistsError):
            witness.provision(self.db, self.scope, 1, self.leaves[0])
        witness.advance(self.db, self.proof(3, 9))
        self.assertEqual(witness.status(self.db)["root"], self.root(self.leaves))

    def test_tampering_and_missing_state(self):
        with self.assertRaises(Exception):
            witness.advance(self.db, self.proof(1, 3))
        self.assertFalse(self.db.exists())
        witness.provision(self.db, self.scope, 1, self.leaves[0])
        for key, value in [("scope", "b" * 64), ("old_root", "b" * 64),
                           ("new_root", "b" * 64), ("new_count", 0), ("format", True)]:
            proof = self.proof(1, 3)
            proof[key] = value
            with self.assertRaises(ValueError):
                witness.advance(self.db, proof)
        for nodes in [[], ["b" * 64], self.proof(1, 3)["nodes"] + ["a" * 64]]:
            proof = self.proof(1, 3)
            proof["nodes"] = nodes
            with self.assertRaises(ValueError):
                witness.advance(self.db, proof)
        self.assertEqual(witness.status(self.db)["count"], 1)

    def test_stale_anchor_status_across_decimal_boundary(self):
        self.leaves.extend(hashlib.sha256(bytes([i])).hexdigest() for i in range(10, 13))
        witness.provision(self.db, self.scope, 9, self.root(self.leaves[:9]))
        witness.advance(self.db, self.proof(9, 10))
        self.assertEqual(witness.status(self.db)["count"], 10)
        with sqlite3.connect(self.db) as conn:
            conn.execute("UPDATE anchor SET count=?, root=? WHERE id=1",
                         ("9", self.root(self.leaves[:9])))
        with self.assertRaisesRegex(ValueError, "stale witness anchor"):
            witness.status(self.db)

    def test_stale_anchor_rejects_new_branch_without_mutation(self):
        witness.provision(self.db, self.scope, 1, self.leaves[0])
        witness.advance(self.db, self.proof(1, 3))
        with sqlite3.connect(self.db) as conn:
            conn.execute("UPDATE anchor SET count=?, root=? WHERE id=1",
                         ("1", self.leaves[0]))
        before = self.db.read_bytes()
        with self.assertRaisesRegex(ValueError, "stale witness anchor"):
            witness.advance(self.db, self.proof(1, 4))
        self.assertEqual(self.db.read_bytes(), before)
        with sqlite3.connect(self.db) as conn:
            self.assertEqual(conn.execute("SELECT count FROM receipts ORDER BY count").fetchall(),
                             [("1",), ("3",)])

    def test_duplicate_json_and_size(self):
        path = Path(self.temp.name) / "proof.json"
        path.write_text('{"format":1,"format":1}', encoding="utf-8")
        with self.assertRaises(ValueError):
            witness.read_proof(path)
        path.write_bytes(b" " * (witness.LIMIT + 1))
        with self.assertRaises(ValueError):
            witness.read_proof(path)


if __name__ == "__main__":
    unittest.main()
