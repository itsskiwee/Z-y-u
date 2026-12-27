# Feature status

This checklist records the requested features for the current build. **Implemented** means available within the stated scope. **Partial** means some requested behavior remains open. **Missing** means the capability is unavailable. QEMU coverage does not establish physical hardware compatibility.

The tables describe the 32-bit desktop and identify native capabilities where
relevant. The separate [native x86-64 kernel](docs/native-kernel.md) adds
isolated ELF processes, preemptive scheduling, limited userspace threading,
page protection, demand paging, FAT32 storage, an opt-in graphical desktop and
bounded Llama inference. The [six-phase native roadmap](docs/native-roadmap.md)
records the scope and remaining work.
The [201-item checklist](docs/development-checklist.md) records the combined
scope and remaining work. Hardware drivers have been tested in QEMU.

## 1. Kernel and system architecture

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| x86-64 architecture support | P0 | Implemented | The native UEFI target runs an x86-64 kernel. The graphical desktop uses i686. |
| UEFI boot support | P0 | Implemented | x64 hybrid disk and ISO tested in QEMU. |
| Legacy BIOS support | P1 | Partial | QEMU PC boot tested. Physical machines remain unverified. |
| Physical memory management | P0 | Implemented | Page allocation and reclamation. |
| Virtual memory management | P0 | Partial | Fixed user mappings and a stack guard page. |
| Kernel heap allocation | P0 | Partial | 16 KiB single-CPU heap used for filesystem state. |
| Interrupt handling | P0 | Implemented | x86 interrupts and timer scheduling. |
| Exception handling | P0 | Implemented | User faults are reported and the task is stopped. |
| System calls | P0 | Implemented | Private Zìyóu ABI. |
| Process creation and termination | P0 | Implemented | Static ELF32 programs. |
| CPU scheduling | P0 | Partial | Timer-preempted scheduling on one CPU. |
| Multithreading | P0 | Partial | Native processes can create one additional userspace thread. The desktop uses tasks. |
| Multicore CPU support (SMP) | P1 | Missing | Single CPU only. |
| Kernel-space and user-space isolation | P0 | Partial | Ring separation and page permissions with a shared active page table. |
| Inter-process communication (IPC) | P0 | Partial | Bounded desktop messages and task control. |
| Hardware abstraction layer | P1 | Missing | No general hardware interface. |
| Kernel panic and crash reporting | P0 | Partial | Exceptions reach serial output with fault details. Crash dumps remain open. |
| Dynamic kernel modules | P2 | Missing |  |

## 2. Hardware and drivers

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Keyboard input | P0 | Partial | PS/2 keyboard. |
| Mouse input | P1 | Partial | PS/2 mouse. |
| Basic framebuffer graphics | P0 | Partial | Planar VGA mode 12h. |
| PCI/PCIe device enumeration | P0 | Partial | Read-only PCI configuration mechanism 1. ECAM is absent. |
| SATA/AHCI storage | P1 | Implemented | Native polled SATA driver, tested with QEMU. |
| NVMe storage | P1 | Implemented | Native polled driver with one controller and I/O queue, tested with QEMU. |
| USB 2.0 and 3.0 | P1 | Missing |  |
| Ethernet adapters | P1 | Partial | Fixed-address NE2000 ISA adapter. |
| Wi-Fi adapters | P1 | Missing |  |
| Audio output | P1 | Missing | Desktop build has no audio output. |
| Integrated graphics acceleration | P2 | Missing |  |
| Dedicated GPU acceleration | P2 | Missing |  |
| Battery monitoring | P1 | Missing |  |
| CPU temperature monitoring | P1 | Missing |  |
| ACPI power management | P1 | Partial | Shutdown uses the QEMU PC ACPI interface. |
| Sleep and hibernation | P2 | Missing |  |
| Bluetooth | P2 | Missing |  |

## 3. Filesystem and storage

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Virtual filesystem (VFS) | P0 | Partial | Bounded boot and data namespaces. General mounts remain open. |
| File creation, reading, writing and deletion | P0 | Implemented | Writable data volume supports 12 shared entries and 4 KiB per file. |
| Directory management | P0 | Partial | Shell and Files support nested data directories, 32-byte paths and empty-folder removal. |
| FAT32 support | P0 | Implemented | Native FAT32 supports reads, writes and long names. The legacy desktop uses a bounded data volume. |
| Persistent storage | P0 | Implemented | Separate IDE data image. |
| File permissions | P0 | Partial | Persistent mode bits enforce owner read, write and execute on the data volume. Separate user and group identities remain open. |
| GPT and MBR partition support | P1 | Partial | Native storage selects supported MBR and CRC-checked GPT partitions. General partition management remains open. |
| EXT4 support | P1 | Missing |  |
| NTFS interoperability | P2 | Missing |  |
| Storage device mounting | P1 | Partial | Fixed boot and data volumes. |
| Filesystem integrity checking | P1 | Partial | fsck checks data directories and file checksums. |
| Journaling filesystem | P1 | Missing | Data uses alternating copies and checksums. |
| Disk encryption | P2 | Missing |  |
| Filesystem compression | P2 | Missing | Files can create and extract bounded ZIP archives. |

