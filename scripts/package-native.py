"""Package the native UEFI ISO with its SHA-256 checksum."""
import hashlib
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]


def main():
    name = "ziy-native.iso"
    image = (ROOT / "build" / name).read_bytes()
    checksum = hashlib.sha256(image).hexdigest()
    output = ROOT / "dist/ziy-native.zip"
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "w", compression=ZIP_DEFLATED, compresslevel=9) as archive:
        for filename, data in ((name, image), (name + ".sha256", f"{checksum}  {name}\n".encode())):
            info = ZipInfo(filename, (1980, 1, 1, 0, 0, 0))
            info.compress_type = ZIP_DEFLATED
            archive.writestr(info, data, compresslevel=9)
    print(f"Packaged {output} with image SHA256 {checksum}")


if __name__ == "__main__":
    main()
