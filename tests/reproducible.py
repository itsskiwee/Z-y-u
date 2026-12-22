"""Compare independently linked UEFI loaders using the same build inputs."""
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TOOLCHAIN = "+1.99.0-x86_64-pc-windows-gnu"


def check_pe(data):
    assert data[:2] == b"MZ", "missing DOS header"
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    assert data[pe:pe + 4] == b"PE\0\0", "missing PE header"
    assert struct.unpack_from("<I", data, pe + 8)[0] == 0, "nonzero PE timestamp"


def main():
    env = os.environ.copy()
    env.pop("RUSTFLAGS", None)
    env["ZI_BOOT_IMAGE"] = str(ROOT / "build/ziy-boot.img")
    env["ZI_NATIVE_KERNEL"] = str(
        ROOT / "target/native-kernel/x86_64-unknown-none/release/zi-native-kernel"
    )
    with tempfile.TemporaryDirectory(prefix="zi-repro-") as temporary:
        for manifest, binary in (
            ("uefi-loader/Cargo.toml", "zi-uefi-loader"),
            ("native/loader/Cargo.toml", "zi-native-loader"),
        ):
            hashes = []
            for attempt in range(2):
                target = Path(temporary) / binary / str(attempt)
                subprocess.run(
                    ["cargo", TOOLCHAIN, "rustc", "--manifest-path", manifest,
                     "--target", "x86_64-unknown-uefi", "--target-dir", str(target),
                     "--release", "--locked", "--", "-C", "link-arg=/timestamp:0",
                     "-C", "link-arg=/debug:none"],
                    cwd=ROOT, env=env, check=True,
                )
                data = (target / "x86_64-unknown-uefi/release" / (binary + ".efi")).read_bytes()
                check_pe(data)
                hashes.append(hashlib.sha256(data).hexdigest())
            assert hashes[0] == hashes[1], f"{binary} differs between clean builds"
            print(f"{binary} reproduced {hashes[0]}")


if __name__ == "__main__":
    main()