## 4. Networking

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Ethernet communication | P1 | Partial | NE2000 driver on the tested QEMU configuration. |
| ARP | P1 | Partial | Browser userspace network stack. |
| IPv4 | P1 | Partial | Browser obtains its address and route through DHCP. |
| IPv6 | P1 | Missing |  |
| TCP | P1 | Partial | Browser-local sockets. |
| UDP | P1 | Partial | Used for browser DNS. |
| ICMP | P1 | Missing |  |
| DHCP client | P1 | Partial | Browser acquires and renews IPv4 leases through its local network stack. |
| DNS resolution | P1 | Partial | Browser uses DNS servers supplied by DHCP. |
| Socket API | P1 | Partial | Browser-local TCP and DNS sockets. |
| TLS encryption support | P1 | Implemented | Browser TLS 1.3 validates certificates and hostnames. |
| Firewall | P1 | Missing |  |
| SSH client and server | P1 | Missing |  |
| Network diagnostics | P1 | Missing |  |
| VPN support | P2 | Missing |  |
| Network interface management | P1 | Missing |  |

## 5. Security

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| User and administrator privilege separation | P0 | Missing | Kernel and user rings are separate. User accounts are absent. |
| Process isolation | P0 | Partial | Per-task mappings share an active page table. |
| Memory access protection | P0 | Partial | Page permissions and stack guards. |
| Non-executable memory (NX) | P0 | Partial | Current paging mode lacks NX. A code segment limit keeps application data, heap and stack from executing. |
| Secure random number generation | P0 | Partial | Hardware RDRAND is required and failures are reported. |
| User authentication | P1 | Partial | Desktop lock uses salted PBKDF2 and is restored after a reboot or crash. Accounts remain open. |
| Address space layout randomization (ASLR) | P1 | Missing |  |
| Stack protection | P1 | Partial | Stack guard page. Compiler stack canaries remain open. |
| Application sandboxing | P1 | Missing |  |
| Security audit logging | P1 | Partial | A bounded kernel event log records boot and process events. Security auditing remains open. |
| Signed system updates | P1 | Missing |  |
| Package signature verification | P1 | Missing |  |
| Secure Boot compatibility | P2 | Missing | UEFI media is unsigned. |
| Mandatory access control | P2 | Missing |  |
| TPM integration | P2 | Missing |  |
| Hardware-backed authentication | P2 | Missing |  |

## 6. Command-line environment

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Interactive shell | P0 | Implemented | Graphical shell supports editing and history. |
| Executable program loader | P0 | Implemented | Static ELF32 loader. |
| ELF executable support | P0 | Partial | Static i386 executables with bounded segments. |
| Environment variables | P1 | Partial | Shell-local variables and expansion. |
| Command history | P1 | Implemented | Bounded recall and search. |
| Pipes and redirection | P1 | Partial | 4 KiB streams and output redirection. |
| Shell scripting | P1 | Partial | One command per line through source. |
| Text editor | P1 | Partial | Files edits 4 KiB documents with draft recovery. |
| Package manager | P1 | Missing |  |
| Process manager | P1 | Partial | Tasks can request application window closure. |
| System resource monitor | P1 | Partial | Tasks reports pages and free memory. The taskbar can show estimated CPU and RAM usage. |
| System configuration utilities | P1 | Partial | Settings controls preferences and shows hardware and recent kernel events. |
| Service manager | P1 | Missing |  |
| POSIX compatibility layer | P1 | Missing |  |

## 7. Graphical user interface

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Display server or compositor | P1 | Implemented | Userspace compositor on VGA. |
| Window manager | P1 | Implemented | Move, resize, tile and switch workspaces. |
| Desktop environment | P1 | Implemented | Userspace desktop and taskbar. |
| Application launcher | P1 | Implemented | Start menu and keyboard search. |
| File manager | P1 | Partial | Tabs, folders, recent files, bookmarks, storage analysis, copy and move, Trash, undo, drafts and bounded ZIPs. |
| Graphical terminal | P1 | Partial | Shell runs in a desktop window. |
| System settings | P1 | Partial | Desktop and accessibility preferences. |
| Font rendering | P1 | Partial | Bitmap font. |
| Clipboard | P1 | Partial | Text up to 1 KiB. |
| Notifications | P1 | Partial | Transient desktop messages. |
| Display resolution management | P1 | Missing | Fixed 640×480 VGA. |
| Network settings interface | P1 | Missing |  |
| Multi-monitor support | P2 | Missing |  |
| Accessibility features | P1 | Partial | Keyboard shortcuts, search, high contrast and minimal mode. |
| Hardware-accelerated rendering | P2 | Partial | VGA plane operations use the display controller. Modern GPU drivers remain open. |

