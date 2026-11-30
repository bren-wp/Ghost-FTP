"""Persistent offline status-receipt verifier; not native update admission."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import secrets
import sqlite3
import time

import signed_receipt as signed
import witness

MAX_TTL = 3600


def provision(path, scope, pin):
    witness.require(witness.digest(scope) and witness.digest(pin), "invalid trusted identity")
    fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    os.close(fd)
    with transaction(path) as db:
        db.execute("""CREATE TABLE verifier (
            id INTEGER PRIMARY KEY CHECK(id=1), scope TEXT NOT NULL, pin TEXT NOT NULL,
            high_water INTEGER NOT NULL, challenge TEXT, count TEXT, root TEXT,
            expires INTEGER)""")
        db.execute("INSERT INTO verifier VALUES (1, ?, ?, 0, NULL, NULL, NULL, NULL)",
                   (scope, pin))


@contextlib.contextmanager
def transaction(path):
    db = witness.connect(path)
    try:
        db.execute("BEGIN IMMEDIATE")
        yield db
        db.execute("COMMIT")
    finally:
        db.close()


def state(db):
    row = db.execute("SELECT scope,pin,high_water,challenge,count,root,expires "
                     "FROM verifier WHERE id=1").fetchone()
    witness.require(row is not None, "missing verifier state")
    scope, pin, high_water, challenge, count, root, expires = row
    witness.require(witness.digest(scope) and witness.digest(pin)
                    and type(high_water) is int and high_water >= 0, "invalid verifier identity")
    if challenge is None:
        witness.require(count is None and root is None and expires is None,
                        "inconsistent empty challenge")
    else:
        witness.require(witness.digest(challenge) and witness.digest(root)
                        and isinstance(count, str) and count.isascii() and count.isdecimal()
                        and len(count) <= 20 and witness.counter(int(count))
                        and str(int(count)) == count and type(expires) is int
                        and expires > 0, "invalid pending challenge")
    now = int(time.time())
    witness.require(now >= high_water, "verifier clock moved backwards")
    return row, now


def begin(path, count, root, ttl=300):
    witness.require(witness.counter(count) and witness.digest(root), "invalid expected anchor")
    witness.require(type(ttl) is int and 1 <= ttl <= MAX_TTL, "invalid challenge lifetime")
    with transaction(path) as db:
        row, now = state(db)
        scope, pin, _, pending, _, _, expires = row
        witness.require(pending is None or now >= expires, "outstanding challenge exists")
        challenge = secrets.token_hex(32)
        db.execute("UPDATE verifier SET high_water=?,challenge=?,count=?,root=?,expires=? WHERE id=1",
                   (now, challenge, str(count), root, now + ttl))
    return dict(scope=scope, key_id=pin, count=count, root=root,
                challenge=challenge, expires=now + ttl)


def consume(path, receipt, public_der, count, root):
    """Require the independently re-evaluated local anchor at consumption time."""
    witness.require(witness.counter(count) and witness.digest(root), "invalid current anchor")
    expired = False
    with transaction(path) as db:
        row, now = state(db)
        scope, pin, _, challenge, stored_count, stored_root, expires = row
        witness.require(challenge is not None, "no outstanding challenge")
        if now >= expires:
            expired = True
        else:
            witness.require((str(count), root) == (stored_count, stored_root),
                            "local anchor changed since challenge issuance")
            signed.verify(receipt, public_der, pin, challenge, scope, count, root)
            # Signature verification can take time: recheck expiry and clock.
            finished = int(time.time())
            witness.require(finished >= now, "verifier clock moved backwards")
            now = finished
            expired = now >= expires
        # Both successful consumption and observed expiry are durable.
        db.execute("UPDATE verifier SET high_water=?,challenge=NULL,count=NULL,root=NULL,"
                   "expires=NULL WHERE id=1", (now,))
    witness.require(not expired, "challenge expired")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, required=True)
    commands = parser.add_subparsers(dest="action", required=True)
    init = commands.add_parser("provision")
    init.add_argument("--scope", required=True)
    init.add_argument("--pin", required=True)
    for action in ("begin", "consume"):
        command = commands.add_parser(action)
        command.add_argument("--count", type=int, required=True)
        command.add_argument("--root", required=True)
        if action == "begin":
            command.add_argument("--ttl", type=int, default=300)
        else:
            command.add_argument("receipt", type=Path)
            command.add_argument("--public-key", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.action == "provision":
            provision(args.db, args.scope, args.pin)
        elif args.action == "begin":
            print(json.dumps(begin(args.db, args.count, args.root, args.ttl), sort_keys=True))
        else:
            consume(args.db, signed.read_receipt(args.receipt),
                    signed.bounded_read(args.public_key, 44), args.count, args.root)
            print("Witness receipt verified and challenge consumed")
    except (ValueError, OSError, sqlite3.Error) as exc:
        parser.exit(1, f"Persistent verifier refused operation: {exc}\n")


if __name__ == "__main__":
    main()
