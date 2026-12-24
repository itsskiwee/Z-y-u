"""Verify a guest ACPI S5 shutdown after a persisted FAT32 write in QEMU."""
import argparse
import os
from pathlib import Path
import runpy
import shutil
import socket
import subprocess
import tempfile
import time

from native_desktop import Monitor, root_file, wait_for

ROOT = Path(__file__).resolve().parents[1]


def run(controller):
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    with tempfile.TemporaryDirectory(prefix="zi-native-shutdown-") as temporary:
        folder = Path(temporary)
        for name, source in (("code.fd", firmware / "edk2-x86_64-code.fd"),
                             ("vars.fd", firmware / "edk2-i386-vars.fd"),
                             ("boot.iso", ROOT / "build/ziy-native.iso")):
            shutil.copyfile(source, folder / name)
        make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
        fixture = bytes(i % 251 for i in range(12000))
        (folder / "data.img").write_bytes(make_esp(fixture))
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+nx", "-m", "128M",
                   "-display", "none", "-serial", "file:serial.log", "-no-reboot",
                   "-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off",
                   "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                   "-drive", "if=pflash,format=raw,file=vars.fd", "-boot", "d",
                   "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso"]
        if controller == "ATA":
            command += ["-drive", "if=ide,index=3,format=raw,file=data.img,cache=writeback"]
        elif controller == "AHCI":
            command += ["-device", "ich9-ahci,id=ahci", "-drive", "if=none,id=data,format=raw,file=data.img",
                        "-device", "ide-hd,drive=data,bus=ahci.0"]
        elif controller == "USB":
            command += ["-device", "piix3-usb-uhci,id=uhci", "-drive", "if=none,id=data,format=raw,file=data.img",
                        "-device", "usb-storage,bus=uhci.0,port=1,drive=data"]
        else:
            command += ["-drive", "if=none,id=data,format=raw,file=data.img",
                        "-device", "nvme,drive=data,serial=ZIYOU_SHUTDOWN"]
        process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        monitor = None
        try:
            monitor = Monitor(port, process, time.monotonic() + 10, folder)
            log = folder / "serial.log"
            wait_for(log, "ZIYOU native: DESKTOP_READY", process, 60)
            wait_for(log, "ZIYOU native: ACPI S5 available", process, 5)
            monitor.key("f7")
            wait_for(log, "ZIYOU native: VIEW Shell", process)
            for ch in "cp /efi/boot/bootx64.efi /power.bin":
                monitor.key({" ": "spc", "/": "slash", ".": "dot"}.get(ch, ch))
            monitor.key("ret")
            wait_for(log, "ZIYOU native: desktop file copied", process)
            for ch in "shutdown confirm":
                monitor.key("spc" if ch == " " else ch)
            monitor.key("ret")
            try:
                status = process.wait(timeout=15)
            except subprocess.TimeoutExpired as error:
                raise AssertionError(f"Guest did not power off:\n{log.read_text(errors='replace')}") from error
            output = log.read_text(errors="replace")
            if status or "storage synchronized, requesting ACPI S5" not in output:
                raise AssertionError(f"Unexpected shutdown status {status}:\n{output}")
            if root_file((folder / "data.img").read_bytes(), b"POWER   BIN") != fixture:
                raise AssertionError("FAT32 data did not persist across shutdown")
            print(f"Native {controller} ACPI S5 shutdown and FAT32 persistence passed")
        finally:
            if monitor:
                monitor.close()
            if process.poll() is None:
                process.terminate()
            process.communicate(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--controller", choices=("ATA", "AHCI", "NVMe", "USB"))
    args = parser.parse_args()
    for controller in ((args.controller,) if args.controller else ("ATA", "AHCI", "NVMe")):
        run(controller)


if __name__ == "__main__":
    main()
