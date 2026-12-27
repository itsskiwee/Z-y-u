# Feature inventory checklist

Source: [FEATURE_STATUS.md](../FEATURE_STATUS.md), read 2026-12-26. These are the source document's classifications, not new runtime results. They cover both stacks and sometimes describe only one; see each scope note. The [project audit](project-audit-checklist.md) gives current security priorities and newer native limitations. Reconcile with [native roadmap](native-roadmap.md) before treating a missing legacy feature as missing everywhere.

Reported totals: 24 implemented, 79 partial, 66 missing (169 entries). Checkboxes on partial and missing items stay open until the stated scope is satisfied.

## Implemented within scope

### Kernel and system architecture

- [x] **P0** x86-64 architecture support — The native UEFI target runs an x86-64 kernel. The graphical desktop uses i686.
- [x] **P0** UEFI boot support — x64 hybrid disk and ISO tested in QEMU.
- [x] **P0** Physical memory management — Page allocation and reclamation.
- [x] **P0** Interrupt handling — x86 interrupts and timer scheduling.
- [x] **P0** Exception handling — User faults are reported and the task is stopped.
- [x] **P0** System calls — Private Zìyóu ABI.
- [x] **P0** Process creation and termination — Static ELF32 programs.

### Hardware and drivers

- [x] **P1** SATA/AHCI storage — Native polled SATA driver, tested with QEMU.
- [x] **P1** NVMe storage — Native polled driver with one controller and I/O queue, tested with QEMU.

### Filesystem and storage

- [x] **P0** File creation, reading, writing and deletion — Writable data volume supports 12 shared entries and 4 KiB per file.
- [x] **P0** FAT32 support — Native FAT32 supports reads, writes and long names. The legacy desktop uses a bounded data volume.
- [x] **P0** Persistent storage — Separate IDE data image.

### Networking

- [x] **P1** TLS encryption support — Browser TLS 1.3 validates certificates and hostnames.

### Command-line environment

- [x] **P0** Interactive shell — Graphical shell supports editing and history.
- [x] **P0** Executable program loader — Static ELF32 loader.
- [x] **P1** Command history — Bounded recall and search.

### Graphical user interface

- [x] **P1** Display server or compositor — Userspace compositor on VGA.
- [x] **P1** Window manager — Move, resize, tile and switch workspaces.
- [x] **P1** Desktop environment — Userspace desktop and taskbar.
- [x] **P1** Application launcher — Start menu and keyboard search.

### Application ecosystem

- [x] **P1** Software development kit (SDK) — The native Rust SDK wraps the experimental x86-64 ABI.
- [x] **P1** Rust compilation target — Custom i686 target specification.

### Native AI infrastructure

- [x] **P1** Runtime hardware capability detection — Tensor dispatch checks CPU features and OS vector state.

### Installation, maintenance and recovery

- [x] **P0** Bootable ISO image — x64 UEFI ISO tested in QEMU.

## Incomplete

### Kernel and system architecture

- [ ] **P1** Legacy BIOS support — QEMU PC boot tested. Physical machines remain unverified.
- [ ] **P0** Virtual memory management — Fixed user mappings and a stack guard page.
- [ ] **P0** Kernel heap allocation — 16 KiB single-CPU heap used for filesystem state.
- [ ] **P0** CPU scheduling — Timer-preempted scheduling on one CPU.
- [ ] **P0** Multithreading — Native processes can create one additional userspace thread. The desktop uses tasks.
- [ ] **P0** Kernel-space and user-space isolation — Ring separation and page permissions with a shared active page table.
- [ ] **P0** Inter-process communication (IPC) — Bounded desktop messages and task control.
- [ ] **P0** Kernel panic and crash reporting — Exceptions reach serial output with fault details. Crash dumps remain open.

### Hardware and drivers

- [ ] **P0** Keyboard input — PS/2 keyboard.
- [ ] **P1** Mouse input — PS/2 mouse.
- [ ] **P0** Basic framebuffer graphics — Planar VGA mode 12h.
- [ ] **P0** PCI/PCIe device enumeration — Read-only PCI configuration mechanism 1. ECAM is absent.
- [ ] **P1** Ethernet adapters — Fixed-address NE2000 ISA adapter.
- [ ] **P1** ACPI power management — Shutdown uses the QEMU PC ACPI interface.

### Filesystem and storage

- [ ] **P0** Virtual filesystem (VFS) — Bounded boot and data namespaces. General mounts remain open.
- [ ] **P0** Directory management — Shell and Files support nested data directories, 32-byte paths and empty-folder removal.
- [ ] **P0** File permissions — Persistent mode bits enforce owner read, write and execute on the data volume. Separate user and group identities remain open.
- [ ] **P1** GPT and MBR partition support — Native storage selects supported MBR and CRC-checked GPT partitions. General partition management remains open.
- [ ] **P1** Storage device mounting — Fixed boot and data volumes.
- [ ] **P1** Filesystem integrity checking — fsck checks data directories and file checksums.

