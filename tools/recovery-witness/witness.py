#!/usr/bin/env python3
"""Offline, independently administered Ghost FTP recovery witness.

Provision from a separately authenticated scope/count/root, never from an
untrusted proof. Keep the witness database on a different trust domain.
Only an authorized operator may submit proofs; a Merkle proof is not a
client signature. No network service or automatic trust bootstrap.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3

LIMIT = 16384
MAX_COUNT = (1 << 64) - 1
DOMAIN = b"ghostftp:update-recovery:merkle-node:v1\0"
FIELDS = {"format", "scope", "old_count", "old_root", "new_count", "new_root", "nodes"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def counter(value):
    return type(value) is int and 1 <= value <= MAX_COUNT


def pair(scope, left, right):
    return hashlib.sha256(DOMAIN + scope.encode("ascii") + b"\0"
                          + left.encode("ascii") + right.encode("ascii")).hexdigest()


def verify(proof):
    require(type(proof) is dict and set(proof) == FIELDS, "invalid proof fields")
    require(type(proof["format"]) is int and proof["format"] == 1, "invalid proof version")
    scope, old, new = proof["scope"], proof["old_count"], proof["new_count"]
    require(digest(scope) and digest(proof["old_root"]) and digest(proof["new_root"]),
            "invalid proof digest")
    require(counter(old) and counter(new) and old <= new, "invalid proof count")
    nodes = proof["nodes"]
    require(type(nodes) is list and len(nodes) <= 65 and all(map(digest, nodes)),
            "invalid proof nodes")
    position = 0

    def take():
        nonlocal position
        require(position < len(nodes), "missing proof node")
        value = nodes[position]
        position += 1
        return value

    def roots(m, n):
        if m == n:
            value = take()
            return value, value
        split = 1 << ((n - 1).bit_length() - 1)
        if m <= split:
            previous, left = roots(m, split)
            return previous, pair(scope, left, take())
        left = take()
        previous, current = roots(m - split, n - split)
        return pair(scope, left, previous), pair(scope, left, current)

    observed_old, observed_new = roots(old, new)
    require(position == len(nodes) and observed_old == proof["old_root"]
            and observed_new == proof["new_root"], "proof roots do not match")
    return proof


def unique_object(items):
    result = {}
    for key, value in items:
        require(key not in result, "duplicate JSON key")
        result[key] = value
    return result


def read_proof(path):
    with open(path, "rb") as stream:
        raw = stream.read(LIMIT + 1)
    require(len(raw) <= LIMIT, "oversized proof")
    return verify(json.loads(raw, object_pairs_hook=unique_object))


def connect(path):
    # mode=rw is deliberate: advance/status may never recreate missing state.
    conn = sqlite3.connect(Path(path).resolve().as_uri() + "?mode=rw", uri=True,
                           isolation_level=None, timeout=10)
    conn.execute("PRAGMA synchronous=FULL")
    return conn


def provision(path, scope, count, root):
    require(digest(scope) and counter(count) and digest(root), "invalid trusted anchor")
    # Exclusive creation prevents accidental replacement of existing evidence.
    fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    os.close(fd)
    conn = connect(path)
    try:
        conn.execute("BEGIN IMMEDIATE")
        conn.execute("CREATE TABLE anchor (id INTEGER PRIMARY KEY CHECK(id=1), "
                     "scope TEXT NOT NULL, count TEXT NOT NULL, root TEXT NOT NULL)")
        conn.execute("CREATE TABLE receipts (count TEXT PRIMARY KEY, root TEXT NOT NULL)")
        conn.execute("INSERT INTO anchor VALUES (1, ?, ?, ?)", (scope, str(count), root))
        conn.execute("INSERT INTO receipts VALUES (?, ?)", (str(count), root))
        conn.execute("COMMIT")
    finally:
        conn.close()
    # Do not remove a partially provisioned database on failure.


def read_anchor(conn):
    row = conn.execute("SELECT scope, count, root FROM anchor WHERE id=1").fetchone()
    require(row is not None, "missing witness anchor")
    scope, value, root = row
    count = int(value)
    require(str(count) == value and digest(scope) and counter(count) and digest(root),
            "invalid witness anchor")
    receipt = conn.execute("SELECT root FROM receipts WHERE count=?", (value,)).fetchone()
    require(receipt == (root,), "witness receipt mismatch")
    # Counts are canonical unsigned decimal strings, not SQLite signed integers.
    # Reject an older anchor even if its historical receipt is still present.
    newer = conn.execute(
        "SELECT 1 FROM receipts WHERE length(count) > length(?) "
        "OR (length(count) = length(?) AND count > ?) LIMIT 1",
        (value, value, value)).fetchone()
    require(newer is None, "stale witness anchor: newer receipt exists")
    return scope, count, root


def advance(path, proof):
    verify(proof)
    conn = connect(path)
    try:
        conn.execute("BEGIN IMMEDIATE")
        scope, count, root = read_anchor(conn)
        require((scope, count, root) ==
                (proof["scope"], proof["old_count"], proof["old_root"]),
                "proof does not extend independently pinned anchor")
        require(proof["new_count"] > count, "witness requires strict advancement")
        conn.execute("INSERT INTO receipts VALUES (?, ?)",
                     (str(proof["new_count"]), proof["new_root"]))
        conn.execute("UPDATE anchor SET count=?, root=? WHERE id=1",
                     (str(proof["new_count"]), proof["new_root"]))
        conn.execute("COMMIT")
    finally:
        conn.close()


def status(path):
    conn = connect(path)
    try:
        conn.execute("BEGIN")
        scope, count, root = read_anchor(conn)
        return {"scope": scope, "count": count, "root": root}
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", required=True, type=Path)
    sub = parser.add_subparsers(dest="action", required=True)
    init = sub.add_parser("provision")
    init.add_argument("--scope", required=True)
    init.add_argument("--count", required=True, type=int)
    init.add_argument("--root", required=True)
    update = sub.add_parser("advance")
    update.add_argument("proof", type=Path)
    sub.add_parser("status")
    args = parser.parse_args()
    try:
        if args.action == "provision":
            provision(args.db, args.scope, args.count, args.root)
        elif args.action == "advance":
            advance(args.db, read_proof(args.proof))
        print(json.dumps(status(args.db), sort_keys=True))
    except (OSError, ValueError, sqlite3.Error) as error:
        parser.exit(1, f"Recovery witness refused operation: {error}\n")


if __name__ == "__main__":
    main()
