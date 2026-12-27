"""Boot the hybrid image with x64 UEFI firmware in a disposable QEMU guest."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from boot import Qmp, has_text, read_text

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--firmware-dir", type=Path, default=os.environ.get("QEMU_FIRMWARE_DIR"))
    parser.add_argument("--bios", action="store_true", help="test legacy boot of the same image")
    parser.add_argument("--iso", action="store_true", help="boot the UEFI optical image without a boot hard disk")
    parser.add_argument("--no-data", action="store_true", help="omit the writable IDE data disk")
    parser.add_argument("--screenshot", type=Path, help="save the guest display for inspection")
    args = parser.parse_args()
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = args.firmware_dir or Path(qemu).resolve().parent.parent / "share/qemu"
    if args.bios and args.iso:
        parser.error("--bios and --iso cannot be combined")
    image = ROOT / ("build/ziy-uefi.iso" if args.iso else "build/ziy-hybrid.img")
    if not image.is_file():
        raise SystemExit("Build the hybrid image first")
    with tempfile.TemporaryDirectory(prefix="ziy-uefi-") as temporary:
        temp = Path(temporary)
        shutil.copyfile(image, temp / "boot.img")
        subprocess.run([os.sys.executable, str(ROOT / "scripts/init-data.py"), str(temp / "data.img")], check=True)
        import socket
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+rdrand", "-m", "128M",
                   "-vga", "std", "-display", "none", "-no-shutdown", "-boot", "d" if args.iso else "c",
                   "-netdev", "user,id=net0", "-device", "ne2k_isa,netdev=net0,iobase=0x300,irq=9",
                   "-serial", "file:serial.log", "-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off"]
        if not args.no_data:
            command += ["-drive", "file=data.img,format=raw,if=ide,index=1,snapshot=off"]
        command += (["-drive", "file=boot.img,format=raw,media=cdrom,if=ide,index=2"] if args.iso else
                    ["-drive", "file=boot.img,format=raw,if=ide,index=0,snapshot=on"])
        if not args.bios:
            shutil.copyfile(firmware / "edk2-x86_64-code.fd", temp / "code.fd")
            shutil.copyfile(firmware / "edk2-i386-vars.fd", temp / "vars.fd")
            command += ["-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                        "-drive", "if=pflash,format=raw,file=vars.fd"]
        process = subprocess.Popen(command, cwd=temp, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.PIPE, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            qmp = Qmp(port, process)
            log = ""
            deadline = time.monotonic() + 75
            while time.monotonic() < deadline and process.poll() is None:
                serial = temp / "serial.log"
                log = serial.read_text(errors="replace") if serial.exists() else ""
                if "ZIYOU: DESKTOP_READY" in log:
                    if not args.bios and "ZIYOU UEFI: entering kernel" not in log:
                        raise RuntimeError("Guest used BIOS instead of UEFI")
                    if args.no_data:
                        # An unavailable data volume must leave the desktop
                        # locked because its credential state is unknown.
                        shot = qmp.screen(temp / "screen.ppm")
                        if not (has_text(shot, 145, 150, "Desktop locked")
                                and has_text(shot, 145, 278, "Lock settings could not be read")):
                            raise RuntimeError("Desktop did not fail closed without a data volume")
                        qmp.key("f3")
                        shot = qmp.screen(temp / "screen.ppm")
                        if not has_text(shot, 145, 150, "Desktop locked") or "ZIYOU: OPEN Clock" in serial.read_text(errors="replace"):
                            raise RuntimeError("Desktop unlocked without a data volume")
                        if args.screenshot:
                            args.screenshot.write_bytes(shot)
                        print("Boot without a data volume failed closed as expected")
                        return
                    qmp.key("f3")
                    deadline2 = time.monotonic() + 10
                    while time.monotonic() < deadline2:
                        log = serial.read_text(errors="replace")
                        if "ZIYOU: OPEN Clock" in log:
                            shot = qmp.screen(temp / "screen.ppm")
                            if args.screenshot:
                                args.screenshot.write_bytes(shot)
                            if not shot.startswith(b"P6\n640 480\n255\n"):
                                raise RuntimeError(f"Unexpected guest display header {shot[:80]!r}")
                            if has_text(shot, 138, 69, "Clock"):
                                if args.iso:
                                    qmp.key("f7")
                                    qmp.type_text("ls /")
                                    qmp.key("ret")
                                    deadline3 = time.monotonic() + 10
                                    while time.monotonic() < deadline3:
                                        shot = qmp.screen(temp / "screen.ppm")
                                        if any(has_text(shot, 204, y, "desktop.elf") for y in (175, 191, 207)):
                                            break
                                        time.sleep(.3)
                                    else:
                                        rows = [read_text(shot, 204, y, 40) for y in range(159, 352, 16)]
                                        raise RuntimeError(f"Could not list the embedded boot archive: {rows}")
                                print(log)
                                print("Hybrid BIOS boot passed" if args.bios else "UEFI boot and desktop launch passed")
                                return
                        time.sleep(.2)
                    raise RuntimeError(f"Desktop did not launch Clock: {log}")
                time.sleep(.2)
            detail = process.stderr.read().decode(errors="replace") if process.poll() is not None else ""
            raise RuntimeError(f"Boot failed. Serial:\n{log}\n{detail}")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


if __name__ == "__main__":
    main()
