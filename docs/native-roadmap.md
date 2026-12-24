# Native roadmap status

This tracks the six requested phases against the current workspace. Checked
items have an implementation and automated coverage within the stated scope.
Partial items remain open until the broader behavior is verified.
The default build still produces a serial-only native image. Use
`scripts/build-native.ps1 -Desktop` for the graphical prototype.

## Phase 1 — Unify the operating system

- [ ] **Partial** Port the desktop to native x86-64. Files, Calculator, Clock, Settings, Tasks, Shell and a Browser placeholder run in one native process. The legacy desktop has additional features.
- [ ] **Partial** Unify the application ABI. Native applications share the experimental v1 SDK. The i686 ABI remains separate.
- [x] Connect desktop applications to native FAT32. Files and Shell use the native filesystem API.
- [x] Replace the legacy 4 KiB file limitation. Native files stream in 4 KiB transfers and support larger files. The prototype editor limits edits to 8 KiB.
- [x] Replace the legacy 12-entry storage limitation. Directory lookup is indexed and the storage test covers 16 entries.
- [ ] **Partial** Unify memory and process monitoring. Tasks reads the kernel process table, scheduler state, committed and peak pages, allocation failures, and free physical pages. The desktop applications still share one process.
- [ ] **Partial** Verify the unified desktop within 16 MiB. QEMU desktop tests pass at 64 and 128 MiB. The 16–32 MiB runs produced no firmware serial output, and the 48 MiB run reached the firmware shell.

## Phase 2 — Complete kernel architecture

- [ ] **Partial** General-purpose kernel and userspace threads. Kernel workers and one additional userspace thread per process are supported.
- [ ] Multicore scheduling. The native scheduler currently uses one CPU.
- [ ] **Partial** Complete context switching. General registers and SSE/available AVX state are switched on the active CPU.
- [ ] **Partial** Scheduler synchronization primitives. Blocking joins and bounded mailboxes are available.
- [ ] **Partial** General virtual memory mappings. Anonymous reservations support demand-zero pages, subrange protection and unmapping, with bounded region metadata.
- [ ] **Partial** Complete copy-on-write semantics. Shared ELF pages and conformance pages support private writes. General process cloning is absent.
- [ ] **Partial** Reliable process cleanup. File handles, thread stacks and test address spaces are reclaimed. A general process lifecycle remains open.
- [ ] **Partial** Event-driven process wakeups. Input interrupts, mailbox delivery and thread exit wake blocked users.
- [ ] **Partial** Stable syscall ABI. The versioned native ABI is documented and tested, with stability still subject to change. Build-time syscall allowlists are available.

## Phase 3 — Enforce memory efficiency

- [ ] **Partial** Hard subsystem memory budgets. Native processes have a configurable limit within a fixed 272-page ceiling. Other subsystems need independent budgets.
- [ ] **Partial** Automatic cache reclamation. FAT uses two fixed 512-byte caches with replacement and writeback. Dynamic cache reclamation remains open.
- [x] Low-memory graphics mode. The optional `-LowMemory` desktop renders 32-row bands using a 10,240-byte buffer. QEMU desktop workflows pass at 64 MiB.
- [ ] On-demand system services. Device probing is lazy, and the desktop applications share a process.
- [x] Bounded network buffers. The optional NE2000 driver and socket library use fixed frame, socket and caller-supplied payload buffers.
- [ ] **Partial** Shared executable pages. The conformance loader shares image pages between its two test processes.
- [x] Allocation profiling. The native SDK exposes current and peak committed pages, allocation and release totals, and failed requests per process.
- [x] Memory regression tests on every commit. The memory workflow runs host allocator, virtual memory, desktop and tensor tests on pushes and pull requests.
- [ ] **Partial** Graceful system-wide memory exhaustion handling. User allocation failures are reported and fatal user faults terminate the task. Boot-time exhaustion can halt the kernel.

## Phase 4 — Make it physically usable

- [ ] Physical BIOS and UEFI boot testing. QEMU coverage exists. Physical testing remains open.
- [ ] **Partial** USB controller support. The opt-in UHCI driver supports two directly attached devices. Hubs, hotplug, EHCI and xHCI remain open.
- [ ] **Partial** USB keyboard and mouse. UHCI boot-protocol HID input passes QEMU tests. Physical devices remain unverified.
- [ ] **Partial** USB mass storage. UHCI Bulk-Only Transport with 512-byte SCSI blocks passes QEMU FAT32 persistence and shutdown tests. Physical devices remain unverified.
- [ ] **Partial** Native Ethernet driver. The optional ISA NE2000 driver passes QEMU TCP and UDP tests at port `0x300`. Physical hardware remains unverified.
- [ ] **Partial** General socket API. The native userspace library provides bounded IPv4 TCP and UDP sockets for one NIC owner. Kernel socket multiplexing and IPv6 remain open.
- [x] Display resolution detection. The loader reports the UEFI GOP mode when available, and Settings displays it. The desktop continues to program 640 × 480 VGA.
- [ ] **Partial** Safe physical shutdown. An administrator can request shutdown from the native shell after file handles close and FAT32 is synchronized. QEMU S5 and persistence pass. Physical hardware remains unverified.
- [ ] **Partial** ACPI power management. The UEFI path discovers checksummed ACPI tables and supports conventional system-I/O S5. Other sleep states, hardware-reduced ACPI and BIOS boot remain open.

