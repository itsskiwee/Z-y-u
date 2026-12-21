"""Build a BIOS/UEFI disk image with a FAT32 EFI system partition."""
import argparse
from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
SECTOR = 512
ESP_START = 32768
ESP_SECTORS = 131072
RESERVED = 32


def esp_image(loader):
    fat_sectors = 1
    while (ESP_SECTORS - RESERVED - 2 * fat_sectors + 2 + 127) // 128 > fat_sectors:
        fat_sectors += 1
    data_start = RESERVED + 2 * fat_sectors
    clusters = ESP_SECTORS - data_start
    count = (len(loader) + SECTOR - 1) // SECTOR
    if not loader or count + 3 > clusters:
        raise ValueError("Invalid EFI loader size")
    image = bytearray(ESP_SECTORS * SECTOR)
    boot = memoryview(image)[:SECTOR]
    boot[:3] = b"\xeb\x58\x90"
    boot[3:11] = b"ZIYOUEFI"
    struct.pack_into("<HBHBHHBHHHII", boot, 11, SECTOR, 1, RESERVED, 2, 0, 0,
                     0xf8, 0, 63, 255, ESP_START, ESP_SECTORS)
    struct.pack_into("<IHHIHH", boot, 36, fat_sectors, 0, 0, 2, 1, 6)
    boot[64:67] = b"\x80\x00\x29"
    struct.pack_into("<I", boot, 67, 0x5a49594f)
    boot[71:82] = b"ZIYOU EFI  "
    boot[82:90] = b"FAT32   "
    boot[510:512] = b"\x55\xaa"
    info = memoryview(image)[SECTOR:2 * SECTOR]
    struct.pack_into("<I", info, 0, 0x41615252)
    struct.pack_into("<III", info, 484, 0x61417272, clusters - 3 - count, 5 + count)
    struct.pack_into("<I", info, 508, 0xaa550000)
    image[6 * SECTOR:7 * SECTOR] = boot
    image[7 * SECTOR:8 * SECTOR] = info
    fat = bytearray(fat_sectors * SECTOR)
    for cluster, value in enumerate((0x0ffffff8, 0x0fffffff, 0x0fffffff, 0x0fffffff, 0x0fffffff)):
        struct.pack_into("<I", fat, cluster * 4, value)
    for i in range(count):
        struct.pack_into("<I", fat, (5 + i) * 4, 0x0fffffff if i == count - 1 else 6 + i)
    for i in range(2):
        start = (RESERVED + i * fat_sectors) * SECTOR
        image[start:start + len(fat)] = fat

    def cluster_offset(cluster):
        return (data_start + cluster - 2) * SECTOR

    def entry(cluster, index, name, flags, target, size=0):
        pos = cluster_offset(cluster) + index * 32
        image[pos:pos + 11] = name
        image[pos + 11] = flags
        struct.pack_into("<H", image, pos + 20, target >> 16)
        struct.pack_into("<HI", image, pos + 26, target & 0xffff, size)

    entry(2, 0, b"EFI        ", 0x10, 3)
    entry(3, 0, b".          ", 0x10, 3)
    entry(3, 1, b"..         ", 0x10, 2)
    entry(3, 2, b"BOOT       ", 0x10, 4)
    entry(4, 0, b".          ", 0x10, 4)
    entry(4, 1, b"..         ", 0x10, 3)
    entry(4, 2, b"BOOTX64 EFI", 0x20, 5, len(loader))
    start = cluster_offset(5)
    image[start:start + len(loader)] = loader
    return image


def pack(boot, loader):
    if len(boot) != ESP_START * SECTOR or boot[510:512] != b"\x55\xaa" or any(boot[446:510]):
        raise ValueError("Expected the unmodified 16 MiB Zìyóu BIOS image")
    disk = bytearray(boot)
    # The BIOS loader remains in the MBR. UEFI locates the ESP by type 0xef.
    struct.pack_into("<B3sB3sII", disk, 446, 0x80, b"\xfe\xff\xff", 0xef,
                     b"\xfe\xff\xff", ESP_START, ESP_SECTORS)
    disk.extend(esp_image(loader))
    return disk


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--boot", type=Path, default=ROOT / "build/ziy-boot.img")
    p.add_argument("--loader", type=Path, default=ROOT / "uefi-loader/target/x86_64-unknown-uefi/release/zi-uefi-loader.efi")
    p.add_argument("--output", type=Path, default=ROOT / "build/ziy-hybrid.img")
    args = p.parse_args()
    image = pack(args.boot.read_bytes(), args.loader.read_bytes())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(image)
    print(f"Wrote {args.output} ({len(image)} bytes)")


if __name__ == "__main__":
    main()
