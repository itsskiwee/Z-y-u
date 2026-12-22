# Native x86-64 kernel

The experimental native kernel boots through UEFI and runs isolated applications over serial. The BIOS and UEFI graphical desktop uses the separate 32-bit kernel. Both targets are built and tested by the verification script.

## Build and boot

The Windows build uses Rust 1.99, `x86_64-unknown-none`, `x86_64-unknown-uefi`, Python 3 and QEMU with EDK II firmware.

```powershell
rustup target add x86_64-unknown-none x86_64-unknown-uefi --toolchain 1.99.0-x86_64-pc-windows-gnu
.\scripts\build-native.ps1
python tests/native.py
python tests/native.py --no-nx
python tests/native.py --cpu max --require-avx
```

The image is `build/ziy-native.iso`. The kernel prints `ZIYOU native: READY` after its self-tests. The NX test verifies rejection of CPUs without NX. Set `QEMU_X64` and `QEMU_FIRMWARE_DIR` to override discovery. The [native archive](../dist/ziy-native.zip) contains the default ISO and its SHA-256 checksum. Refresh it with `python scripts/package-native.py` after building the default image.

## Applications and tests

```powershell
.\scripts\build-native.ps1 -Example
python tests/native.py --app
.\scripts\build-native.ps1 -ExampleFault
python tests/native.py --user-fault
.\scripts\build-native.ps1 -StorageExample
python tests/native_storage.py
.\scripts\build-native.ps1 -InferenceExample
python tests/native_storage.py --inference
python tests/native_storage.py --inference --controller NVMe --cpu max --require-avx
.\scripts\build-native.ps1 -CrashTest
python tests/native.py --crash
.\scripts\build-native.ps1
```

Each build replaces the ISO. Storage tests use disposable disks and exercise ATA, AHCI and NVMe across two boots. The inference example streams a small GGUF tensor from a data file, checks a read-only mapping, and compares scalar and available vector results. The crash test deliberately faults the kernel and prints a versioned serial dump. `-AppElf PATH\TO\app.elf` embeds another application.

The [native SDK](../native/sdk/src/lib.rs) wraps the ABI. Build `#![no_std]`, `#![no_main]` Rust applications for `x86_64-unknown-none`, using the [linker script](../native/init/linker.ld) and `--no-pie`. The example build in [build-native.ps1](../scripts/build-native.ps1) contains the exact flags.

## Address spaces and scheduling

The loader accepts little-endian x86-64 ELF64 `ET_EXEC` images with an executable entry point. Load segments must be readable, page-aligned, non-overlapping and never writable and executable together. Dynamic linking and interpreters are rejected. Up to eight segments fit in the 1 MiB image range starting at `0x8000000000`. Each process has a guarded four-page user stack and a separate page table.

Anonymous mappings reserve up to 231 virtual pages and allocate zeroed physical pages on access. Read-only, non-executable file mappings use the same address range and populate pages on access. The file handle must remain open until all its mappings are unmapped. The final file page is zero-padded. The process budget is 272 committed pages by default. An application can lower and restore its own limit within that ceiling and poll pressure and allocation-failure events.

The scheduler runs on one CPU. A process can create one additional userspace thread with a guarded four-page stack, shared memory and file handles. The thread must exit and be joined before another is created. Mailboxes are limited to one value per conformance process and are unavailable while a shared thread exists. The scheduler preserves x87 and SSE state and enables XSAVE for AVX when supported. QEMU tests cover SSE2 and AVX context isolation. Physical hardware remains unverified.

## System calls

[ABI v1](../native/abi.rs) uses `int 0x80`, RAX for the number and RDI, RSI, RDX and R8 for arguments. RAX carries the result. Other general registers are preserved. Negative results indicate failure except where noted. The ABI remains experimental.

| Numbers | Operations |
| --- | --- |
| 0–4 | Exit, ticks, serial write up to 256 bytes, process ID, yield |
| 5–6 | Send and receive one bounded message |
| 7–9 | Reserve anonymous pages, unmap pages, query enabled CPU features |
| 10–14 | Open, read, write, seek and close a file |
| 15–19 | Create directory, remove path, file size, directory entry, map file |
| 20 | Monotonic nanoseconds, calibrated against the PIT with a tick fallback |
| 21–24 | Create, exit, identify and join a userspace thread |
| 25–27 | Query committed pages and limit, set limit, consume memory events |

File transfers are limited to 4096 bytes per call. Paths are UTF-8, at most 255 bytes, and exclude empty components, `.` and `..`. A writer holds exclusive access to the volume. Directory changes require all file handles to be closed. Each process has up to eight open handles.

## Storage and hardware

The first filesystem operation probes an ATA secondary slave, an active AHCI SATA port, then an NVMe controller. The kernel mounts the first supported FAT32 data volume, including bare, MBR and GPT layouts. GPT header and partition-table CRCs are checked. The drivers use 512-byte sectors and polled I/O. AHCI and NVMe each use bounded DMA buffers. NVMe uses one admin queue and one I/O queue. The FAT layer supports long names and uses bounded sector caches.

Probing does not format disks. Writes go to the mounted data volume, so use a disposable image for tests and back up real data. I/O currently runs with interrupts disabled and can delay scheduling. The native target does not provide a general mount namespace, network stack, desktop, SMP, persistent crash dumps or a physical hardware compatibility guarantee.

The [tensor library](../native/tensor/src/lib.rs) reads selected little-endian GGUF v2/v3 tensors and computes bounded-memory matrix-vector products for F32, F16, Q4_0 and Q8_0. It dispatches scalar, SSE2 or AVX2 operations according to CPU and OS support. Its format reference is the [GGUF specification](https://github.com/ggml-org/ggml/blob/master/docs/gguf.md). Tokenization, transformer execution, KV caches and general model serving remain open.
