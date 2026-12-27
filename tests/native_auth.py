"""Build and exercise native console login, locking and logout with disposable accounts."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time

from native_desktop import Monitor

ROOT = Path(__file__).resolve().parents[1]
PASSWORD = b"test-password-12345"
VAULT_PASSWORD = b"test-vault-passphrase-12345"


def fixture(path):
    records = []
    for uid, name, admin in ((0, b"root", 1), (1000, b"alice", 0)):
        salt = os.urandom(16)
        digest = hashlib.pbkdf2_hmac("sha256", PASSWORD, salt, 600_000, 32)
        records.append(struct.pack("<IIII32s16s32s", uid, uid, admin, 600_000, name, salt, digest))
    path.write_bytes(b"ZIYACCT1" + struct.pack("<I", len(records)) + b"".join(records))


def directory_exists(image, components):
    """Look up short directory names in the disposable FAT32 image."""
    u16 = lambda p: struct.unpack_from("<H", image, p)[0]
    u32 = lambda p: struct.unpack_from("<I", image, p)[0]
    sector, cluster_sectors = u16(11), image[13]
    data_start = u16(14) + image[16] * u32(36)
    cluster = u32(44)
    for component in components:
        name = component.upper().ljust(8, b" ") + b"   "
        seen = set()
        while 2 <= cluster < 0x0ffffff8 and cluster not in seen:
            seen.add(cluster)
            offset = (data_start + (cluster - 2) * cluster_sectors) * sector
            entries = range(offset, offset + cluster_sectors * sector, 32)
            found = False
            for pos in entries:
                if image[pos] == 0:
                    return False
                if image[pos:pos + 11] == name and image[pos + 11] & 0x10:
                    cluster = (u16(pos + 20) << 16) | u16(pos + 26)
                    found = True
                    break
            if found:
                break
            cluster = u32(u16(14) * sector + cluster * 4) & 0x0fffffff
        else:
            return False
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-build", action="store_true", help="test an existing image with the test accounts")
    parser.add_argument("--sealed", action="store_true", help="test the encrypted account vault")
    args = parser.parse_args()
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    with tempfile.TemporaryDirectory(prefix="zi-auth-test-") as temp:
        folder = Path(temp)
        accounts = folder / "accounts.bin"
        fixture(accounts)
        if args.sealed and not args.no_build:
            request = (struct.pack("<H", len(VAULT_PASSWORD)) + VAULT_PASSWORD + os.urandom(16)
                       + os.urandom(24) + accounts.read_bytes())
            result = subprocess.run(["cargo", "run", "--manifest-path", "native/security/Cargo.toml",
                                     "--release", "--locked", "--features", "sealed-accounts",
                                     "--bin", "seal-accounts"], cwd=ROOT, input=request,
                                    stdout=subprocess.PIPE, check=True)
            accounts = folder / "accounts.sealed"
            accounts.write_bytes(result.stdout)
        make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
        (folder / "data.img").write_bytes(make_esp(b"test payload"))
        if not args.no_build:
            subprocess.run([shutil.which("pwsh") or "powershell", "-NoProfile", "-File", str(ROOT / "scripts/build-native.ps1"),
                            "-Desktop", "-SealedAccountsFile" if args.sealed else "-AccountsFile", str(accounts)], cwd=ROOT, check=True)
        for name, src in (("code.fd", firmware / "edk2-x86_64-code.fd"),
                          ("vars.fd", firmware / "edk2-i386-vars.fd"),
                          ("boot.iso", ROOT / "build/ziy-native.iso")):
            shutil.copyfile(src, folder / name)
        with socket.socket() as reserve:
            reserve.bind(("127.0.0.1", 0))
            port = reserve.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "max", "-m", "128M", "-display", "none",
                   "-serial", "stdio", "-monitor", "none", "-no-reboot",
                   "-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off",
                   "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                   "-drive", "if=pflash,format=raw,file=vars.fd", "-boot", "d",
                   "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso",
                   "-drive", "if=ide,index=3,format=raw,file=data.img,cache=writeback"]
        process = subprocess.Popen(command, cwd=folder, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        output = bytearray()
        def read_output():
            while chunk := os.read(process.stdout.fileno(), 4096):
                output.extend(chunk)
        threading.Thread(target=read_output, daemon=True).start()
        def wait(marker, start=0, timeout=180):
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline and process.poll() is None:
                index = output.find(marker, start)
                if index >= 0:
                    return index + len(marker)
                time.sleep(.05)
            raise AssertionError(f"Missing {marker!r}:\n{output.decode(errors='replace')}")
        def send(line):
            # The serial prompt is emitted before the graphical screen finishes
            # drawing. Let the guest enter its input loop before filling the UART.
            time.sleep(1)
            for byte in line + b"\n":
                process.stdin.write(bytes([byte]))
                process.stdin.flush()
                time.sleep(.04)  # model a console without overrunning the UART FIFO
        def login(name, password, start):
            send(name)
            pos = wait(b"Password: ", start)
            send(password)
            return pos
        def command(text):
            for char in text:
                monitor.key({" ": "spc", "/": "slash"}.get(char, char))
            monitor.key("ret")
        monitor = None
        try:
            monitor = Monitor(port, process, time.monotonic() + 10, folder)
            if args.sealed:
                pos = wait(b"ZIYOU account vault passphrase: ")
                send(b"incorrect vault password")
                pos = wait(b"Account vault unlock failed", pos)
                pos = wait(b"ZIYOU account vault passphrase: ", pos)
                send(VAULT_PASSWORD)
                pos = wait(b"Account vault unlocked", pos)
                pos = wait(b"ZIYOU login\nUser: ", pos)
            else:
                pos = wait(b"ZIYOU login\nUser: ")
            pos = login(b"alice", b"incorrect", pos)
            pos = wait(b"Authentication failed", pos)
            pos = wait(b"User: ", pos)
            pos = login(b"alice", PASSWORD, pos)
            pos = wait(b"Authentication successful", pos)
            pos = wait(b"ZIYOU native: DESKTOP_READY", pos)
            monitor.key("f7")
            pos = wait(b"ZIYOU native: VIEW Shell", pos)
            for key in ("l", "o", "c", "k", "ret"):
                monitor.key(key)
            pos = wait(b"ZIYOU session locked\nUser: ", pos)
            pos = login(b"root", PASSWORD, pos)
            pos = wait(b"Authentication failed", pos)  # only the session owner can unlock
            pos = wait(b"User: ", pos)
            pos = login(b"alice", PASSWORD, pos)
            pos = wait(b"Authentication successful", pos)
            for key in ("l", "o", "g", "o", "u", "t", "ret"):
                monitor.key(key)
            pos = wait(b"ZIYOU login\nUser: ", pos)
            pos = login(b"root", PASSWORD, pos)
            pos = wait(b"ZIYOU native: DESKTOP_READY", pos)
            monitor.key("f7")
            pos = wait(b"ZIYOU native: VIEW Shell", pos)
            command("mkdir /home")
            command("mkdir /home/alice")
            command("logout")
            pos = wait(b"ZIYOU login\nUser: ", pos)
            pos = login(b"alice", PASSWORD, pos)
            pos = wait(b"ZIYOU native: DESKTOP_READY", pos)
            monitor.key("f7")
            pos = wait(b"ZIYOU native: VIEW Shell", pos)
            command("mkdir /denied")
            command("mkdir /home/alice/ok")
            command("mkdir /home/alice2")
            command("logout")
            wait(b"ZIYOU login\nUser: ", pos)
            monitor.command("quit")
            process.wait(timeout=5)
            image = (folder / "data.img").read_bytes()
            if (not directory_exists(image, [b"home", b"alice", b"ok"])
                    or directory_exists(image, [b"denied"])
                    or directory_exists(image, [b"home", b"alice2"])):
                raise AssertionError("Filesystem permissions were not enforced")
            if PASSWORD in output or VAULT_PASSWORD in output:
                raise AssertionError("Password was echoed")
            print("Native authentication, session control and filesystem isolation passed")
        finally:
            if monitor:
                monitor.close()
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)


if __name__ == "__main__":
    main()
