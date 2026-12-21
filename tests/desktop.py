"""Exercise desktop shortcuts and screenshot storage in a disposable BIOS guest."""
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import zlib

from boot import Qmp, has_text

ROOT = Path(__file__).resolve().parents[1]


def file_from_data(image, name):
    raw = image.read_bytes()
    dirs = [raw[:512], raw[512:1024]]
    valid = [d for d in dirs if d[:8] == b"AUNIFS01" and zlib.crc32(d[:508]) == int.from_bytes(d[508:], "little")]
    directory = max(valid, key=lambda d: int.from_bytes(d[8:12], "little"))
    for slot in range(12):
        record = directory[28 + slot * 40:68 + slot * 40]
        if record[:32].split(b"\0", 1)[0] == name:
            size = int.from_bytes(record[32:34], "little")
            start = (2 + 16 * slot + 8 * (record[34] & 1)) * 512
            return raw[start:start + size]
    raise AssertionError(f"Missing {name!r}")


def main():
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    with tempfile.TemporaryDirectory(prefix="ziy-desktop-") as temp:
        p = Path(temp)
        shutil.copyfile(ROOT / "build/ziy-boot.img", p / "boot.img")
        subprocess.run([sys.executable, str(ROOT / "scripts/init-data.py"), str(p / "data.img")], check=True)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+rdrand", "-m", "16M", "-vga", "std",
                   "-display", "none", "-no-shutdown", "-serial", "file:serial.log", "-qmp",
                   f"tcp:127.0.0.1:{port},server=on,wait=off", "-drive",
                   "file=boot.img,format=raw,if=ide,index=0,snapshot=on", "-drive",
                   "file=data.img,format=raw,if=ide,index=1,snapshot=off"]
        proc = subprocess.Popen(command, cwd=p, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            q = Qmp(port, proc)

            def expect(x, y, text, timeout=30):
                deadline = time.monotonic() + timeout
                while time.monotonic() < deadline:
                    if has_text(q.screen(p / "screen.ppm"), x, y, text):
                        return
                    time.sleep(.3)
                raise AssertionError(f"Missing {text!r} at {x}, {y}; serial: {(p/'serial.log').read_text(errors='replace')}")

            deadline = time.monotonic() + 45
            while time.monotonic() < deadline:
                if (p / "serial.log").exists() and "DESKTOP_READY" in (p / "serial.log").read_text(errors="replace"):
                    break
                time.sleep(.2)
            else:
                raise AssertionError("Guest failed to boot")
            q.key("meta_l", "s")
            expect(122, 90, "System search")
            q.type_text("clock")
            q.key("ret")
            expect(138, 69, "Clock")
            q.key("meta_l", "left")
            expect(8, 4, "Clock")
            q.key("meta_l", "up")
            expect(8, 4, "Clock")
            q.key("ctrl", "meta_l", "right")
            q.key("ctrl", "meta_l", "left")
            q.key("meta_l", "d")
            time.sleep(5)
            q.key("print")
            expect(15, 9, "data/shot01.png", 60)
            png = file_from_data(p / "data.img", b"shot01.png")
            assert png.startswith(b"\x89PNG\r\n\x1a\n")
            assert struct.unpack(">II", png[16:24]) == (640, 480)
            pos, compressed = 8, bytearray()
            while pos < len(png):
                size = int.from_bytes(png[pos:pos+4], "big")
                kind, body = png[pos+4:pos+8], png[pos+8:pos+8+size]
                assert zlib.crc32(kind + body) == int.from_bytes(png[pos+8+size:pos+12+size], "big")
                if kind == b"IDAT":
                    compressed.extend(body)
                pos += size + 12
            assert len(zlib.decompress(compressed)) == 321 * 480
            q.key("esc")
            q.key("meta_l", "e")
            expect(100, 39, "Files")
            print("Search, tiling, desktops, screenshot PNG and Files passed")
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    main()
