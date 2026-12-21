"""Exercise file, ZIP and terminal workflows in a disposable BIOS guest."""
import io
import os
from pathlib import Path
import re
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
            q.key("a")
            offset = 1 + 6 * 33
            def saved_places():
                index = data(b"zi-places")
                return index if index and index[offset+1:offset+5] == b"work" else None
            places = wait_for(saved_places, "folder bookmark and recent file")
            assert places[2:2+14] == b"work/notes.txt", places[:20]
            q.key("ret")  # Open the bookmarked folder.
            q.key("v")
            q.key("ret")  # Open the recent file.
            wait_for(lambda: screen_text(106, 63, "work/notes.txt"), "recent file opened")
            q.key("esc")
            q.key("i")
            wait_for(lambda: screen_text(106, 64, "Data storage"), "storage analyzer")
            q.key("esc")
            q.key("e")  # Open a terminal in the current folder.
            wait_for(lambda: screen_text(196, 129, "Shell"), "terminal from Files", 8)
            q.type_text("echo here > here")
            q.key("ret")
            wait_for(lambda: data(b"work/here") == b"here\n", "terminal working directory")
            q.type_text("rm here")
            q.key("ret")
            wait_for(lambda: data(b"work/here") is None, "remove terminal test file")
            q.key("f1")
            q.key("z")
            q.key("ret")
            packed = wait_for(lambda: data(b"work/notes.txt.zip"), "ZIP creation")
            with zipfile.ZipFile(io.BytesIO(packed)) as archive:
                assert archive.read("notes.txt") == b"hellohellohello"
                assert archive.getinfo("notes.txt").compress_type == zipfile.ZIP_DEFLATED
            # The recent-files index occupies the former recovery slot.
            q.key("delete")
            q.key("ret")
            wait_for(lambda: data(b"work/notes.txt") is None, "move to Trash")
            q.key("ret")
            q.key("a")
            wait_for(lambda: data(b"work/notes.txt") == b"hellohellohello", "ZIP extraction")
            q.key("esc")
            q.key("ctrl", "c")
            q.key("ctrl", "v")
            wait_for(lambda: data(b"work/copy-notes.txt") is not None or
                     data(b"work/copy-notes.txt.zip") is not None, "file copy")
            copied = b"work/copy-notes.txt" if data(b"work/copy-notes.txt") is not None else b"work/copy-notes.txt.zip"
            q.key("u")
            wait_for(lambda: data(copied) is None, "undo file copy")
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
            q.key("ctrl", "a")
            q.type_text("first")
            q.key("ctrl", "a")
            q.key("ctrl", "c")
            q.type_text("second")
            q.key("ctrl", "a")
            q.key("ctrl", "c")
            q.key("meta_l", "s")
            q.type_text("clipboard")
            q.key("ret")
            wait_for(lambda: screen_text(172, 108, "Clipboard history"), "clipboard history")
            q.key("down")
            q.key("ret")
            q.type_text("echo ")
            q.key("ctrl", "v")
            q.type_text(" > clipnote")
            q.key("ret")
            wait_for(lambda: data(b"clipnote") == b"first\n", "clipboard history selection")
            q.key("f3")
            q.key("f5")
            wait_for(lambda: screen_text(176, 99, "Tasks"), "Tasks")
            for _ in range(3):
                q.key("down")
            q.key("ret")
            wait_for(lambda: screen_text(184, 131, "Force close this task?"), "force-close confirmation")
            q.key("ret")
            time.sleep(1)
            q.key("f3")
            wait_for(lambda: (p / "serial.log").read_text(errors="replace").count("ZIYOU: OPEN Clock") == 2,
                     "reopen closed Clock")
            q.key("f4")
            q.key("4")
            q.key("3")
            wait_for(lambda: (data(b"prefs") or b"\0" * 8)[5] == 1, "resource indicator setting")
            wait_for(lambda: re.fullmatch(r"C\d{1,3}% R\d{1,3}%", read_text(q.screen(p / "screen.ppm"), 440, 456, 13)),
                     "CPU and RAM indicator", 10)
            q.key("f1")
            q.key("e")
            wait_for(lambda: screen_text(416, 159, "Tab 3"), "terminal opens another tab")
            wait_for(lambda: screen_text(206, 407, "/data/work$"), "new tab working directory")
            print("Folders, places, storage, ZIP, Trash, terminal tabs, tasks and resources passed")
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    main()
