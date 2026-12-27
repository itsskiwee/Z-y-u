"""Check that the desktop lock survives serial Ctrl+C, typing bursts, reboots and damage."""
import argparse
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
from zlib import crc32

from boot import Qmp, has_text

ROOT = Path(__file__).resolve().parents[1]
READY = b"ZIYOU: DESKTOP_READY"
CONSOLE = b"Type help for commands."


def damage_credential(image):
    """Replace the stored credential's version byte and repair the volume checksums."""
    raw = bytearray(image.read_bytes())
    changed = False
    for copy in range(2):
        base = copy * 512
        for slot in range(12):
            entry = base + 28 + slot * 40
            if raw[entry:entry + 32].rstrip(b"\0") != b"zi-lock":
                continue
            size = struct.unpack_from("<H", raw, entry + 32)[0]
            data = (2 + 16 * slot + 8 * (raw[entry + 34] & 1)) * 512
            raw[data] = 0xff
            struct.pack_into("<I", raw, entry + 36, crc32(raw[data:data + size]))
            changed = True
        struct.pack_into("<I", raw, base + 508, crc32(raw[base:base + 508]))
    if not changed:
        raise AssertionError("The passphrase was not stored")
    image.write_bytes(raw)


class Guest:
    def __init__(self, folder, qemu):
        self.folder = folder
        with socket.socket() as a, socket.socket() as b:
            a.bind(("127.0.0.1", 0))
            b.bind(("127.0.0.1", 0))
            qmp, serial = a.getsockname()[1], b.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+rdrand", "-m", "16M", "-vga", "std",
                   "-display", "none", "-no-shutdown", "-boot", "c",
                   "-chardev", f"socket,id=com,host=127.0.0.1,port={serial},server=on,wait=off,logfile=serial.log",
                   "-serial", "chardev:com", "-qmp", f"tcp:127.0.0.1:{qmp},server=on,wait=off",
                   "-drive", "file=boot.img,format=raw,if=ide,index=0,snapshot=on",
                   "-drive", "file=data.img,format=raw,if=ide,index=1,snapshot=off"]
        (folder / "serial.log").unlink(missing_ok=True)
        self.process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        self.qmp = Qmp(qmp, self.process)
        self.serial = socket.create_connection(("127.0.0.1", serial), timeout=5)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.serial.close()
        self.process.terminate()
        self.process.wait(timeout=5)

    def log(self):
        path = self.folder / "serial.log"
        return path.read_bytes() if path.exists() else b""

    def ready(self, count):
        self.until(lambda: self.log().count(READY) >= count, f"desktop start {count}", 60)

    def until(self, check, description, timeout=60):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if check():
                return
            time.sleep(.2)
        raise AssertionError(f"Timed out: {description}. Serial: {self.log().decode(errors='replace')}")

    def shows(self, y, text):
        return has_text(self.qmp.screen(self.folder / "screen.ppm"), 145, y, text)

    def expect(self, y, text, timeout=60):
        self.until(lambda: self.shows(y, text), text, timeout)

    def locked(self):
        """The lock is still shown, and the unauthenticated kernel console is not reachable."""
        self.expect(150, "Desktop locked")
        if CONSOLE in self.log():
            raise AssertionError("The kernel console was exposed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", type=Path, default=ROOT / "build/ziy-boot.img")
    args = parser.parse_args()
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    with tempfile.TemporaryDirectory(prefix="ziy-lock-") as temp:
        folder = Path(temp)
        shutil.copyfile(args.image, folder / "boot.img")
        subprocess.run([sys.executable, str(ROOT / "scripts/init-data.py"), str(folder / "data.img")], check=True)
        with Guest(folder, qemu) as guest:
            guest.ready(1)
            guest.qmp.key("meta_l", "l")
            guest.expect(150, "Set a desktop passphrase")
            guest.qmp.type_text("testpass")
            guest.qmp.key("ret")
            guest.expect(150, "Confirm your passphrase")
            guest.qmp.type_text("testpass")
            guest.qmp.key("ret")
            guest.expect(150, "Desktop locked", 180)

            guest.serial.sendall(b"\x03")
            time.sleep(2)
            guest.locked()

            # Overflow the kernel's 32-key queue while the desktop derives a key.
            guest.qmp.type_text("wrong")
            guest.qmp.key("ret")
            for _ in range(80):
                guest.serial.sendall(b"x")
                time.sleep(.01)
            guest.serial.sendall(b"\n")
            time.sleep(2)
            guest.locked()
            guest.until(lambda: guest.log().count(READY) == 1, "a single desktop start", 1)

            guest.qmp.call("system_reset")
            guest.ready(2)
            guest.locked()
            guest.qmp.type_text("wrong")
            guest.qmp.key("ret")
            guest.expect(278, "Incorrect passphrase", 180)
            guest.locked()
            guest.qmp.type_text("testpass")
            guest.qmp.key("ret")
            guest.until(lambda: not guest.shows(150, "Desktop locked"), "unlock", 180)

            # The verifier must remain inaccessible through ordinary file operations.
            guest.qmp.key("f7")
            def shell_text(text):
                screen = guest.qmp.screen(folder / "screen.ppm")
                return any(has_text(screen, 204, y, text) for y in range(159, 384, 16))
            guest.until(lambda: shell_text("Ziyou shell. Type help for commands."), "shell")
            for command, message in (("cat zi-lock", "Cannot read file"),
                                     ("chmod 777 zi-lock", "Cannot change permissions"),
                                     ("rm zi-lock", "Cannot remove file")):
                guest.qmp.type_text(command)
                guest.qmp.key("ret")
                guest.until(lambda: shell_text(message), command)

        damage_credential(folder / "data.img")
        with Guest(folder, qemu) as guest:
            guest.ready(1)
            guest.expect(278, "Lock settings could not be read")
            guest.locked()
    print("Desktop lock held through Ctrl+C, queue overflow, reboot and a damaged credential")


if __name__ == "__main__":
    main()
