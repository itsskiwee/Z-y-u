"""Verify the administrator-only recovery console on a disposable QEMU disk."""
import os
from pathlib import Path
import runpy
import shutil
import socket
import subprocess
import tempfile
import threading
import time

from native_auth import fixture, PASSWORD
from native_desktop import Monitor, root_file

ROOT = Path(__file__).resolve().parents[1]


def main():
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    with tempfile.TemporaryDirectory(prefix="zi-recovery-test-") as temp:
        folder = Path(temp)
        accounts = folder / "accounts.bin"
        fixture(accounts)
        make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
        payload = b"recovery test payload"
        (folder / "data.img").write_bytes(make_esp(payload))
        subprocess.run([shutil.which("pwsh") or "powershell", "-NoProfile", "-File", str(ROOT / "scripts/build-native.ps1"),
                        "-Recovery", "-AccountsFile", str(accounts)], cwd=ROOT, check=True)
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

        def wait(marker, start=0, timeout=90):
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline and process.poll() is None:
                index = output.find(marker, start)
                if index >= 0:
                    return index + len(marker)
                time.sleep(.05)
            raise AssertionError(f"Missing {marker!r}: {output.decode(errors='replace')}")

        def send(line):
            for byte in line + b"\n":
                process.stdin.write(bytes([byte]))
                process.stdin.flush()
                time.sleep(.02)

        def type_command(monitor, line):
            for char in line:
                monitor.key({" ": "spc", "/": "slash", ".": "dot"}.get(char, char))
            monitor.key("ret")

        monitor = None
        try:
            monitor = Monitor(port, process, time.monotonic() + 10, folder)
            pos = wait(b"ZIYOU login\nUser: ")
            send(b"alice")
            pos = wait(b"Password: ", pos)
            send(PASSWORD)
            pos = wait(b"Authentication failed", pos)
            pos = wait(b"User: ", pos)
            send(b"root")
            pos = wait(b"Password: ", pos)
            send(PASSWORD)
            pos = wait(b"ZIYOU native: RECOVERY_READY", pos)
            wait(b"ZIYOU native: VIEW Recovery", pos)
            monitor.key("f1")
            monitor.key("esc")
            type_command(monitor, "cp /efi/boot/bootx64.efi /restored.efi")
            pos = wait(b"ZIYOU native: desktop file copied", pos)
            type_command(monitor, "rm /restored.efi")
            pos = wait(b"ZIYOU native: recovery command denied", pos)
            type_command(monitor, "shutdown confirm")
            process.wait(timeout=15)
            if root_file((folder / "data.img").read_bytes(), b"RESTOREDEFI") != payload:
                raise AssertionError("Recovery copy did not persist")
            if PASSWORD in output:
                raise AssertionError("Password was echoed")
            print("Native administrator-only recovery, restricted commands and persistent restore passed")
        finally:
            if monitor:
                monitor.close()
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)


if __name__ == "__main__":
    main()
