# Feature status

This is the status of the current builds. **Implemented** means the
feature exists in the build, **Partial** means the stated scope is limited,
and **Missing** means the requested capability is still open. QEMU coverage
is not a substitute for testing physical hardware.

## 1. Kernel and architecture

| Feature | Priority | Status |
| --- | --- | --- |
| x86-64 | P0 | Partial. The x64 UEFI loader enters the 32-bit kernel and applications. A 64-bit kernel remains open. |
| UEFI boot | P0 | Implemented for the tested x64 QEMU VGA target. Hybrid disk and UEFI ISO boot paths are available. |
| Legacy BIOS | P1 | Implemented for the QEMU PC target. |
| Physical memory | P0 | Implemented with a page allocator. |
| Virtual memory | P0 | Partial. Fixed user mappings and guard pages. |
| Kernel heap | P0 | Partial. A 16 KiB single-CPU heap owns kernel storage state. General kernel allocation and multicore locking remain open. |
| Interrupts and exceptions | P0 | Implemented for the current x86 target. |
| System calls | P0 | Implemented through the Zìyóu ABI. |
| Process creation and termination | P0 | Implemented for supported ELF32 programs. |
| CPU scheduling | P0 | Partial. Timer-preempted tasks on one CPU. |
| Multithreading and SMP | P0 / P1 | Missing. |
| Kernel/user isolation | P0 | Partial. Ring separation and page permissions, with a shared active page table. |
| IPC | P0 | Partial. Bounded desktop/application messages. |
| Hardware abstraction layer | P1 | Missing as a general interface. |
| Panic and crash reporting | P0 | Partial. User faults report the vector, instruction address, error code and page-fault address to serial. Fatal exceptions reach the console and serial output. Crash dumps remain open. |
| Dynamic kernel modules | P2 | Missing. |

## 2. Hardware and drivers

| Feature | Priority | Status |
| --- | --- | --- |
| Keyboard | P0 | Implemented for PS/2. |
| Mouse | P1 | Implemented for PS/2. |
| Framebuffer graphics | P0 | Partial. Planar VGA mode 12h. |
| PCI/PCIe enumeration | P0 | Partial. Read-only PCI configuration mechanism 1 enumeration is available through `lspci`; ECAM is absent. |
| SATA/AHCI, NVMe, USB 2.0/3.0 | P1 | Missing. |
| Ethernet | P1 | Partial. Fixed-address NE2000 ISA driver. |
| Wi-Fi, audio output | P1 | Missing from the desktop build. |
| Integrated and dedicated GPU acceleration | P2 | Missing. |
| Battery, CPU temperature, ACPI power management | P1 | Missing. |
| Sleep, hibernation, Bluetooth | P2 | Missing. |

## 3. Filesystem and storage

| Feature | Priority | Status |
| --- | --- | --- |
| VFS | P0 | Partial. A bounded boot/data namespace with directory entries. A general VFS and mount framework remain open. |
| File creation, reading, writing, deletion | P0 | Implemented on the writable data volume, with 12 shared file and directory entries and up to 4 KiB per file. |
| Directory management | P0 | Partial. Nested directories, navigation and empty-directory removal on the data volume. Paths are limited to 32 bytes after `data/`. |
| FAT32 | P0 | Partial. Userspace reads FAT32 partitions and 8.3 names through `/esp` in Shell. Writes and kernel FAT32 support remain open. |
| Persistent storage | P0 | Implemented on the separate IDE data image. |
| File permissions | P0 | Missing. |
| GPT/MBR, mounting | P1 | Partial. Fixed boot and data volumes, without a general partition or mount manager. |
| EXT4, integrity checking, journaling | P1 | Partial. `fsck` checks data directories and file checksums. The data format has alternating copies. EXT4 and journaling remain open. |
| NTFS, encryption, compression | P2 | Missing. |

## 4. Networking

| Feature | Priority | Status |
| --- | --- | --- |
| Ethernet, ARP, IPv4, TCP, UDP, DNS | P1 | Partial. Available to the browser through its userspace network stack and fixed QEMU addresses. |
| IPv6, ICMP, DHCP | P1 | Missing from the desktop build. |
| Socket API | P1 | Partial. Browser-local TCP and DNS sockets. |
| TLS | P1 | Implemented for browser TLS 1.3 with certificate and hostname validation. |
| Firewall, SSH client/server, diagnostics, interface management | P1 | Missing. |
| VPN | P2 | Missing. |

## 5. Security

