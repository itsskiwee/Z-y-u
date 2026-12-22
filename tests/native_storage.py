"""Exercise native FAT32 and optional GGUF inference on disposable disks."""
import os
import argparse
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def boot(folder, expected, controller, cpu="qemu64,+nx", require_avx=False):
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise RuntimeError("qemu-system-x86_64 is required")
    log = folder / "serial.log"
    log.unlink(missing_ok=True)
    command = [qemu, "-machine", "pc", "-cpu", cpu, "-m", "128M",
               "-display", "none", "-serial", "file:serial.log", "-no-reboot",
               "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
               "-drive", "if=pflash,format=raw,file=vars.fd",
               "-boot", "d", "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso"]
    if controller == "ATA":
        command += ["-drive", "if=ide,index=3,format=raw,file=data.img,cache=writeback"]
    elif controller == "AHCI":
        command += ["-device", "ich9-ahci,id=ahci", "-drive", "if=none,id=data,format=raw,file=data.img",
                    "-device", "ide-hd,drive=data,bus=ahci.0"]
    elif controller == "NVMe":
        command += ["-drive", "if=none,id=data,format=raw,file=data.img",
                    "-device", "nvme,drive=data,serial=ZIYOU_TEST"]
    process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                               creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    try:
        deadline = time.monotonic() + 90
        output = ""
        while time.monotonic() < deadline and process.poll() is None:
            output = log.read_text(errors="replace") if log.exists() else ""
            if "ZIYOU native: READY" in output:
                if require_avx and "SIMD context switching enabled (AVX)" not in output:
                    raise AssertionError(f"AVX state was not enabled:\n{output}")
                if require_avx and "GGUF" in expected and "AVX2 tensor backend selected" not in output:
                    raise AssertionError(f"AVX2 tensor backend was not selected:\n{output}")
                for marker in (f"FAT32 data volume mounted on {controller}", expected, "application exited status=0"):
                    if marker not in output:
                        raise AssertionError(f"Missing {marker}:\n{output}")
                return
            time.sleep(.1)
        raise AssertionError(f"Native storage boot failed:\n{output}")
    finally:
        process.terminate()
        process.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--controller", choices=("ATA", "AHCI", "NVMe"))
    parser.add_argument("--inference", action="store_true", help="Run the inference example instead of the storage example")
    parser.add_argument("--cpu", default="qemu64,+nx", help="QEMU CPU model")
    parser.add_argument("--require-avx", action="store_true", help="Require the AVX context-switch path")
    args = parser.parse_args()
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    with tempfile.TemporaryDirectory(prefix="zi-native-storage-") as temp:
        folder = Path(temp)
        shutil.copyfile(ROOT / "build/ziy-native.iso", folder / "boot.iso")
        shutil.copyfile(firmware / "edk2-x86_64-code.fd", folder / "code.fd")
        shutil.copyfile(firmware / "edk2-i386-vars.fd", folder / "vars.fd")
        make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
        fixture = make_esp(b"test fixture")
        for controller in ((args.controller,) if args.controller else ("ATA", "AHCI", "NVMe")):
            (folder / "data.img").write_bytes(fixture)
            if args.inference:
                boot(folder, "GGUF quantized matrix-vector inference verified", controller, args.cpu, args.require_avx)
                print(f"Native {controller} GGUF inference and file mapping passed")
            else:
                boot(folder, "FAT32 streaming write and read verified", controller, args.cpu, args.require_avx)
                boot(folder, "persisted FAT32 file verified", controller, args.cpu, args.require_avx)
                print(f"Native {controller} FAT32 streaming, mappings and persistence passed")


if __name__ == "__main__":
    main()
