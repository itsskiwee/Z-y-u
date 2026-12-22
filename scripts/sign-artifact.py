"""Create and verify Ed25519 manifests using the host OpenSSL installation.

Keys are never embedded in artifacts. Public keys are raw 32-byte Ed25519 keys.
"""
import argparse
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import tempfile

KINDS = {"kernel": b"ZIYKERN1", "update": b"ZIYUPDT1", "package": b"ZIYPKG01"}
PUBLIC_PREFIX = bytes.fromhex("302a300506032b6570032100")


def openssl(*args):
    return subprocess.run([os.environ.get("OPENSSL", "openssl"), *map(str, args)],
                          check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout


def file_digest(path):
    digest = hashlib.sha256()
    size = 0
    with Path(path).open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
            size += len(block)
    return size, digest.digest()


def write_atomic(path, data):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        temporary = Path(f.name)
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    try:
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def keygen(path):
    # Exclusive creation prevents silently replacing an existing signing key.
    key = openssl("genpkey", "-algorithm", "ED25519")
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "wb") as f:
        f.write(key)
        f.flush()
        os.fsync(f.fileno())


def sign(payload, key, kind, version, manifest, public):
    if not 1 <= version <= 0xffff_ffff_ffff_ffff:
        raise ValueError("version must be a positive unsigned 64-bit integer")
    size, digest = file_digest(payload)
    header = KINDS[kind] + struct.pack("<QQ", version, size) + digest
    der = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")
    if not der.startswith(PUBLIC_PREFIX) or len(der) != len(PUBLIC_PREFIX) + 32:
        raise ValueError("signing key must be Ed25519")
    with tempfile.TemporaryDirectory() as directory:
        message = Path(directory) / "header"
        message.write_bytes(header)
        signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", message)
    if len(signature) != 64:
        raise ValueError("unexpected signature size")
    write_atomic(public, der[len(PUBLIC_PREFIX):])
    write_atomic(manifest, header + signature)


def verify(payload, manifest, public, kind, minimum):
    with Path(manifest).open("rb") as source:
        record = source.read(121)
    with Path(public).open("rb") as source:
        key = source.read(33)
    if len(record) != 120 or len(key) != 32 or record[:8] != KINDS[kind]:
        raise ValueError("invalid manifest or public key")
    version, size = struct.unpack_from("<QQ", record, 8)
    actual_size, digest = file_digest(payload)
    if version < minimum or size != actual_size or record[24:56] != digest:
        raise ValueError("version, length or digest mismatch")
    with tempfile.TemporaryDirectory() as directory:
        directory = Path(directory)
        (directory / "key").write_bytes(PUBLIC_PREFIX + key)
        (directory / "header").write_bytes(record[:56])
        (directory / "signature").write_bytes(record[56:])
        openssl("pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER",
                "-inkey", directory / "key", "-in", directory / "header",
                "-sigfile", directory / "signature")
    return version


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    generate = commands.add_parser("keygen")
    generate.add_argument("key", type=Path)
    for name in ("sign", "verify"):
        p = commands.add_parser(name)
        p.add_argument("payload", type=Path)
        p.add_argument("--manifest", type=Path, required=True)
        p.add_argument("--public-key", type=Path, required=True)
        p.add_argument("--kind", choices=KINDS, required=True)
        if name == "sign":
            p.add_argument("--key", type=Path, required=True)
            p.add_argument("--version", type=int, required=True)
        else:
            p.add_argument("--minimum", type=int, default=1)
    a = parser.parse_args()
    try:
        if a.command == "keygen":
            keygen(a.key)
        elif a.command == "sign":
            sign(a.payload, a.key, a.kind, a.version, a.manifest, a.public_key)
        else:
            print(verify(a.payload, a.manifest, a.public_key, a.kind, a.minimum))
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"artifact operation failed: {exc}\n")


if __name__ == "__main__":
    main()
