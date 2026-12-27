"""Provision the native kernel's account database. Keep this file private.

Passwords are read from the terminal. Rebuild and sign the kernel after changes.
"""
import argparse
import getpass
import hashlib
import os
from pathlib import Path
import runpy
import secrets
import struct
import subprocess
import tempfile

MAGIC = b"ZIYACCT1"
ROUNDS = 600_000
RECORD = struct.Struct("<IIII32s16s32s")
SEALED_MAGIC = b"ZIYSEAL1"


def protect(path):
    if os.name == "nt":
        signer = runpy.run_path(str(Path(__file__).with_name("sign-artifact.py")))
        signer["protect"](path)
    else:
        os.chmod(path, 0o600)


def validate_sealed(blob):
    size = len(blob) - 64 - 12
    if (not blob.startswith(SEALED_MAGIC) or size < RECORD.size
            or size > 32 * RECORD.size or size % RECORD.size
            or not any(blob[8:24]) or not any(blob[24:48])):
        raise ValueError("invalid sealed account vault")


def check_sealed(path):
    validate_sealed(path.read_bytes())


def seal_database(path, output):
    load(path)
    if output.exists():
        raise FileExistsError(output)
    password = getpass.getpass("Vault passphrase: ").encode()
    if (not 12 <= len(password) <= 128 or any(c < 32 or c > 126 for c in password)
            or password != getpass.getpass("Confirm vault passphrase: ").encode()):
        raise ValueError("vault passphrase must be 12 to 128 printable ASCII bytes and match confirmation")
    request = (struct.pack("<H", len(password)) + password + secrets.token_bytes(16)
               + secrets.token_bytes(24) + path.read_bytes())
    root = Path(__file__).resolve().parent.parent
    result = subprocess.run(["cargo", "run", "--manifest-path", str(root / "native/security/Cargo.toml"),
                             "--release", "--locked", "--features", "sealed-accounts", "--bin", "seal-accounts"],
                            input=request, stdout=subprocess.PIPE, check=True)
    validate_sealed(result.stdout)
    output.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(output, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "wb") as f:
            protect(output)
            f.write(result.stdout)
            f.flush()
            os.fsync(f.fileno())
    except BaseException:
        output.unlink(missing_ok=True)
        raise


def valid_name(name):
    return 1 <= len(name) <= 24 and all(c in b"abcdefghijklmnopqrstuvwxyz0123456789_-" for c in name)


def load(path):
    data = path.read_bytes()
    if len(data) < 12 or data[:8] != MAGIC:
        raise ValueError("invalid account database")
    count, = struct.unpack_from("<I", data, 8)
    if not 1 <= count <= 32 or len(data) != 12 + count * RECORD.size:
        raise ValueError("invalid account count")
    records = list(RECORD.iter_unpack(data[12:]))
    names, uids = set(), set()
    for uid, gid, flags, rounds, raw, salt, digest in records:
        name = raw.rstrip(b"\0")
        if (not valid_name(name) or uid in uids or name in names or flags > 1
                or rounds != ROUNDS or not any(salt) or (uid == 0 and (gid != 0 or flags != 1))
                or (gid == 0 and flags != 1)):
            raise ValueError("invalid account record")
        names.add(name)
        uids.add(uid)
    if 0 not in uids:
        raise ValueError("administrator account is required")
    return records


def save(path, records, create=False):
    data = MAGIC + struct.pack("<I", len(records)) + b"".join(RECORD.pack(*r) for r in records)
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
            temp = Path(f.name)
            protect(temp)
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        if create:
            os.link(temp, path)  # atomic creation without replacing an existing database
        else:
            os.replace(temp, path)
    finally:
        if temp is not None:
            temp.unlink(missing_ok=True)


def password_hash():
    password = getpass.getpass("Password: ")
    encoded = password.encode()
    if not 12 <= len(encoded) <= 128 or any(c < 32 or c > 126 for c in encoded) or password != getpass.getpass("Confirm password: "):
        raise ValueError("password must be 12 to 128 printable ASCII bytes and match confirmation")
    salt = secrets.token_bytes(16)
    digest = hashlib.pbkdf2_hmac("sha256", password.encode(), salt, ROUNDS, 32)
    return salt, digest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("database", type=Path)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("init")
    add = sub.add_parser("add")
    add.add_argument("name")
    add.add_argument("--uid", type=int, required=True)
    add.add_argument("--gid", type=int, required=True)
    add.add_argument("--admin", action="store_true")
    for cmd in ("reset", "remove"):
        sub.add_parser(cmd).add_argument("name")
    sub.add_parser("list")
    sub.add_parser("check-sealed")
    sub.add_parser("seal").add_argument("output", type=Path)
    a = parser.parse_args()
    try:
        if a.command == "check-sealed":
            check_sealed(a.database)
            return
        if a.command == "seal":
            seal_database(a.database, a.output)
            return
        if a.command == "init":
            salt, digest = password_hash()
            save(a.database, [(0, 0, 1, ROUNDS, b"root", salt, digest)], create=True)
            return
        records = load(a.database)
        if a.command == "list":
            for uid, gid, flags, _, name, _, _ in records:
                print(uid, gid, name.rstrip(b"\0").decode(), "admin" if flags else "standard")
            return
        name = a.name.encode("ascii")
        if not valid_name(name):
            raise ValueError("name must contain 1 to 24 lowercase ASCII letters, digits, _ or -")
        index = next((i for i, r in enumerate(records) if r[4].rstrip(b"\0") == name), None)
        if a.command == "add":
            if (index is not None or len(records) == 32 or not 1 <= a.uid <= 0xffff_ffff
                    or not 0 <= a.gid <= 0xffff_ffff or (a.gid == 0 and not a.admin)
                    or any(r[0] == a.uid for r in records)):
                raise ValueError("invalid or duplicate account identifiers")
            salt, digest = password_hash()
            records.append((a.uid, a.gid, int(a.admin), ROUNDS, name, salt, digest))
        elif index is None:
            raise ValueError("account not found")
        elif a.command == "reset":
            salt, digest = password_hash()
            records[index] = (*records[index][:5], salt, digest)
        elif a.command == "remove":
            if records[index][0] == 0:
                raise ValueError("cannot remove root")
            del records[index]
        save(a.database, records)
    except (OSError, ValueError, UnicodeError, struct.error, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"account operation failed: {exc}\n")


if __name__ == "__main__":
    main()