### Networking

- [ ] **P1** Ethernet communication — NE2000 driver on the tested QEMU configuration.
- [ ] **P1** ARP — Browser userspace network stack.
- [ ] **P1** IPv4 — Browser obtains its address and route through DHCP.
- [ ] **P1** TCP — Browser-local sockets.
- [ ] **P1** UDP — Used for browser DNS.
- [ ] **P1** DHCP client — Browser acquires and renews IPv4 leases through its local network stack.
- [ ] **P1** DNS resolution — Browser uses DNS servers supplied by DHCP.
- [ ] **P1** Socket API — Browser-local TCP and DNS sockets.

### Security

- [ ] **P0** Process isolation — Per-task mappings share an active page table.
- [ ] **P0** Memory access protection — Page permissions and stack guards.
- [ ] **P0** Non-executable memory (NX) — Current paging mode lacks NX. A code segment limit keeps application data, heap and stack from executing.
- [ ] **P0** Secure random number generation — Hardware RDRAND is required and failures are reported.
- [ ] **P1** User authentication — Desktop lock uses salted PBKDF2 and is restored after a reboot or crash. Accounts remain open.
- [ ] **P1** Stack protection — Stack guard page. Compiler stack canaries remain open.
- [ ] **P1** Security audit logging — A bounded kernel event log records boot and process events. Security auditing remains open.

### Command-line environment

- [ ] **P0** ELF executable support — Static i386 executables with bounded segments.
- [ ] **P1** Environment variables — Shell-local variables and expansion.
- [ ] **P1** Pipes and redirection — 4 KiB streams and output redirection.
- [ ] **P1** Shell scripting — One command per line through source.
- [ ] **P1** Text editor — Files edits 4 KiB documents with draft recovery.
- [ ] **P1** Process manager — Tasks can request application window closure.
- [ ] **P1** System resource monitor — Tasks reports pages and free memory. The taskbar can show estimated CPU and RAM usage.
- [ ] **P1** System configuration utilities — Settings controls preferences and shows hardware and recent kernel events.

### Graphical user interface

- [ ] **P1** File manager — Tabs, folders, recent files, bookmarks, storage analysis, copy and move, Trash, undo, drafts and bounded ZIPs.
- [ ] **P1** Graphical terminal — Shell runs in a desktop window.
- [ ] **P1** System settings — Desktop and accessibility preferences.
- [ ] **P1** Font rendering — Bitmap font.
- [ ] **P1** Clipboard — Text up to 1 KiB.
- [ ] **P1** Notifications — Transient desktop messages.
- [ ] **P1** Accessibility features — Keyboard shortcuts, search, high contrast and minimal mode.
- [ ] **P2** Hardware-accelerated rendering — VGA plane operations use the display controller. Modern GPU drivers remain open.

### Application ecosystem

- [ ] **P1** Stable application binary interface (ABI) — Private Rust ABI is in use.
- [ ] **P1** GCC or LLVM toolchain support — Rust builds with LLVM and a custom linker layout.
- [ ] **P1** Web browser — Verified HTTPS, text, links and session navigation history. JavaScript, CSS, forms, cookies and images remain open.

### Memory and performance optimization

- [ ] **P0** Minimal background services — Applications start on demand and wait for input.
- [ ] **P0** Low kernel memory footprint — Small fixed kernel and bounded allocations.
- [ ] **P0** Efficient memory allocation — Page allocator and bounded heaps.
- [ ] **P1** Demand paging — The native kernel demand-pages anonymous memory and read-only files.
- [ ] **P1** Lazy service initialization — Desktop applications start on demand.
- [ ] **P1** Memory-mapped files — Native read-only mappings require an open file handle.
- [ ] **P1** Copy-on-write memory — Native conformance processes share writable ELF pages until modified.
- [ ] **P1** SIMD instruction support — Native scheduling preserves SSE state and enables AVX state where supported.
- [ ] **P2** Application resource budgets — Native processes can lower their fixed page ceiling and poll pressure events.

### Native AI infrastructure

- [ ] **P1** CPU-based inference runtime — Dense unscaled Llama decoding, attention, normalization and bounded KV caching are available for supported GGUF tensors.
- [ ] **P1** GGUF model support — Selected little-endian v2/v3 tensors are supported.
- [ ] **P1** Quantized model execution — Native Q4_0, Q8_0, Q4_K, Q5_K and Q6_K matrix weights are supported.
- [ ] **P1** Memory-mapped model loading — Native read-only file mapping and streamed tensor reads are exercised in QEMU.
- [ ] **P1** Local inference API — The native Rust API supports bounded decoding and streaming generation. Real-model compatibility remains unverified.
- [ ] **P1** AVX/AVX2 acceleration — QEMU exercises AVX context switching and the AVX2 tensor backend. Physical hardware remains unverified.
- [ ] **P2** Dynamic inference memory allocation — Tensor operations use bounded buffers and caller-provided inputs and outputs.
- [ ] **P2** Inference benchmarking utilities — Native benchmark exports and a local ATLAS report adapter support matched-run comparisons.

