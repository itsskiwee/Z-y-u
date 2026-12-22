"""Exercise calendar, file workflows and settings in QEMU."""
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


def main():
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    with tempfile.TemporaryDirectory(prefix="zi-desktop-features-") as temporary:
        temp = Path(temporary)
        shutil.copyfile(ROOT / "build/ziy-boot.img", temp / "boot.img")
        subprocess.run([sys.executable, str(ROOT / "scripts/init-data.py"), str(temp / "data.img")], check=True)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+rdrand", "-m", "16M", "-vga", "std",
                   "-display", "none", "-no-shutdown", "-serial", "file:serial.log", "-qmp",
                   f"tcp:127.0.0.1:{port},server=on,wait=off", "-drive",
                   "file=boot.img,format=raw,if=ide,index=0,snapshot=on", "-drive",
                   "file=data.img,format=raw,if=ide,index=1,snapshot=off"]
        process = subprocess.Popen(command, cwd=temp, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            qmp = Qmp(port, process)

            def wait(check, description, timeout=30):
                deadline = time.monotonic() + timeout
                while time.monotonic() < deadline:
                    result = check()
                    if result:
                        return result
                    time.sleep(.2)
                raise AssertionError(f"Timed out: {description}")

            def screen(x, y, text):
                return has_text(qmp.screen(temp / "screen.ppm"), x, y, text)

            def data(name):
                try:
                    return file_from_data(temp / "data.img", name)
                except AssertionError:
                    return None

            wait(lambda: (temp / "serial.log").exists() and "DESKTOP_READY" in
                 (temp / "serial.log").read_text(errors="replace"), "boot", 45)
            qmp.key("f3")
            wait(lambda: screen(146, 97, "Clock and calendar"), "calendar")
            qmp.key("right")
            time.sleep(1)
            qmp.key("left")
            qmp.key("t")
            wait(lambda: screen(219, 303, "Today"), "calendar navigation")
            qmp.key("f1")
            wait(lambda: screen(100, 39, "Files"), "Files")
            qmp.key("n")
            qmp.type_text("notes.txt")
            qmp.key("ret")
            qmp.type_text("alpha beta alpha")
            qmp.key("ctrl", "f")
            qmp.type_text("alpha")
            qmp.key("ret")
            wait(lambda: screen(106, 353, "Match found"), "find text")
            qmp.key("ctrl", "r")
            qmp.key("tab")
            qmp.type_text("omega")
            qmp.key("ret")
            qmp.key("ctrl", "s")
            wait(lambda: data(b"notes.txt") == b"omega beta omega", "replace and save")
            qmp.key("slash")
            qmp.type_text("notes")
            qmp.key("ret")
            qmp.key("s")
            qmp.key("p")
            wait(lambda: screen(106, 69, "File properties"), "file properties")
            qmp.key("esc")
            qmp.key("f4")
            qmp.key("h")
            wait(lambda: screen(165, 110, "Hardware information"), "hardware information")
            qmp.key("right")
            qmp.key("esc")
            qmp.key("l")
            wait(lambda: screen(165, 110, "System log"), "system log")
            qmp.key("esc")
            qmp.key("4")
            qmp.key("s")
            qmp.key("3")
            wait(lambda: data(b"zi-startup") == b"\x04", "save startup selection")
            qmp.key("esc")
            qmp.key("b")
            qmp.key("e")
            wait(lambda: (data(b"zi-settings-backup") or b"").startswith(b"ZIPREF01"), "export settings")
            qmp.key("esc")
            qmp.key("s")
            qmp.key("3")
            wait(lambda: data(b"zi-startup") == b"\x00", "change startup selection")
            qmp.key("esc")
            qmp.key("b")
            qmp.key("i")
            qmp.key("y")
            wait(lambda: data(b"zi-startup") == b"\x04", "restore settings")
            qmp.call("system_reset")
            wait(lambda: (temp / "serial.log").read_text(errors="replace").count("ZIYOU: OPEN Clock") >= 2,
                 "startup application after reboot", 45)
            print("Calendar, files, text editing, startup and settings backup passed")
        finally:
            process.terminate()
            process.wait(timeout=5)


if __name__ == "__main__":
    main()
