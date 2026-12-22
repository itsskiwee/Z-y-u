"""Verify the native UEFI loader rejects rollback and insecure firmware."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
TOOLCHAIN = "+1.99.0-x86_64-pc-windows-gnu"
KERNEL = ROOT / "target/native-kernel/x86_64-unknown-none/release/zi-native-kernel"


def main():
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu or not KERNEL.exists():
        raise SystemExit("QEMU and the default native kernel build are required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    with tempfile.TemporaryDirectory(prefix="zi-trust-") as temporary:
        folder = Path(temporary)
        key, public, manifest = (folder / name for name in ("key.pem", "public.bin", "manifest.bin"))
        signer = str(ROOT / "scripts/sign-artifact.py")
        subprocess.run([sys.executable, signer, "keygen", str(key)], check=True)
        subprocess.run([sys.executable, signer, "sign", str(KERNEL), "--key", str(key),
                        "--public-key", str(public), "--manifest", str(manifest),
                        "--kind", "kernel", "--version", "1"], check=True)
        env = os.environ.copy()
        env["RUSTFLAGS"] = '--cfg curve25519_dalek_backend="serial"'
        env.update(ZI_NATIVE_KERNEL=str(KERNEL), ZI_BOOT_PUBLIC_KEY=str(public),
                   ZI_BOOT_MANIFEST=str(manifest))
        target = folder / "target"
        loader = target / "x86_64-unknown-uefi/release/zi-native-loader.efi"
        for name, floor, secure, expected in (
            ("rollback", "2", "0", b"kernel authentication failed"),
            ("secure-boot", "1", "1", b"firmware Secure Boot required"),
        ):
            env.update(ZI_BOOT_MIN_VERSION=floor, ZI_BOOT_REQUIRE_SECURE=secure)
            subprocess.run(["cargo", TOOLCHAIN, "rustc", "--manifest-path", "native/loader/Cargo.toml",
                            "--target", "x86_64-unknown-uefi", "--target-dir", str(target),
                            "--release", "--locked", "--", "-C", "link-arg=/timestamp:0",
                            "-C", "link-arg=/debug:none"], cwd=ROOT, env=env, check=True)
            subprocess.run([sys.executable, str(ROOT / "scripts/pack-iso.py"), "--loader", str(loader),
                            "--output", str(folder / "boot.iso")], check=True)
            shutil.copyfile(firmware / "edk2-x86_64-code.fd", folder / "code.fd")
            shutil.copyfile(firmware / "edk2-i386-vars.fd", folder / "vars.fd")
            log = folder / "serial.log"
            log.unlink(missing_ok=True)
            command = [qemu, "-machine", "pc", "-m", "128M", "-display", "none", "-no-reboot",
                       "-serial", "file:serial.log", "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                       "-drive", "if=pflash,format=raw,file=vars.fd", "-boot", "d",
                       "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso"]
            process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            try:
                deadline = time.monotonic() + 60
                output = b""
                while time.monotonic() < deadline and process.poll() is None:
                    output = log.read_bytes() if log.exists() else b""
                    if b"ZIYOU native: x86-64 kernel entered" in output:
                        raise AssertionError(f"{name}: untrusted kernel was entered")
                    if expected in output:
                        break
                    time.sleep(.1)
                else:
                    raise AssertionError(f"{name}: expected rejection not observed: {output!r}")
                print(f"Native loader rejected {name}")
            finally:
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=10)


if __name__ == "__main__":
    main()
