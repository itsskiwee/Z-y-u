"""Check the optional UHCI controller with disposable QEMU USB devices."""
import os
from pathlib import Path
import runpy
import shutil
import socket
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    Monitor = runpy.run_path(str(ROOT / "tests/native_desktop.py"))["Monitor"]
    with tempfile.TemporaryDirectory(prefix="zi-native-usb-") as temp:
        folder = Path(temp)
        for name, source in (("code.fd", firmware / "edk2-x86_64-code.fd"),
                             ("vars.fd", firmware / "edk2-i386-vars.fd"),
                             ("boot.iso", ROOT / "build/ziy-native.iso")):
            shutil.copyfile(source, folder / name)
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        # Disable the competing PS/2 keyboard so QEMU routes key injection
        # to the USB HID device under test.
        command = [qemu, "-machine", "pc,usb=off,i8042=off", "-cpu", "qemu64,+nx", "-m", "128M",
                   "-display", "none", "-serial", "file:serial.log", "-no-reboot",
                   "-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off",
                   "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                   "-drive", "if=pflash,format=raw,file=vars.fd", "-boot", "d",
                   "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso",
                   "-device", "piix3-usb-uhci,id=uhci", "-device", "usb-kbd,bus=uhci.0,port=1",
                   "-device", "usb-mouse,bus=uhci.0,port=2"]
        process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            deadline = time.monotonic() + 60
            monitor = Monitor(port, process, deadline, folder)
            log = ""
            while time.monotonic() < deadline and process.poll() is None:
                if (folder / "serial.log").exists():
                    log = (folder / "serial.log").read_text(errors="replace")
                if "ZIYOU native: DESKTOP_READY" in log:
                    for marker in ("USB keyboard configured", "USB mouse configured"):
                        if marker not in log:
                            raise AssertionError(f"Missing {marker}:\n{log}")
                    monitor.key("f2")
                    monitor.command("human-monitor-command", {"command-line": "mouse_move 20 10"})
                    for _ in range(100):
                        log = (folder / "serial.log").read_text(errors="replace")
                        if all(marker in log for marker in (
                            "USB keyboard input received", "USB mouse input received", "VIEW Calculator"
                        )):
                            print("Native UHCI keyboard and mouse enumeration and input passed")
                            monitor.close()
                            return
                        time.sleep(.1)
                    raise AssertionError(f"USB input was not received:\n{log}")
                time.sleep(.1)
            error = process.stderr.read().decode(errors="replace") if process.poll() is not None else ""
            raise RuntimeError(f"USB boot timed out or exited:\n{log}\n{error}")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


if __name__ == "__main__":
    main()
