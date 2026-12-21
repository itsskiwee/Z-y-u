"""Exercise file, ZIP and terminal workflows in a disposable BIOS guest."""
import io
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import zipfile

from boot import Qmp, has_text, read_text
from desktop import file_from_data

ROOT = Path(__file__).resolve().parents[1]


def main():
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    with tempfile.TemporaryDirectory(prefix="zi-workflows-") as temp:
        p = Path(temp)
        shutil.copyfile(ROOT / "build/ziy-boot.img", p / "boot.img")
        subprocess.run([sys.executable, str(ROOT / "scripts/init-data.py"), str(p / "data.img")], check=True)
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

            def wait_for(check, description, timeout=25):
                end = time.monotonic() + timeout
                while time.monotonic() < end:
                    result = check()
                    if result:
                        return result
                    time.sleep(.3)
                shot = q.screen(p / "screen.ppm")
                raise AssertionError(f"Timed out: {description}. Status: {read_text(shot, 106, 353, 40)!r}. "
                                     f"Serial: {(p/'serial.log').read_text(errors='replace')}")

            def screen_text(x, y, text):
                return has_text(q.screen(p / "screen.ppm"), x, y, text)

            def data(name):
                try:
                    return file_from_data(p / "data.img", name)
                except AssertionError:
                    return None

            wait_for(lambda: (p / "serial.log").exists() and "DESKTOP_READY" in
                     (p / "serial.log").read_text(errors="replace"), "boot", 45)
            q.key("f1")
            wait_for(lambda: screen_text(100, 39, "Files"), "Files")
            q.key("f")
            q.type_text("work")
            q.key("ret")
            wait_for(lambda: data(b"work") is not None, "folder creation")
            q.key("ret")
            q.key("n")
            q.type_text("notes.txt")
            q.key("ret")
            q.type_text("hellohellohello")
            q.key("ctrl", "s")
            wait_for(lambda: data(b"work/notes.txt") == b"hellohellohello", "nested file save")
            q.key("z")
            q.key("ret")
            packed = wait_for(lambda: data(b"work/notes.txt.zip"), "ZIP creation")
            with zipfile.ZipFile(io.BytesIO(packed)) as archive:
                assert archive.read("notes.txt") == b"hellohellohello"
                assert archive.getinfo("notes.txt").compress_type == zipfile.ZIP_DEFLATED
            # The archive reuses the recovery file's earlier directory slot.
            q.key("down")
            q.key("delete")
            q.key("ret")
            wait_for(lambda: data(b"work/notes.txt") is None, "move to Trash")
            q.key("ret")
            q.key("a")
            wait_for(lambda: data(b"work/notes.txt") == b"hellohellohello", "ZIP extraction")
            q.key("esc")
            q.key("f7")
            wait_for(lambda: screen_text(204, 159, "Ziyou shell. Type help for commands."), "Shell")
            q.type_text("ec")
            q.key("tab")
            q.type_text("one")
            q.key("ret")
            q.key("ctrl", "n")
            q.type_text("echo second > tabnote")
            q.key("ret")
            wait_for(lambda: data(b"tabnote") == b"second\n", "second terminal tab")
            q.key("ctrl", "j")
            q.key("ctrl", "k")
            q.type_text("echo")
            q.key("ret")
            print("Folders, ZIP compression and extraction, Trash and terminal tabs passed")
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    main()
