"""Verify the native loader rejects modified kernel bytes and manifests."""
import hashlib
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    image = (ROOT / "build/ziy-native.iso").read_bytes()
    loader = (ROOT / "build/native-esp/EFI/BOOT/BOOTX64.EFI").read_bytes()
    manifest = (ROOT / "build/native-trust/kernel.manifest").read_bytes()
    if len(manifest) != 120 or manifest[:8] != b"ZIYKERN1":
        raise AssertionError("Invalid build manifest")
    loader_at = image.find(loader)
    manifest_at = loader.find(manifest)
    if loader_at < 0 or manifest_at < 0:
        raise AssertionError("Loader or manifest not found in build output")
    size = struct.unpack_from("<Q", manifest, 16)[0]
    start = 0
    while True:
        kernel_at = loader.find(b"\x7fELF\x02\x01\x01", start)
        if kernel_at < 0:
            raise AssertionError("Signed kernel not found in loader")
        if hashlib.sha256(loader[kernel_at:kernel_at + size]).digest() == manifest[24:56]:
            break
        start = kernel_at + 1
    with tempfile.TemporaryDirectory(prefix="zi-boot-security-") as temporary:
        folder = Path(temporary)
        shutil.copyfile(firmware / "edk2-x86_64-code.fd", folder / "code.fd")
        for label, offset in (("kernel", kernel_at + 64), ("manifest", manifest_at + 60)):
            modified = bytearray(image)
            modified[loader_at + offset] ^= 1
            (folder / "boot.iso").write_bytes(modified)
            del modified
            shutil.copyfile(firmware / "edk2-i386-vars.fd", folder / "vars.fd")
            log = folder / "serial.log"
            log.unlink(missing_ok=True)
            command = [qemu, "-machine", "pc", "-m", "128M", "-display", "none",
                       "-serial", "file:serial.log", "-no-reboot", "-boot", "d",
                       "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                       "-drive", "if=pflash,format=raw,file=vars.fd",
                       "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso"]
            process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            try:
                deadline = time.monotonic() + 60
                while time.monotonic() < deadline and process.poll() is None:
                    output = log.read_text(errors="replace") if log.exists() else ""
                    if "kernel authentication failed" in output:
                        if "x86-64 kernel entered" in output:
                            raise AssertionError(output)
                        break
                    time.sleep(.1)
                else:
                    raise AssertionError(f"Tampered {label} was not rejected:\n{output}")
            finally:
                process.terminate()
                process.wait(timeout=5)
    print("Native loader rejected tampered kernel and manifest")


if __name__ == "__main__":
    main()
