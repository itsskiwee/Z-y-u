"""Package the built boot image for distribution."""
import hashlib
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]
IMAGE = ROOT / "build/ziy-boot.img"
OUTPUT = ROOT / "dist/ziy-boot.zip"


def main():
    image = IMAGE.read_bytes()
    checksum = hashlib.sha256(image).hexdigest()
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(OUTPUT, "w", compression=ZIP_DEFLATED, compresslevel=9) as archive:
        for name, data in (
            ("ziy-boot.img", image),
            ("ziy-boot.img.sha256", f"{checksum}  ziy-boot.img\n".encode()),
        ):
            entry = ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            entry.compress_type = ZIP_DEFLATED
            archive.writestr(entry, data, compresslevel=9)
    print(f"Packaged {OUTPUT} with image SHA256 {checksum}")


if __name__ == "__main__":
    main()
