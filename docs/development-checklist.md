# Development checklist

This tracks the 201 items in the supplied roadmap. Checked items are available within the scope described by the project documentation. Native storage drivers are verified in QEMU with 512-byte sectors. Partial items remain unchecked. Unmarked items remain open.

**42/201 complete, 79 partial, 80 open.**

The 32-bit desktop and experimental native x86-64 kernel are separate targets.
The native kernel also has an opt-in graphical desktop. See [Feature status](../FEATURE_STATUS.md),
[native kernel](native-kernel.md), [native roadmap](native-roadmap.md) and
[desktop guide](desktop-guide.md) for details. QEMU tests do not establish
physical hardware compatibility.

## Kernel architecture

Critical priority. 4/20 complete, 15 partial.

- [x] Native x86-64 kernel
- [x] Preserve legacy 32-bit build
- [x] Preemptive multitasking
- [ ] Multicore scheduling (SMP)
- [ ] **Partial** Kernel and userspace threads — Native kernel threads and one additional userspace thread per process are supported.
- [ ] **Partial** Complete virtual memory management — Native per-process page tables cover a fixed user range.
- [ ] **Partial** Demand paging — Native anonymous mappings allocate zeroed pages on first access.
- [ ] **Partial** Copy-on-write memory — Native conformance tests share writable ELF pages and copy them on write.
- [ ] **Partial** Memory-mapped files — Native read-only file mappings are demand-paged while their handles remain open.
- [ ] **Partial** Efficient physical page allocator — Bitmap allocation, reclamation and fragmentation statistics are available on the native path.
- [x] Slab or size-class allocator
- [ ] **Partial** Stable syscall interface — Native ABI v1 is documented and tested. Its stability is still experimental.
- [ ] **Partial** Inter-process communication — Native processes have one bounded mailbox each.
- [ ] **Partial** High-resolution timers — The native monotonic nanosecond API uses a calibrated TSC with a PIT fallback.
- [ ] **Partial** Tickless idle — The native PIT uses one-shot intervals and a 50 ms idle interval.
- [ ] **Partial** Graceful out-of-memory handling — Native user faults terminate on allocation failure. Bootstrap allocation can halt boot.
- [ ] **Partial** Process resource limits — Native processes have a 272-page ceiling, configurable lower limits and polled pressure events.
- [ ] **Partial** Kernel crash dumps — Native faults and panic locations are printed over serial. Persistent dumps remain open.
- [ ] **Partial** Stack overflow protection — Native loader and kernel stacks have guard pages. Double faults use an emergency stack.
- [ ] **Partial** Hardware capability detection — Native CPUID detection covers NX, SSE2 and AVX2.

## Memory optimization

Critical priority. 1/18 complete, 9 partial.

- [ ] **Partial** Enforced subsystem memory budgets — Native processes have a fixed page budget. Other subsystems lack enforced budgets.
- [ ] **Partial** Lazy allocation — Native anonymous mappings reserve virtual space and allocate physical pages on access.
- [ ] **Partial** Lazy application loading — The desktop starts applications on demand.
- [ ] **Partial** On-demand driver initialization — Native storage controllers are probed on the first filesystem operation.
- [ ] On-demand system services
- [x] Bounded filesystem cache
- [ ] Bounded networking buffers
- [ ] **Partial** Shared read-only executable pages — Native conformance processes share read-only image pages.
- [ ] Shared system libraries where beneficial
- [ ] **Partial** Memory pressure notifications — Native processes can poll memory pressure and allocation-failure events.
- [ ] Automatic reclaim of unused caches
- [ ] **Partial** Memory fragmentation monitoring — The native frame allocator reports the largest free run.
- [ ] **Partial** Allocation profiling — The native allocator reports live and peak page counts.
- [ ] Low-memory graphics mode
- [ ] Optional compressed memory
- [ ] Optional disk-backed swap
- [ ] Zero-copy I/O where practical
- [ ] **Partial** Memory regression tests for every build — Allocator tests run in the verification script. Ordinary builds do not run them.

## Filesystem and storage

Critical priority. 6/18 complete, 9 partial.

