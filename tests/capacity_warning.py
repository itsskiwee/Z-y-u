"""Check the legacy desktop's low-storage warning on a disposable volume."""
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from zlib import crc32

from boot import Qmp, has_text

ROOT = Path(__file__).resolve().parents[1]


def main():
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    with tempfile.TemporaryDirectory(prefix="zi-capacity-") as temporary:
        folder = Path(temporary)
        shutil.copyfile(ROOT / "build/ziy-boot.img", folder / "boot.img")
        subprocess.run([sys.executable, str(ROOT / "scripts/init-data.py"), str(folder / "data.img")], check=True)
        image = bytearray((folder / "data.img").read_bytes())
        for copy in range(2):
            base = copy * 512
            for slot in range(10):
                name = f"file{slot}".encode()
                start = base + 28 + slot * 40
                image[start:start + len(name)] = name
            image[base + 508:base + 512] = crc32(image[base:base + 508]).to_bytes(4, "little")
        (folder / "data.img").write_bytes(image)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+rdrand", "-m", "16M", "-vga", "std",
                   "-display", "none", "-no-shutdown", "-serial", "file:serial.log", "-qmp",
                   f"tcp:127.0.0.1:{port},server=on,wait=off", "-drive",
                   "file=boot.img,format=raw,if=ide,index=0,snapshot=on", "-drive",
                   "file=data.img,format=raw,if=ide,index=1,snapshot=off"]
        process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            qmp = Qmp(port, process)
            deadline = time.monotonic() + 60
            while time.monotonic() < deadline:
                if has_text(qmp.screen(folder / "screen.ppm"), 492, 8, "Low storage space"):
                    print("Low-storage warning passed")
                    return
                time.sleep(.25)
            raise AssertionError("Low-storage warning did not appear")
        finally:
            process.terminate()
            process.wait(timeout=5)


if __name__ == "__main__":
    main()
