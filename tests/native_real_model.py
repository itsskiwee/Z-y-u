"""Run the native decoder against the pinned stories260K GGUF on a disposable disk."""
import argparse
import hashlib
import os
from pathlib import Path
import runpy
import shutil
import struct
import tempfile

from native_storage import boot

ROOT = Path(__file__).resolve().parents[1]
SHA256 = "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--cpu", default="qemu64,+nx")
    parser.add_argument("--require-avx", action="store_true")
    args = parser.parse_args()
    data = args.model.read_bytes()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit("Expected the pinned stories260K GGUF checksum")
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    with tempfile.TemporaryDirectory(prefix="zi-real-model-") as temp:
        folder = Path(temp)
        for name, src in (("boot.iso", ROOT / "build/ziy-native.iso"),
                          ("code.fd", firmware / "edk2-x86_64-code.fd"),
                          ("vars.fd", firmware / "edk2-i386-vars.fd")):
            shutil.copyfile(src, folder / name)
        make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
        image = make_esp(data)
        # Move the fixture file's directory entry to the FAT32 root.
        reserved = struct.unpack_from("<H", image, 14)[0]
        fat_sectors = struct.unpack_from("<I", image, 36)[0]
        data_start = reserved + image[16] * fat_sectors
        root = data_start * 512
        entry = (data_start + 2) * 512 + 2 * 32
        image[root:root + 32] = image[entry:entry + 32]
        image[root:root + 11] = b"MODEL   BIN"
        (folder / "data.img").write_bytes(image)
        output = boot(folder, "real GGUF token generation verified", "ATA",
                      args.cpu, args.require_avx, timeout=240)
        if ", there" not in output:
            raise AssertionError(f"Unexpected generated text:\n{output}")
    print("Native stories260K GGUF tokenization and generation passed")


if __name__ == "__main__":
    main()
