"""Check persistent mode bits and access enforcement in a disposable guest."""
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
from desktop import file_from_data

ROOT = Path(__file__).resolve().parents[1]


def entry(image, name):
    raw = image.read_bytes()
    dirs = [raw[:512], raw[512:1024]]
    valid = [d for d in dirs if d[:8] == b"AUNIFS01" and crc32(d[:508]) == int.from_bytes(d[508:], "little")]
    directory = max(valid, key=lambda d: int.from_bytes(d[8:12], "little"))
    for slot in range(12):
        record = directory[28 + slot * 40:68 + slot * 40]
        if record[:32].split(b"\0", 1)[0] == name:
            mode = ((record[34] >> 1) | ((record[35] & 6) << 6)) if record[35] & 0x80 else 0o777
            return mode, bool(record[35] & 1)
    return None


def add_legacy_file(image):
    raw = bytearray(image.read_bytes())
    content = b"legacy data"
    for copy in range(2):
        base = copy * 512
        raw[base + 28:base + 34] = b"legacy"
        struct.pack_into("<H", raw, base + 60, len(content))
        raw[base + 62] = 0
        raw[base + 63] = 0
        struct.pack_into("<I", raw, base + 64, crc32(content))
        struct.pack_into("<I", raw, base + 508, crc32(raw[base:base + 508]))
    raw[1024:1024 + len(content)] = content
    image.write_bytes(raw)


def main():
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    with tempfile.TemporaryDirectory(prefix="zi-permissions-") as temp:
        p = Path(temp)
        shutil.copyfile(ROOT / "build/ziy-boot.img", p / "boot.img")
        image = p / "data.img"
        subprocess.run([sys.executable, str(ROOT / "scripts/init-data.py"), str(image)], check=True)
        add_legacy_file(image)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+rdrand", "-m", "16M", "-vga", "std",
                   "-display", "none", "-no-shutdown", "-serial", "file:serial.log", "-qmp",
                   f"tcp:127.0.0.1:{port},server=on,wait=off", "-drive",
                   "file=boot.img,format=raw,if=ide,index=0,snapshot=on", "-drive",
                   "file=data.img,format=raw,if=ide,index=1,snapshot=off"]
        proc = subprocess.Popen(command, cwd=p, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            q = Qmp(port, proc)

            def wait(check, description, timeout=30):
                end = time.monotonic() + timeout
                while time.monotonic() < end:
                    result = check()
                    if result:
                        return result
                    time.sleep(.3)
                raise AssertionError(f"Timed out: {description}. Serial: {(p/'serial.log').read_text(errors='replace')}")

            def screen_contains(text):
                screen = q.screen(p / "screen.ppm")
                return any(has_text(screen, 204, y, text) for y in range(159, 384, 16))

            def command_line(text):
                q.type_text(text)
                q.key("ret")

            def content(name):
                try:
                    return file_from_data(image, name)
                except AssertionError:
                    return None

            wait(lambda: (p / "serial.log").exists() and "DESKTOP_READY" in (p / "serial.log").read_text(errors="replace"), "boot", 45)
            q.key("f7")
            wait(lambda: screen_contains("Ziyou shell. Type help for commands."), "shell")
            command_line("cat legacy")
            wait(lambda: screen_contains("legacy data"), "legacy read")
            command_line("chmod 640 legacy")
            wait(lambda: entry(image, b"legacy") == (0o640, False), "legacy mode migration")
            command_line("stat legacy")
            wait(lambda: screen_contains("640"), "stat")
            for mode in (0o000, 0o001, 0o077, 0o100, 0o200, 0o400, 0o777, 0o400):
                command_line(f"chmod {mode:03o} legacy")
                wait(lambda m=mode: entry(image, b"legacy") == (m, False), f"mode {mode:03o}")
            command_line("echo changed > legacy")
            wait(lambda: screen_contains("Cannot write output file"), "write denied")
            assert content(b"legacy") == b"legacy data"
            command_line("chmod 000 legacy")
            wait(lambda: entry(image, b"legacy") == (0, False), "deny read")
            command_line("cat legacy")
            wait(lambda: screen_contains("Cannot read file"), "read denied")
            command_line("chmod 600 legacy")
            wait(lambda: entry(image, b"legacy") == (0o600, False), "restore access")
            command_line("echo changed > legacy")
            wait(lambda: content(b"legacy") == b"changed\n", "write restored")
            assert entry(image, b"legacy") == (0o600, False)
            command_line("chmod 400 legacy")
            wait(lambda: entry(image, b"legacy") == (0o400, False), "read-only source")
            command_line("mv legacy moved")
            wait(lambda: entry(image, b"legacy") is None and entry(image, b"moved") == (0o400, False), "move preserves mode")
            assert content(b"moved") == b"changed\n"
            command_line("echo existing > target")
            wait(lambda: content(b"target") == b"existing\n", "existing destination")
            command_line("mv moved target")
            wait(lambda: screen_contains("Cannot create destination"), "exclusive move destination")
            assert content(b"moved") == b"changed\n" and content(b"target") == b"existing\n"
            command_line("mkdir private")
            wait(lambda: entry(image, b"private") == (0o777, True), "directory")
            command_line("echo secret > private/note")
            wait(lambda: content(b"private/note") == b"secret\n", "nested file")
            command_line("chmod 600 private")
            wait(lambda: entry(image, b"private") == (0o600, True), "directory mode")
            command_line("cat private/note")
            wait(lambda: screen_contains("Cannot read file"), "traversal denied")
            command_line("chmod 500 private")
            wait(lambda: entry(image, b"private") == (0o500, True), "read-only directory")
            command_line("rm private/note")
            wait(lambda: screen_contains("Cannot remove file"), "directory write denied")
            assert content(b"private/note") == b"secret\n"
            command_line("chmod 700 private")
            wait(lambda: entry(image, b"private") == (0o700, True), "restore directory")
            q.call("system_reset")
            wait(lambda: (p / "serial.log").read_text(errors="replace").count("DESKTOP_READY") >= 2, "reboot", 45)
            q.key("f7")
            wait(lambda: screen_contains("Ziyou shell. Type help for commands."), "reopened shell")
            command_line("stat private")
            wait(lambda: screen_contains("700"), "mode persisted after reboot")
            print("Legacy migration, mode bits, access enforcement and reboot persistence passed")
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    main()
