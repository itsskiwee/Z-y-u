# UEFI boot media

Build the BIOS image and both UEFI media formats from the repository root.

```powershell
.\scripts\build-uefi.ps1
python tests/uefi.py
python tests/uefi.py --iso
python tests/uefi.py --bios
python scripts/package-uefi.py --development
```

The pinned Rust toolchain needs the `x86_64-unknown-uefi` target. The tests use
QEMU x86-64 and its EDK II firmware. Set `QEMU_FIRMWARE_DIR` or pass
`--firmware-dir` if the firmware is installed elsewhere.

`build/ziy-hybrid.img` supports the existing BIOS path and x64 UEFI boot.
`build/ziy-uefi.iso` is a UEFI El Torito ISO. The loader reserves a read-only
copy of the application archive in RAM, verifies the memory ranges required by
the kernel, exits boot services, and enters the existing 32-bit kernel. The
firmware path currently requires legacy VGA compatibility. QEMU standard VGA
and the documented IDE data disk are tested. The kernel and applications remain
32-bit. Secure Boot signing and physical UEFI hardware remain unverified.

The ISO can boot without a hard disk. Attach a separate writable IDE data image
as the primary slave to retain file and settings changes. Without it, persistent
writes are unavailable. Create the image with `python scripts/init-data.py NEW_FILE`.
