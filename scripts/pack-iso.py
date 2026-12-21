"""Create an ISO 9660 image with a UEFI El Torito boot partition."""
import argparse
from pathlib import Path
import runpy
import struct

ROOT = Path(__file__).resolve().parents[1]
BLOCK = 2048
CATALOG = 22
README = 23
ESP = 24


def both16(buf, offset, value):
    struct.pack_into("<H", buf, offset, value)
    struct.pack_into(">H", buf, offset + 2, value)


def both32(buf, offset, value):
    struct.pack_into("<I", buf, offset, value)
    struct.pack_into(">I", buf, offset + 4, value)


def directory_record(name, block, size, directory=False):
    length = 33 + len(name) + (len(name) % 2 == 0)
    record = bytearray(length)
    record[0] = length
    both32(record, 2, block)
    both32(record, 10, size)
    record[18:25] = bytes((126, 12, 21, 0, 0, 0, 0))
    record[25] = 2 if directory else 0
    both16(record, 28, 1)
    record[32] = len(name)
    record[33:33 + len(name)] = name
    return record


def make_iso(loader):
    esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"](loader)
    # In an El Torito image the FAT volume begins at its own sector zero.
    struct.pack_into("<I", esp, 28, 0)
    struct.pack_into("<I", esp, 6 * 512 + 28, 0)
    blocks = ESP + (len(esp) + BLOCK - 1) // BLOCK
    image = bytearray(blocks * BLOCK)

    pvd = memoryview(image)[16 * BLOCK:17 * BLOCK]
    pvd[:7] = b"\x01CD001\x01"
    pvd[8:40] = b"ZIYOU".ljust(32, b" ")
    pvd[40:72] = b"ZIYOU".ljust(32, b" ")
    both32(pvd, 80, blocks)
    both16(pvd, 120, 1); both16(pvd, 124, 1); both16(pvd, 128, BLOCK)
    both32(pvd, 132, 10)
    struct.pack_into("<I", pvd, 140, 19)
    struct.pack_into(">I", pvd, 148, 20)
    pvd[156:190] = directory_record(b"\0", 21, BLOCK, True)
    pvd[190:813] = b" " * (813 - 190)
    for pos in (813, 830, 847, 864):
        pvd[pos:pos + 17] = b"2026122100000000\0"
    pvd[881] = 1

    boot = memoryview(image)[17 * BLOCK:18 * BLOCK]
    boot[:7] = b"\x00CD001\x01"
    boot[7:39] = b"EL TORITO SPECIFICATION".ljust(32, b"\0")
    struct.pack_into("<I", boot, 71, CATALOG)
    image[18 * BLOCK:18 * BLOCK + 7] = b"\xffCD001\x01"
    for block, endian in ((19, "<"), (20, ">")):
        table = memoryview(image)[block * BLOCK:(block + 1) * BLOCK]
        table[0:2] = b"\x01\x00"
        struct.pack_into(endian + "IH", table, 2, 21, 1)
    readme = b"ZIYOU UEFI boot media. Use an x64 UEFI virtual machine with VGA and IDE support.\r\n"
    records = (directory_record(b"\0", 21, BLOCK, True),
               directory_record(b"\1", 21, BLOCK, True),
               directory_record(b"BOOT.CAT;1", CATALOG, BLOCK),
               directory_record(b"README.TXT;1", README, len(readme)),
               directory_record(b"EFIBOOT.IMG;1", ESP, len(esp)))
    root = b"".join(records)
    image[21 * BLOCK:21 * BLOCK + len(root)] = root
    image[README * BLOCK:README * BLOCK + len(readme)] = readme

    catalog = memoryview(image)[CATALOG * BLOCK:(CATALOG + 1) * BLOCK]
    catalog[0:2] = b"\x01\xef"
    catalog[4:28] = b"ZIYOU UEFI".ljust(24, b" ")
    catalog[30:32] = b"\x55\xaa"
    checksum = sum(struct.unpack_from("<16H", catalog))
    struct.pack_into("<H", catalog, 28, (-checksum) & 0xffff)
    catalog[32] = 0x88  # bootable, no emulation
    struct.pack_into("<H", catalog, 38, 0)  # EFI uses the remaining image
    struct.pack_into("<I", catalog, 40, ESP)
    image[ESP * BLOCK:ESP * BLOCK + len(esp)] = esp
    return image


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--loader", type=Path, default=ROOT / "uefi-loader/target/x86_64-unknown-uefi/release/zi-uefi-loader.efi")
    p.add_argument("--output", type=Path, default=ROOT / "build/ziy-uefi.iso")
    args = p.parse_args()
    image = make_iso(args.loader.read_bytes())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(image)
    print(f"Wrote {args.output} ({len(image)} bytes)")


if __name__ == "__main__":
    main()
