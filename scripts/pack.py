"""Pack a BIOS disk with a read-only USTAR program volume."""
import argparse
import io
import struct
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APPS = ("desktop", "files", "calc", "clock", "settings", "tasks", "browser", "shell")


def section(data, name):
    if data[:6] != b"\x7fELF\x02\x01":
        raise ValueError("expected ELF64 loader")
    start = struct.unpack_from("<Q", data, 40)[0]
    size, count, strings = struct.unpack_from("<HHH", data, 58)
    headers = [struct.unpack_from("<IIQQQQIIQQ", data, start+i*size) for i in range(count)]
    h = headers[strings]
    names = data[h[4]:h[4]+h[5]]
    for h in headers:
        end = names.index(0, h[0])
        if names[h[0]:end].decode() == name:
            return data[h[4]:h[4]+h[5]]
    raise ValueError(f"missing section {name}")


def kernel_image(data):
    if data[:6] != b"\x7fELF\x01\x01":
        raise ValueError("expected ELF32 kernel")
    phoff = struct.unpack_from("<I", data, 28)[0]
    size, count = struct.unpack_from("<HH", data, 42)
    segments = []
    for i in range(count):
        kind, off, va, pa, filesz, memsz, _, _ = struct.unpack_from("<IIIIIIII", data, phoff+i*size)
        if kind == 1 and (filesz or memsz):
            if va != pa or filesz > memsz or off+filesz > len(data):
                raise ValueError("invalid kernel segment")
            segments.append((off,pa,filesz,memsz))
    end = max(pa+mem for _,pa,_,mem in segments)
    if min(pa for _,pa,_,_ in segments) != 0x1000 or end > 0x7000:
        raise ValueError(f"kernel ends at {end:#x}, outside low memory")
    if struct.unpack_from("<I",data,24)[0] != 0x1000:
        raise ValueError("unexpected kernel entry")
    image = bytearray(end-0x1000)
    for off,pa,filesz,_ in segments:
        image[pa-0x1000:pa-0x1000+filesz] = data[off:off+filesz]
    return image


def main():
    p = argparse.ArgumentParser()
    p.add_argument("loader",type=Path)
    p.add_argument("kernel",type=Path)
    p.add_argument("apps",type=Path)
    p.add_argument("output",type=Path)
    a = p.parse_args()
    boot = bytearray(section(a.loader.read_bytes(),".boot"))
    kernel = kernel_image(a.kernel.read_bytes())
    sectors = (len(kernel)+511)//512
    if len(boot) != 512 or boot[510:] != b"\x55\xaa" or not 1 <= sectors <= 48:
        raise ValueError("invalid boot sector or kernel size")
    if boot.count(b"SK") != 1:
        raise ValueError("ambiguous sector marker")
    struct.pack_into("<H",boot,boot.index(b"SK"),sectors)
    volume = io.BytesIO()
    with tarfile.open(fileobj=volume,mode="w",format=tarfile.USTAR_FORMAT) as tar:
        for name in APPS:
            data = (a.apps / name).read_bytes()
            if len(data) > 2097152:
                raise ValueError(f"{name} exceeds boot file limit")
            item = tarfile.TarInfo(name+".elf")
            item.size = len(data)
            tar.addfile(item,io.BytesIO(data))
        for name,path in (
            ("gpl.txt", ROOT/"LICENSE"),
            ("aunivra-mit.txt", ROOT/"vendor/aunivra/LICENSE-MIT"),
            ("aunivra-apache.txt", ROOT/"vendor/aunivra/LICENSE-APACHE"),
            ("font-ofl.txt", ROOT/"vendor/terminus/OFL.TXT"),
            ("third-party.txt", ROOT/"THIRD_PARTY_NOTICES.txt"),
        ):
            data = path.read_bytes()
            item = tarfile.TarInfo(name); item.size = len(data)
            tar.addfile(item,io.BytesIO(data))
    image = bytearray(16*1024*1024)
    image[:512] = boot
    image[512:512+len(kernel)] = kernel
    archive = volume.getvalue()
    image[49*512:49*512+len(archive)] = archive
    a.output.parent.mkdir(parents=True,exist_ok=True)
    a.output.write_bytes(image)
    print(f"Kernel {len(kernel)} bytes, {sectors} sectors; archive {len(archive)} bytes")
    print(f"Boot disk {a.output} ({len(image)} bytes on disk)")


if __name__ == "__main__":
    main()