### Installation, maintenance and recovery

- [ ] **P0** Virtual machine compatibility — QEMU PC and x64 UEFI configurations tested.
- [ ] **P1** Automatic hardware detection — PCI enumeration is available.
- [ ] **P1** System update mechanism — A host tool stages verified signed ISOs. In-guest installation remains open.
- [ ] **P1** Recovery mode — An administrator-only native recovery image supports reading and copying to new files. Automated repair remains open.
- [ ] **P1** Crash dumps — Native fault reports are available over serial. Persistent dump storage remains open.
- [ ] **P1** System diagnostics — Shell provides memory, PCI and filesystem checks.
- [ ] **P1** Update rollback — The host updater can select the last confirmed image. Hardware-protected rollback remains open.
- [ ] **P2** Automated hardware compatibility testing — Fixed QEMU configurations have automated boot tests.

## Not implemented in the source scope

### Kernel and system architecture

- [ ] **P1** Multicore CPU support (SMP) — Single CPU only.
- [ ] **P1** Hardware abstraction layer — No general hardware interface.
- [ ] **P2** Dynamic kernel modules

### Hardware and drivers

- [ ] **P1** USB 2.0 and 3.0
- [ ] **P1** Wi-Fi adapters
- [ ] **P1** Audio output — Desktop build has no audio output.
- [ ] **P2** Integrated graphics acceleration
- [ ] **P2** Dedicated GPU acceleration
- [ ] **P1** Battery monitoring
- [ ] **P1** CPU temperature monitoring
- [ ] **P2** Sleep and hibernation
- [ ] **P2** Bluetooth

### Filesystem and storage

- [ ] **P1** EXT4 support
- [ ] **P2** NTFS interoperability
- [ ] **P1** Journaling filesystem — Data uses alternating copies and checksums.
- [ ] **P2** Disk encryption
- [ ] **P2** Filesystem compression — Files can create and extract bounded ZIP archives.

### Networking

- [ ] **P1** IPv6
- [ ] **P1** ICMP
- [ ] **P1** Firewall
- [ ] **P1** SSH client and server
- [ ] **P1** Network diagnostics
- [ ] **P2** VPN support
- [ ] **P1** Network interface management

### Security

- [ ] **P0** User and administrator privilege separation — Kernel and user rings are separate. User accounts are absent.
- [ ] **P1** Address space layout randomization (ASLR)
- [ ] **P1** Application sandboxing
- [ ] **P1** Signed system updates
- [ ] **P1** Package signature verification
- [ ] **P2** Secure Boot compatibility — UEFI media is unsigned.
- [ ] **P2** Mandatory access control
- [ ] **P2** TPM integration
- [ ] **P2** Hardware-backed authentication

### Command-line environment

- [ ] **P1** Package manager
- [ ] **P1** Service manager
- [ ] **P1** POSIX compatibility layer

### Graphical user interface

- [ ] **P1** Display resolution management — Fixed 640×480 VGA.
- [ ] **P1** Network settings interface
- [ ] **P2** Multi-monitor support

### Application ecosystem

- [ ] **P1** Standard C library or equivalent
- [ ] **P1** Package repositories
- [ ] **P1** Dependency resolution — No on-system package resolver.
- [ ] **P1** Python runtime
- [ ] **P2** Linux application compatibility
- [ ] **P2** WebAssembly runtime
- [ ] **P2** Container support
- [ ] **P2** Windows application compatibility

### Memory and performance optimization

- [ ] **P1** Swap management
- [ ] **P2** Compressed RAM (zram equivalent)
- [ ] **P2** Adaptive CPU scheduling
- [ ] **P2** Memory deduplication
- [ ] **P2** Energy-aware scheduling

### Native AI infrastructure

- [ ] **P1** AI model manager
- [ ] **P2** GPU compute acceleration
- [ ] **P2** NPU acceleration
- [ ] **P2** KV cache compression
- [ ] **P2** Intelligent model offloading
- [ ] **P2** Distributed inference across computers
- [ ] **P2** AI workload-aware process scheduling
- [ ] **P2** Native embedding engine
- [ ] **P2** Local AI agent runtime
- [ ] **P2** Energy-aware inference

### Installation, maintenance and recovery

- [ ] **P1** USB installation
- [ ] **P1** Graphical or CLI installer
- [ ] **P2** System snapshots
- [ ] **P2** Live USB environment