- [ ] **Partial** Remove 4 KiB file-size limitation — Native FAT32 streams files beyond 4 KiB. The legacy desktop volume retains its limit.
- [ ] **Partial** Remove 12-entry storage limitation — Native FAT32 supports larger directories. The legacy desktop volume retains 12 entries.
- [ ] **Partial** Support long filenames and paths — Native FAT32 supports long names and UTF-8 paths up to 255 bytes. Legacy paths remain bounded.
- [x] Large file streaming
- [x] Read/write FAT32
- [ ] **Partial** GPT partition support — Native storage validates GPT CRCs and selects a supported data partition.
- [ ] **Partial** MBR partition support — Native and legacy readers can select supported MBR partitions.
- [ ] **Partial** General filesystem mounting — Native storage mounts one supported FAT32 volume on demand.
- [x] AHCI storage driver
- [x] NVMe storage driver
- [x] Block-device abstraction
- [ ] **Partial** Power-loss-safe metadata updates — The legacy volume alternates checksummed directories and data banks with flushes.
- [ ] **Partial** Filesystem recovery utilities — The legacy fsck command checks directory and file checksums.
- [ ] **Partial** File ownership and permissions — Legacy owner mode bits are enforced. Separate user and group identities remain open.
- [ ] Symbolic links
- [ ] Efficient directory indexing
- [ ] Safe removable storage handling
- [x] Filesystem corruption detection

## Hardware compatibility

High priority. 2/20 complete, 3 partial.

- [ ] Physical hardware boot testing
- [ ] USB HID keyboard support
- [ ] USB HID mouse support
- [ ] USB mass storage
- [ ] USB 2.0 controller support
- [ ] USB 3.0 controller support
- [x] PS/2 input support
- [ ] **Partial** ACPI support — The legacy desktop supports QEMU PC ACPI shutdown.
- [ ] CPU temperature monitoring
- [ ] Battery monitoring
- [ ] Brightness controls
- [ ] Basic audio output
- [ ] **Partial** Ethernet driver expansion — The legacy build supports the fixed-address NE2000 adapter.
- [ ] Wi-Fi support for selected adapters
- [x] Hardware clock support
- [ ] **Partial** Framebuffer graphics support — The desktop uses planar VGA graphics.
- [ ] Display resolution detection
- [ ] Safe shutdown on physical hardware
- [ ] CPU frequency management
- [ ] Hardware compatibility database

## Security

Critical priority. 0/19 complete, 10 partial.

- [ ] Separate user identities
- [ ] Administrator privilege separation
- [ ] **Partial** Strong process isolation — Native processes have separate page tables. Legacy isolation is more limited.
- [ ] **Partial** NX memory protection where supported — NX is enforced by the native kernel.
- [ ] **Partial** Write XOR execute memory policy — The native kernel and ELF loader enforce W^X.
- [ ] Address space randomization
- [ ] **Partial** Secure random number generation — The legacy desktop lock uses hardware RDRAND.
- [ ] **Partial** Application permission enforcement — Legacy file modes enforce owner access. Per-application identities remain open.
- [ ] System-wide security auditing
- [ ] Signed software packages
- [ ] Signed system updates
- [ ] Secure Boot compatibility
- [ ] **Partial** Filesystem access isolation — Legacy file mode checks restrict access within a single identity.
- [ ] Network firewall
- [ ] Clipboard privacy controls
- [ ] **Partial** Credential storage — The legacy desktop stores a salted passphrase verifier.
- [ ] **Partial** Protection against malformed executable files — Native ELF validation rejects unsafe segments and malformed headers.
- [ ] **Partial** System-call input validation — The native write syscall validates readable user ranges and length.
- [ ] **Partial** Security vulnerability reporting process — A private reporting process is documented in SECURITY.md.

## Networking

High priority. 0/17 complete, 7 partial.

- [ ] System-wide socket interface
- [ ] **Partial** Reliable TCP implementation — TCP is implemented in the legacy browser networking stack.
- [ ] **Partial** UDP support — The browser uses UDP for DNS.
- [ ] **Partial** IPv4 networking — The browser acquires an IPv4 lease.
- [ ] IPv6 networking
- [ ] **Partial** DNS resolver — DNS resolution is available to the browser.
- [ ] **Partial** DHCP lease renewal — The browser renews its DHCP lease.
- [ ] Network interface configuration
- [ ] Network connection diagnostics
- [ ] TLS certificate store updates
- [ ] Reliable system clock synchronization
- [ ] SSH client
- [ ] Optional SSH server
- [ ] Network bandwidth monitoring
- [ ] **Partial** Connection timeouts — The browser has bounded network waits.
- [ ] **Partial** Bounded network resource consumption — The browser bounds response and network buffers.
- [ ] HTTP download utility

## Desktop and usability

Medium priority. 10/21 complete, 4 partial.

- [x] Clock and calendar
- [ ] Adjustable UI scaling
- [ ] Configurable keyboard shortcuts
- [ ] Keyboard layout selection
- [x] File properties dialog
- [x] File sorting and filtering
- [ ] Default application selection
- [ ] Safe device ejection
- [x] Low-memory warnings
- [x] Low-storage warnings
- [ ] **Partial** Hardware information panel — Settings displays the CPU name, free memory and PCI functions on bus zero.
- [x] System log viewer
- [x] Startup manager
- [x] Settings export and import
- [ ] **Partial** Application crash recovery — The text editor saves recovery drafts.
- [x] Calculator
- [ ] Lightweight PDF viewer
- [x] Text editor find and replace
- [ ] **Partial** Basic image viewer controls — The legacy viewer opens indexed PNG screenshots.
- [ ] **Partial** Accessibility keyboard navigation — The desktop provides keyboard shortcuts and high contrast.
- [ ] Optional desktop animations

