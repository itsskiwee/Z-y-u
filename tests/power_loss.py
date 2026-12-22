"""Verify data-volume recovery at interrupted write boundaries in QEMU."""
from contextlib import contextmanager
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

from boot import Qmp, has_text
from desktop import file_from_data

ROOT = Path(__file__).resolve().parents[1]


def wait(check, description, timeout=45):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(.2)
    raise AssertionError(f"Timed out: {description}")


def content(image, name):
    try:
        return file_from_data(image, name)
    except AssertionError:
        return None


@contextmanager
def guest(folder, image):
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    log = folder / "serial.log"
    log.unlink(missing_ok=True)
    command = [qemu, "-machine", "pc", "-cpu", "qemu64,+rdrand", "-m", "16M",
               "-vga", "std", "-display", "none", "-no-shutdown", "-serial", "file:serial.log",
               "-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off", "-drive",
               "file=boot.img,format=raw,if=ide,index=0,snapshot=on", "-drive",
               f"file={image.name},format=raw,if=ide,index=1,snapshot=off"]
    process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                               creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    try:
        qmp = Qmp(port, process)
        wait(lambda: log.exists() and "DESKTOP_READY" in log.read_text(errors="replace"), "boot")
        qmp.key("f7")

        def shell_ready():
            screen = qmp.screen(folder / "screen.ppm")
            return any(has_text(screen, 204, y, "Ziyou shell. Type help for commands.")
                       for y in range(159, 384, 16))

        wait(shell_ready, "shell")

        def command_line(text):
            qmp.type_text(text)
            qmp.key("ret")

        yield command_line
    finally:
        process.terminate()
        process.wait(timeout=5)


def main():
    with tempfile.TemporaryDirectory(prefix="zi-power-loss-") as temporary:
        folder = Path(temporary)
        shutil.copyfile(ROOT / "build/ziy-boot.img", folder / "boot.img")
        image = folder / "data.img"
        subprocess.run([sys.executable, str(ROOT / "scripts/init-data.py"), str(image)], check=True)
        with guest(folder, image) as command:
            command("echo old > sample")
            wait(lambda: content(image, b"sample") == b"old\n", "initial write")
            old = image.read_bytes()
            command("echo new > sample")
            wait(lambda: content(image, b"sample") == b"new\n", "replacement write")
        new = image.read_bytes()
        directories = [new[:512], new[512:1024]]
        latest = max(range(2), key=lambda i: int.from_bytes(directories[i][8:12], "little"))
        directory = directories[latest]
        slot = next(i for i in range(12) if directory[28 + i * 40:60 + i * 40].split(b"\0", 1)[0] == b"sample")
        bank = directory[62 + slot * 40] & 1
        start = (2 + 16 * slot + 8 * bank) * 512
        unpublished = bytearray(old)
        unpublished[start:start + 4096] = new[start:start + 4096]
        torn = bytearray(new)
        torn[latest * 512 + 100] ^= 0x80  # invalidate the new directory checksum
        for label, raw, expected in (("unpublished", unpublished, b"old\n"),
                                     ("torn directory", torn, b"old\n"),
                                     ("published", new, b"new\n")):
            case = folder / "case.img"
            case.write_bytes(raw)
            with guest(folder, case) as command:
                command("cat sample > recovered")
                wait(lambda: content(case, b"recovered") == expected, label)
        print("Unpublished data, torn metadata and committed write recovery passed")


if __name__ == "__main__":
    main()