## 8. Application ecosystem

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Standard C library or equivalent | P1 | Missing |  |
| Stable application binary interface (ABI) | P1 | Partial | Private Rust ABI is in use. |
| Software development kit (SDK) | P1 | Implemented | The native Rust SDK wraps the experimental x86-64 ABI. |
| GCC or LLVM toolchain support | P1 | Partial | Rust builds with LLVM and a custom linker layout. |
| Rust compilation target | P1 | Implemented | Custom i686 target specification. |
| Package repositories | P1 | Missing |  |
| Dependency resolution | P1 | Missing | No on-system package resolver. |
| Python runtime | P1 | Missing |  |
| Web browser | P1 | Partial | Verified HTTPS, text, links and session navigation history. JavaScript, CSS, forms, cookies and images remain open. |
| Linux application compatibility | P2 | Missing |  |
| WebAssembly runtime | P2 | Missing |  |
| Container support | P2 | Missing |  |
| Windows application compatibility | P2 | Missing |  |

## 9. Memory and performance optimization

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Minimal background services | P0 | Partial | Applications start on demand and wait for input. |
| Low kernel memory footprint | P0 | Partial | Small fixed kernel and bounded allocations. |
| Efficient memory allocation | P0 | Partial | Page allocator and bounded heaps. |
| Demand paging | P1 | Partial | The native kernel demand-pages anonymous memory and read-only files. |
| Lazy service initialization | P1 | Partial | Desktop applications start on demand. |
| Memory-mapped files | P1 | Partial | Native read-only mappings require an open file handle. |
| Copy-on-write memory | P1 | Partial | Native conformance processes share writable ELF pages until modified. |
| Swap management | P1 | Missing |  |
| SIMD instruction support | P1 | Partial | Native scheduling preserves SSE state and enables AVX state where supported. |
| Compressed RAM (zram equivalent) | P2 | Missing |  |
| Adaptive CPU scheduling | P2 | Missing |  |
| Memory deduplication | P2 | Missing |  |
| Energy-aware scheduling | P2 | Missing |  |
| Application resource budgets | P2 | Partial | Native processes can lower their fixed page ceiling and poll pressure events. |

## 10. Native AI infrastructure

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| CPU-based inference runtime | P1 | Partial | Dense unscaled Llama decoding, attention, normalization and bounded KV caching are available for supported GGUF tensors. |
| GGUF model support | P1 | Partial | Selected little-endian v2/v3 tensors are supported. |
| Quantized model execution | P1 | Partial | Native Q4_0, Q8_0, Q4_K, Q5_K and Q6_K matrix weights are supported. |
| Memory-mapped model loading | P1 | Partial | Native read-only file mapping and streamed tensor reads are exercised in QEMU. |
| Local inference API | P1 | Partial | The native Rust API supports bounded decoding and streaming generation. Real-model compatibility remains unverified. |
| AI model manager | P1 | Missing |  |
| AVX/AVX2 acceleration | P1 | Partial | QEMU exercises AVX context switching and the AVX2 tensor backend. Physical hardware remains unverified. |
| Runtime hardware capability detection | P1 | Implemented | Tensor dispatch checks CPU features and OS vector state. |
| Dynamic inference memory allocation | P2 | Partial | Tensor operations use bounded buffers and caller-provided inputs and outputs. |
| GPU compute acceleration | P2 | Missing |  |
| NPU acceleration | P2 | Missing |  |
| KV cache compression | P2 | Missing |  |
| Intelligent model offloading | P2 | Missing |  |
| Distributed inference across computers | P2 | Missing |  |
| AI workload-aware process scheduling | P2 | Missing |  |
| Native embedding engine | P2 | Missing |  |
| Local AI agent runtime | P2 | Missing |  |
| Inference benchmarking utilities | P2 | Partial | Native benchmark exports and a local ATLAS report adapter support matched-run comparisons. |
| Energy-aware inference | P2 | Missing |  |

## 11. Installation, maintenance and recovery

| Feature | Priority | Status | Scope |
| --- | --- | --- | --- |
| Bootable ISO image | P0 | Implemented | x64 UEFI ISO tested in QEMU. |
| Virtual machine compatibility | P0 | Partial | QEMU PC and x64 UEFI configurations tested. |
| USB installation | P1 | Missing |  |
| Graphical or CLI installer | P1 | Missing |  |
| Automatic hardware detection | P1 | Partial | PCI enumeration is available. |
| System update mechanism | P1 | Partial | A host tool stages verified signed ISOs. In-guest installation remains open. |
| Recovery mode | P1 | Partial | An administrator-only native recovery image supports reading and copying to new files. Automated repair remains open. |
| Crash dumps | P1 | Partial | Native fault reports are available over serial. Persistent dump storage remains open. |
| System diagnostics | P1 | Partial | Shell provides memory, PCI and filesystem checks. |
| Update rollback | P1 | Partial | The host updater can select the last confirmed image. Hardware-protected rollback remains open. |
| System snapshots | P2 | Missing |  |
| Live USB environment | P2 | Missing |  |
| Automated hardware compatibility testing | P2 | Partial | Fixed QEMU configurations have automated boot tests. |

## Verification

See the commands in [README.md](README.md). Live website access depends on network availability, the server's TLS configuration and the guest clock. The browser can fetch Instagram text over verified HTTPS. Instagram sign-in and its interactive feed remain unavailable.