## Application ecosystem

High priority. 5/16 complete, 4 partial.

- [ ] **Partial** Stable native application ABI — Native ABI v1 is documented and tested. Long-term stability remains open.
- [x] Native executable format documentation
- [ ] **Partial** ELF loader hardening — The native loader validates ELF headers, bounds, segments and W^X.
- [ ] Standard C library or equivalent
- [ ] **Partial** Rust compilation target — Applications use the standard x86_64-unknown-none Rust target.
- [x] Native SDK
- [x] Cross-compilation toolchain
- [x] Application development documentation
- [ ] Lightweight package manager
- [ ] Dependency management
- [ ] Package integrity verification
- [ ] Application uninstall support
- [ ] Optional POSIX compatibility layer
- [ ] Optional WebAssembly runtime
- [x] Example native applications
- [ ] **Partial** Application compatibility test suite — Boot-time conformance programs exercise the SDK and isolation.

## Installation and recovery

High priority. 0/15 complete, 6 partial.

- [ ] **Partial** Bootable installation media — UEFI ISO images boot in QEMU. An installer remains open.
- [ ] Minimal command-line installer
- [ ] USB installation support
- [ ] Partition selection
- [ ] **Partial** Hardware compatibility checks — The native boot path checks NX and reports CPU capabilities.
- [ ] Atomic system updates
- [ ] Update rollback
- [ ] Recovery environment
- [ ] Safe boot mode
- [ ] **Partial** Configuration backup — Desktop preferences and startup selections can be exported.
- [ ] **Partial** Configuration restoration — Desktop settings can be restored from their backup.
- [ ] Offline installation
- [ ] **Partial** System integrity verification — The legacy fsck command checks the data volume.
- [ ] Factory reset
- [ ] **Partial** Boot failure diagnostics — Native boot failures and fault details are printed over serial.

## AI infrastructure

Differentiator priority. 1/17 complete, 7 partial.

- [x] CPU capability detection
- [ ] **Partial** SSE2 and AVX2 support where available — Native context switching and tensor dispatch support SSE2 and AVX2. QEMU covers both paths.
- [ ] **Partial** SIMD-optimized mathematical routines — The tensor library provides scalar, SSE2 and AVX2 dot products.
- [ ] **Partial** Memory-mapped model loading — The native example maps a GGUF file and streams tensor data through the filesystem.
- [ ] **Partial** Optional native inference runtime — The native tensor library runs dense Llama blocks with bounded memory.
- [ ] **Partial** GGUF model compatibility — The tensor reader handles selected little-endian GGUF v2/v3 tensors.
- [ ] **Partial** Quantized model support — The tensor library decodes Q4_0, Q8_0, Q4_K, Q5_K and Q6_K matrix weights.
- [x] Streaming inference output
- [x] Bounded KV cache allocation
- [x] Configurable inference memory limits
- [ ] Model loading and unloading
- [ ] **Partial** Local inference API — The native tensor library exposes a streaming matrix-vector API.
- [x] Inference performance monitoring
- [ ] Distributed inference research
- [ ] Optional GPU acceleration
- [ ] Optional NPU acceleration
- [ ] **Partial** ATLAS benchmarking integration — Native measurements have a local report adapter with matched-run comparisons. External ingestion remains unverified.

## Engineering and verification

Critical priority. 13/20 complete, 5 partial.

- [x] Automated 16 MiB boot tests
- [x] BIOS and UEFI regression tests
- [ ] **Partial** Per-subsystem memory benchmarks — Host workloads cover frames, ELF, ZIP and browser parsing.
- [x] Kernel unit tests
- [x] System integration tests
- [x] Filesystem fuzz testing
- [x] Network protocol fuzz testing
- [x] Executable loader fuzz testing
- [x] Allocation failure testing
- [x] Power-loss simulation
- [ ] Long-duration stability tests
- [ ] Physical hardware regression tests
- [ ] **Partial** Reproducible builds — Clean UEFI loader builds match byte for byte with fixed PE timestamps and debug records disabled. Whole-system builds across machines remain unverified.
- [ ] **Partial** Versioned releases — Cargo packages and existing boot archives carry versions. A release process remains open.
- [ ] **Partial** Public architecture documentation — The native architecture and ABI are documented.
- [x] Published benchmark methodology
- [x] Documented known limitations
- [ ] **Partial** Third-party license compliance — Third-party notices and a license collection script are provided.
- [x] Contributor guidelines
- [x] Automated release verification