## Phase 5 — Make it trustworthy

- [x] Separate user identities. Authenticated desktop builds provision distinct UIDs and primary GIDs. QEMU tests cover login, locking, logout and isolation.
- [ ] **Partial** Administrator privilege separation. Administrators can access all paths and the audit ring. Standard accounts are restricted to their home and primary-group paths. General process credentials remain open.
- [ ] **Partial** System-wide secure randomness. The native syscall uses a ChaCha20 generator seeded by firmware RNG or RDRAND. The kernel attempts periodic RDSEED or RDRAND reseeding. Boot entropy is required for authenticated sessions; hardware without these instructions cannot reseed at runtime.
- [ ] **Partial** Native filesystem permissions. Authenticated builds enforce kernel path rules for home and group directories. FAT32 has no persistent per-file ownership or permission bits.
- [ ] **Partial** Complete syscall validation. The native kernel checks user ranges, capabilities and optional signed-in-kernel syscall allowlists. The ABI and fault paths still require broader security testing.
- [ ] **Partial** Signed packages. The signing format and verification primitive exist. Native package installation and enforcement remain open.
- [ ] **Partial** Signed updates. A host tool verifies and stages signed ISOs. An in-guest update service remains open.
- [ ] **Partial** Atomic updates and rollback. The host tool atomically selects a verified image and supports rollback to a confirmed release. Its version high-water mark is host-managed. Hardware-protected rollback and in-guest updates remain open.
- [ ] **Partial** Recovery environment. A separate administrator-only recovery image provides read, copy-to-new-file, session and shutdown commands. Automated repair and physical recovery testing remain open.
- [ ] **Partial** 24-hour and 72-hour endurance testing. A continuous QEMU desktop workload and log collector are available. Full-duration runs remain outstanding.

## Phase 6 — Demonstrate native AI

- [ ] **Partial** Complete GGUF model loading. Dense, unscaled Llama models and F32, F16, BF16, Q4_0, Q4_1, Q5_0, Q5_1, Q8_0, Q2_K, Q3_K, Q4_K, Q5_K and Q6_K tensors are supported within the implemented layout. Other architectures and quantizations remain open.
- [ ] **Partial** Implement tokenizer. The native library supports score-based BPE, space escaping, byte fallback, optional literal special-token parsing and space collapsing. Unicode normalizers and precompiled character maps remain unsupported and are rejected.
- [ ] **Partial** Implement transformer execution. The native decoder runs dense Llama blocks with grouped-query attention, RoPE and SwiGLU.
- [ ] **Partial** Implement attention and normalization. Causal attention, softmax and RMS normalization are covered by a synthetic reference fixture.
- [x] Implement bounded KV cache. The caller supplies a fixed buffer and context limit.
- [x] Streaming token generation. The native example decodes and emits tokens incrementally. A real stories260K model passed in QEMU.
- [x] Configurable inference memory limits. Decoder initialization checks the caller's scratch and KV budget.
- [ ] **Partial** Inference performance monitoring. The native example reports decoder, prefill and generation timing, memory requirements and backend in a versioned JSON record.
- [ ] **Partial** ATLAS benchmarking integration. The test runner exports measurements with environment metadata. A local adapter produces reports and compares matched runs. An external ATLAS interface remains unverified.

## Verification

The host tests compare decoder logits against an independent Python reference.
The native QEMU example loads the same synthetic fixture from FAT32 and checks
the results. A checksum-verified stories260K model also passed native tokenization
and generation in QEMU. The stories15M Q4_0 model passed host inference. New
quantization tests compare decoded blocks with pinned upstream GGML output.

QEMU desktop workflows pass with the banded renderer at 64 MiB. The optional
UHCI configuration passes keyboard, mouse, USB FAT32 persistence and shutdown
tests. A 70-second run also exercises runtime entropy reseeding. The 16 MiB
boot attempt produced no firmware serial output. Broader model compatibility,
physical hardware and full 24-hour and 72-hour endurance runs remain open.

See [native kernel](native-kernel.md) for build commands and implementation
limits. The [GGUF specification](https://github.com/ggml-org/ggml/blob/master/docs/gguf.md)
documents the underlying format.
