"""Manage verified native ISO releases in a private host directory.

The state file is host-protected, not hardware-protected. This tool never writes
to a physical disk or modifies the running guest.
"""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import runpy
import stat
import struct
import subprocess
import tempfile

ARTIFACT = runpy.run_path(str(Path(__file__).with_name("sign-artifact.py")))
MAX_IMAGE = 1024 * 1024 * 1024
MAX_VERSION = (1 << 64) - 1


def windows_acl(path, restrict=False):
    """Protect new stores and reject ACLs that grant access to other users."""
    env = dict(os.environ, ZI_UPDATE_ACL_PATH=str(path.resolve()))
    script = r"""
$ErrorActionPreference = 'Stop'
$path = $env:ZI_UPDATE_ACL_PATH
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
if ($env:ZI_UPDATE_ACL_RESTRICT -eq '1') {
    $security = New-Object System.Security.AccessControl.DirectorySecurity
    $security.SetAccessRuleProtection($true, $false)
    foreach ($id in @($sid, 'S-1-5-18')) {
        $identity = New-Object System.Security.Principal.SecurityIdentifier($id)
        $rule = New-Object System.Security.AccessControl.FileSystemAccessRule(
            $identity, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')
        $security.AddAccessRule($rule)
    }
    [System.IO.Directory]::SetAccessControl($path, $security)
}
$acl = if ([System.IO.Directory]::Exists($path)) {
    [System.IO.Directory]::GetAccessControl($path)
} else { [System.IO.File]::GetAccessControl($path) }
$descriptor = [System.Security.AccessControl.RawSecurityDescriptor]::new($acl.GetSecurityDescriptorBinaryForm(), 0)
if ($null -eq $descriptor.DiscretionaryAcl -or $descriptor.DiscretionaryAcl.Count -eq 0) {
    throw 'Missing access control list'
}
$owner = $acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value
if ($owner -ne $sid -and $owner -ne 'S-1-5-18') { throw 'Unexpected owner' }
foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
    if ($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference.Value -ne $sid -and
        $rule.IdentityReference.Value -ne 'S-1-5-18') { throw 'Unexpected access entry' }
}
"""
    env["ZI_UPDATE_ACL_RESTRICT"] = "1" if restrict else "0"
    result = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
                            env=env, capture_output=True, text=True)
    if result.returncode:
        raise ValueError(f"Unsafe update store permissions for {path}. Use a private directory. {result.stderr.strip()}")


def private_path(path, directory=False):
    regular(path, directory)
    if os.name == "nt":
        windows_acl(path)
    else:
        info = path.stat()
        if info.st_uid != os.getuid() or info.st_mode & (0o077 if directory else 0o022):
            raise ValueError(f"Unsafe update store permissions: {path}")


def regular(path, directory=False):
    info = path.lstat()
    if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
        raise ValueError(f"Reparse points and symbolic links are not allowed: {path}")
    if not (stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode)):
        raise ValueError(f"Unexpected file type: {path}")


def sync_directory(path):
    if os.name == "posix":
        fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)


def write_file(path, data):
    with path.open("xb") as output:
        output.write(data)
        output.flush()
        os.fsync(output.fileno())


def write_state(root, state):
    with tempfile.NamedTemporaryFile(dir=root, delete=False) as output:
        temporary = Path(output.name)
        output.write((json.dumps(state, sort_keys=True) + "\n").encode())
        output.flush()
        os.fsync(output.fileno())
    try:
        os.replace(temporary, root / "state.json")
        sync_directory(root)
    finally:
        temporary.unlink(missing_ok=True)


@contextmanager
def locked(root):
    private_path(root, directory=True)
    lock = root / ".lock"
    if lock.exists() or lock.is_symlink():
        private_path(lock)
    with lock.open("a+b") as handle:
        if os.name == "nt":
            import msvcrt
            if handle.seek(0, os.SEEK_END) == 0:
                handle.write(b"\0")
                handle.flush()
            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            yield
        finally:
            if os.name == "nt":
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                fcntl.flock(handle.fileno(), fcntl.LOCK_UN)


def trusted_key(path):
    # Protect the trust anchor and its containing directory against replacement.
    private_path(path.parent, directory=True)
    private_path(path)
    with path.open("rb") as source:
        key = source.read(33)
    if len(key) != 32:
        raise ValueError("The trusted Ed25519 public key must contain 32 bytes")
    return key


def fingerprint(key):
    return hashlib.sha256(key).hexdigest()


def valid_version(version):
    return type(version) is int and 1 <= version <= MAX_VERSION


def read_state(root, key):
    private_path(root, directory=True)
    private_path(root / "state.json")
    private_path(root / "releases", directory=True)
    with (root / "state.json").open("rb") as source:
        raw = source.read(2049)
    if len(raw) > 2048:
        raise ValueError("Update state is too large")
    state = json.loads(raw)
    fields = {"format", "key", "active", "previous", "highest", "pending"}
    if (not isinstance(state, dict) or set(state) != fields
            or type(state["format"]) is not int or state["format"] != 1):
        raise ValueError("Invalid update state")
    if state["key"] != fingerprint(key):
        raise ValueError("The trusted key does not match this update store")
    active, previous, highest = state["active"], state["previous"], state["highest"]
    if (type(highest) is not int or not 0 <= highest <= MAX_VERSION
            or type(state["pending"]) is not bool
            or (active is not None and not valid_version(active))
            or (previous is not None and not valid_version(previous))
            or (active is None and (highest != 0 or previous is not None or state["pending"]))
            or (active is not None and active > highest)
            or (previous is not None and (active is None or previous >= active))):
        raise ValueError("Inconsistent update state")
    return state