| Feature | Priority | Status |
| --- | --- | --- |
| User/admin separation | P0 | Missing. Kernel/user separation exists. |
| Process isolation and memory protection | P0 | Partial. User mappings and guard pages. |
| NX | P0 | Missing in the current paging mode. |
| Secure random | P0 | Partial. Hardware RDRAND is required and failures are reported. |
| User authentication | P1 | Partial. The manual desktop lock uses a salted PBKDF2 passphrase. Boot login, user accounts, and privilege enforcement remain missing. |
| ASLR, stack protection, sandboxing, audit logging | P1 | Missing. |
| Signed updates and package verification | P1 | Missing. |
| Secure Boot, mandatory access control, TPM, hardware authentication | P2 | Missing. |

## 6. Command line

| Feature | Priority | Status |
| --- | --- | --- |
| Interactive shell, executable loader, ELF | P0 | Implemented for static ELF32 programs. |
| History, pipes, redirection, scripting | P1 | Partial. Bounded 4 KiB streams and one command per script line. |
| Text editor, process manager | P1 | Partial. Files edits bounded files and Tasks displays processes. |
| Environment variables, package manager, service manager, POSIX layer | P1 | Partial. Shell variables and expansion work within the shell. Package and service managers and POSIX compatibility remain open. |
| Resource monitor and configuration | P1 | Partial. Tasks reports pages and Settings controls desktop preferences. |

The shell supports `help`, `clear`, `pwd`, `cd`, `ls`, `cat`, `echo`,
`cp`, `mv`, `rm`, `grep`, `find`, `ps`, `top`, `free`, `df`, `mount`,
`history`, `lspci`, `source`, `mkdir`, `rmdir`, `fsck`, `env`, `set`, `unset`,
`theme`, `fatls`, and `fatcat`. `shutdown confirm` and `reboot confirm` passed
in QEMU. Shutdown currently requires QEMU's PC ACPI interface. `kill`, `ping`,
`ip`, `curl`, and `chmod` commands remain open.

## 7. Graphical interface

| Feature | Priority | Status |
| --- | --- | --- |
| Compositor, window manager, desktop, launcher | P1 | Implemented in userspace. |
| File manager, settings, task monitor | P1 | Implemented within the current storage and hardware limits. Files offers tabs, folders, rename, Trash, undo and draft recovery. |
| Graphical terminal | P1 | Partial. The shell runs in a desktop window. |
| Fonts | P1 | Implemented with a bitmap font. |
| Clipboard | P1 | Partial. Text copy, cut, select-all and paste work in the browser address, file editor and shell input, up to 1 KiB. |
| Notifications | P1 | Partial. Transient desktop messages and quick controls are available. |
| Display resolution, network settings | P1 | Missing. The display uses fixed 640×480 VGA. |
| Accessibility | P1 | Partial. Keyboard search, shortcuts, window tiling, four workspaces, high contrast, dark and minimal modes are available. |
| Multi-monitor, GPU rendering | P2 | Missing. |

## 8. Application ecosystem

| Feature | Priority | Status |
| --- | --- | --- |
| C library, stable ABI, SDK, GCC/LLVM support, Rust target | P1 | Partial. A private Rust ABI and target specification exist. |
| Repositories, dependency resolution, Python | P1 | Missing. |
| Web browser | P1 | Partial. Verified HTTPS and text rendering. JavaScript, CSS, forms, cookies and images are missing. |
| Linux/Windows application compatibility, WebAssembly, containers | P2 | Missing. |

## 9. Memory and performance

| Feature | Priority | Status |
| --- | --- | --- |
| Minimal services, low kernel footprint, allocation | P0 | Partial. A small kernel, page allocator and application-local heaps. |
| Demand paging, lazy services, memory-mapped files, copy-on-write, swap | P1 | Missing. |
| SIMD | P1 | Missing as an application execution contract. |
| Compressed RAM, adaptive/energy-aware scheduling, deduplication, resource budgets | P2 | Missing. |

## 10. Native AI

| Feature | Priority | Status |
| --- | --- | --- |
| CPU inference, GGUF, quantization, mapped models, local API, model manager, AVX/AVX2, hardware detection | P1 | Missing. |
| Dynamic inference memory, GPU/NPU compute, KV compression, offloading, distributed inference | P2 | Missing. |
| AI scheduling, embeddings, agents, benchmarks, energy-aware inference | P2 | Missing. |

## 11. Installation and recovery

| Feature | Priority | Status |
| --- | --- | --- |
| Bootable ISO | P0 | Implemented for x64 UEFI El Torito boot in QEMU. Legacy BIOS uses the hybrid disk image. |
| Virtual machines | P0 | Implemented for the tested QEMU configuration. |
| USB installation, installer, hardware detection, updates, recovery, crash dumps, diagnostics, rollback | P1 | Missing. |
| Snapshots, live USB, automated hardware compatibility testing | P2 | Missing. |

## Verification

See the commands in [README.md](README.md). Live website access depends on
network availability, the server's TLS configuration and the guest clock.
The browser cannot currently run Instagram's JavaScript application or sign in.