def initialize(root, key):
    # Require a new directory to avoid taking over an existing installation.
    root.mkdir(mode=0o700, exist_ok=False)
    if os.name == "nt":
        windows_acl(root, restrict=True)
    (root / "releases").mkdir(mode=0o700)
    if os.name == "nt":
        windows_acl(root / "releases", restrict=True)
    write_state(root, {"format": 1, "key": fingerprint(key), "active": None,
                       "previous": None, "highest": 0, "pending": False})
    sync_directory(root.parent)


def validate_iso(image):
    block = 2048
    size = image.stat().st_size
    if size < 24 * block or size % block:
        raise ValueError("Invalid native ISO size")
    with image.open("rb") as source:
        source.seek(16 * block)
        primary = source.read(block)
        boot = source.read(block)
        end = source.read(7)
        if (primary[:7] != b"\x01CD001\x01" or primary[40:72] != b"ZIYOU".ljust(32, b" ")
                or struct.unpack_from("<I", primary, 80)[0] != size // block
                or boot[:7] != b"\x00CD001\x01" or not boot[7:39].startswith(b"EL TORITO SPECIFICATION")
                or end != b"\xffCD001\x01"):
            raise ValueError("Invalid native ISO descriptors")
        catalog = struct.unpack_from("<I", boot, 71)[0]
        if not 0 < catalog < size // block:
            raise ValueError("Invalid ISO boot catalog location")
        source.seek(catalog * block)
        entry = source.read(44)
        if (entry[:2] != b"\x01\xef" or entry[30:32] != b"\x55\xaa"
                or sum(struct.unpack_from("<16H", entry)) & 0xffff
                or entry[32] != 0x88
                or not 0 < struct.unpack_from("<I", entry, 40)[0] < size // block):
            raise ValueError("Invalid UEFI boot catalog")


def verify(image, manifest, key, minimum=1):
    regular(image)
    regular(manifest)
    if image.stat().st_size > MAX_IMAGE:
        raise ValueError("Image exceeds the 1 GiB update limit")
    # Pin the supplied key bytes for the whole verification operation.
    with tempfile.TemporaryDirectory() as temp:
        public = Path(temp) / "key"
        public.write_bytes(key)
        version = ARTIFACT["verify"](image, manifest, public, "update", minimum)
    validate_iso(image)
    return version


def release(root, version, key):
    image = root / "releases" / f"{version}.iso"
    manifest = root / "releases" / f"{version}.manifest"
    private_path(image)
    private_path(manifest)
    if verify(image, manifest, key, version) != version:
        raise ValueError("Release version does not match its slot")
    return image


def copy_image(source, destination):
    regular(source)
    size = 0
    with source.open("rb") as incoming, destination.open("xb") as output:
        while block := incoming.read(1024 * 1024):
            size += len(block)
            if size > MAX_IMAGE:
                raise ValueError("Image exceeds the 1 GiB update limit")
            output.write(block)
        output.flush()
        os.fsync(output.fileno())


def install(root, key, image, manifest):
    with locked(root):
        state = read_state(root, key)
        previous = state["previous"] if state["pending"] else state["active"]
        if previous is not None:
            release(root, previous, key)
        regular(manifest)
        with manifest.open("rb") as source:
            record = source.read(121)
        with tempfile.TemporaryDirectory(dir=root) as temp:
            stage = Path(temp)
            if os.name == "nt":
                windows_acl(stage, restrict=True)
            staged_image, staged_manifest = stage / "image", stage / "manifest"
            write_file(staged_manifest, record)
            copy_image(image, staged_image)
            version = verify(staged_image, staged_manifest, key, state["highest"] + 1)
            if not valid_version(version):
                raise ValueError("Invalid release version")
            destination = root / "releases"
            os.replace(staged_image, destination / f"{version}.iso")
            os.replace(staged_manifest, destination / f"{version}.manifest")
            sync_directory(destination)
        # Publish the new selection only after both verified files are durable.
        state.update(active=version, previous=previous, highest=version, pending=True)
        write_state(root, state)
        return version


def change_selection(root, key, confirm=None, rollback=False):
    with locked(root):
        state = read_state(root, key)
        if rollback:
            if state["previous"] is None:
                raise ValueError("No confirmed fallback release is available")
            release(root, state["previous"], key)
            state.update(active=state["previous"], previous=None, pending=False)
        else:
            if not state["pending"] or confirm != state["active"]:
                raise ValueError("Confirm the exact pending release version")
            release(root, state["active"], key)
            state["pending"] = False
        write_state(root, state)
        return state["active"]


def status(root, key):
    with locked(root):
        state = read_state(root, key)
        image = release(root, state["active"], key) if state["active"] is not None else None
        return {**state, "image": str(image.resolve()) if image else None}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True, help="private host update directory")
    parser.add_argument("--trusted-key", type=Path, required=True, help="independently trusted raw public key")
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("init", "status", "rollback"):
        commands.add_parser(name)
    p = commands.add_parser("install")
    p.add_argument("image", type=Path)
    p.add_argument("manifest", type=Path)
    p = commands.add_parser("confirm")
    p.add_argument("version", type=int)
    args = parser.parse_args()
    try:
        key = trusted_key(args.trusted_key)
        if args.command == "init":
            initialize(args.root, key)
        elif args.command == "status":
            print(json.dumps(status(args.root, key), indent=2))
        elif args.command == "install":
            print(install(args.root, key, args.image, args.manifest))
        else:
            print(change_selection(args.root, key, confirm=getattr(args, "version", None),
                                   rollback=args.command == "rollback"))
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"Update failed: {exc}\n")


if __name__ == "__main__":
    main()
