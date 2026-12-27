# Native x86-64 kernel

The experimental native kernel boots through UEFI. The default image runs
serial conformance tests. The optional graphical desktop runs as one native
userspace process. The separate i686 desktop remains the default for
`scripts/build.ps1`.

See the [six-phase roadmap](native-roadmap.md) for current coverage and gaps.

## Build and test

The Windows build uses Rust 1.99, the `x86_64-unknown-none` and
`x86_64-unknown-uefi` targets, Python 3, OpenSSL, QEMU and EDK II firmware.
Run these commands from the repository root.

```powershell
rustup target add x86_64-unknown-none x86_64-unknown-uefi --toolchain 1.99.0-x86_64-pc-windows-gnu
.\scripts\build-native.ps1
python tests/native.py
python tests/native.py --no-nx
python tests/native.py --cpu max --require-avx

.\scripts\build-native.ps1 -Desktop
python tests/native_desktop.py
.\scripts\build-native.ps1 -Desktop -LowMemory
python tests/native_desktop.py --memory 64M
.\scripts\build-native.ps1 -Desktop -UsbUhci
python tests/native_usb.py
python tests/native_desktop.py --usb-storage
python tests/native_shutdown.py --controller USB
# Builds a disposable authenticated desktop and replaces build/ziy-native.iso.
python tests/native_auth.py

.\scripts\build-native.ps1 -Example
python tests/native.py --app
.\scripts\build-native.ps1 -RegionFaultTest
python tests/native.py --region-fault
.\scripts\build-native.ps1 -MemoryExhaustionTest
python tests/native.py --memory-exhaustion
.\scripts\build-native.ps1 -SyscallFuzz
python tests/native.py --syscall-fuzz --cpu max
.\scripts\build-native.ps1 -CanaryTest
python tests/native.py --canary --cpu max

.\scripts\build-native.ps1 -StorageExample
python tests/native_storage.py
.\scripts\build-native.ps1 -InferenceExample
python tests/native_storage.py --inference
.\scripts\build-native.ps1 -TransformerExample
python tests/native_storage.py --transformer
python tests/native_storage.py --transformer --controller ATA --benchmark-json build/native-benchmark.json
.\scripts\build-native.ps1
```

Each build replaces `build/ziy-native.iso`. Tests use disposable disks and
firmware variables. Set `QEMU_X64` and `QEMU_FIRMWARE_DIR` to override QEMU
and firmware discovery. The desktop test accepts `--screenshots PATH` to
capture its VGA output. `scripts/verify.ps1` runs the broader regression suite.
Physical hardware and the native 16 MiB desktop configuration remain unverified.
Use `.\scripts\verify.ps1 -NativeOnly` for the native regression suite.

For a continuous desktop endurance run, build with `-Desktop` and run one of
the following commands. Each run uses a disposable data volume and saves serial
logs and workload samples under `build/`.

```powershell
python tests/native_endurance.py --seconds 15 --interval 3
# Require a hardware-assisted reseed during the smoke test.
python tests/native_endurance.py --seconds 70 --interval 15 --cpu max --require-reseed
python tests/native_endurance.py --hours 24
python tests/native_endurance.py --hours 72
```

The first command is a smoke test. The longer runs require the host and QEMU to
remain running for the full duration.

## Desktop and storage

The native desktop offers Files, Calculator, Clock, Settings, Tasks and Shell.
The Browser view remains a placeholder. F1 through F7 open
the views. Files supports directory navigation, creation, editing and deletion.
The editor accepts up to 8 KiB. Shell supports `help`, `ls`, `cat`, `cp`,
`mkdir`, `rm`, `free` and `clear`. Copy streams files in 4 KiB chunks and
refuses to overwrite an existing destination.

The first filesystem operation probes ATA, AHCI and NVMe for a FAT32 data
volume. Bare, MBR and GPT layouts are supported. I/O is polled and runs with
interrupts disabled. The kernel never formats a disk. Writes go to the mounted
volume, so back up real data before booting. The desktop applications share one
process and do not yet have the full feature set of the i686 desktop.

The optional `-LowMemory` build renders the desktop in 32-row bands using a
10,240-byte buffer. Settings shows the firmware GOP resolution when available.
The active desktop display remains 640 × 480 VGA. The optional `-UsbUhci`
build supports directly attached UHCI boot-protocol keyboards, mice and
Bulk-Only 512-byte block storage. It also enables USB as a FAT32 data-volume
controller. Hubs, hotplug, EHCI, xHCI and physical-device testing remain open.

## Address spaces and scheduling

The kernel accepts static ELF64 executables and position-independent images
with page-aligned, nonoverlapping segments and an executable entry point.
Position-independent images support relative relocations only. Writable
executable pages and dynamic interpreters are rejected.
Each process has a guarded user stack and a separate page table. The scheduler
uses one CPU and supports one additional userspace thread per process. It
preserves x87, SSE and available AVX state.

The SDK exposes bounded anonymous and read-only file mappings, general
reservation and protection operations, timed sleep, input waits, blocking
mailboxes and blocking thread joins. General regions occupy the range
`0x80_0020_0000` through `0x80_4000_0000` and use at most 64 region records
per process. A subrange operation must stay within one reservation. Physical
pages and page tables are charged to the process's configurable 272-page
maximum. Allocation profiles expose current and peak pages, cumulative
allocations and releases, and failed requests.

The kernel shares initial ELF pages in the conformance test and copies writable
pages on write. General process cloning, a full process lifecycle and SMP remain
open. File transfers are limited to 4096 bytes per syscall. File paths are UTF-8
and limited to 255 bytes. The FAT writer holds exclusive volume access.

## System calls and security

[ABI v1](../native/abi.rs) uses `int 0x80`, RAX for the number and RDI, RSI,
RDX and R8 for arguments. RAX holds the result. The [SDK](../native/sdk/src/lib.rs)
wraps the experimental interface.

| Numbers | Operations |
| --- | --- |
| 0–9 | Exit, time, serial output, process ID, yield, mailboxes, anonymous pages and CPU features |
| 10–20 | Files, directories, read-only file mapping and monotonic time |
| 21–27 | Threads, memory limits and pressure events |
| 28–36 | VGA, PS/2 input, clock, sleep and memory queries |
| 37–42 | Virtual regions, blocking waits and allocation profiles |
| 43–44 | Audit records and hardware random bytes |
| 45–46 | Session identity and control |
| 47–49 | Capability-gated Ethernet initialization and frame I/O |
| 50 | Administrator-capable, storage-synchronized ACPI power-off |
| 51 | Kernel process information and visibility checks |
| 52 | Capability-gated banded video presentation |
| 53 | Capability-gated firmware display information |

Launch capabilities restrict native device access. The desktop and built-in
storage examples receive the capabilities selected by the build. An arbitrary
`-AppElf` receives no device capabilities. The kernel random generator uses
ChaCha20 seeded by the firmware RNG or RDRAND at boot. It fails closed when
boot entropy is unavailable. The kernel attempts periodic RDSEED or RDRAND
reseeding when those CPU instructions are available. The loader randomizes kernel placement when
entropy is available, and the kernel randomizes PIE, user stack and region placement.
Authenticated builds require boot entropy and a randomized kernel. The bounded audit ring records
process and access events. Persistent auditing and general per-process credentials
remain open.

The build signs the kernel with an Ed25519 manifest. The loader verifies its
embedded public key and minimum version. A development key is created under
`local/boot-signing` when no key is supplied. Production builds require
`-Desktop` or `-Recovery`, `-SealedAccountsFile`, `-SigningKey`, `-SecureBootCertificate`,
`-SecureBootKey` and `-Production`. The build uses `sbsign` and `sbverify`.
Firmware must independently trust the loader for an authenticated chain.
Persistent rollback counters, package installation, atomic updates and recovery
are unfinished.

`-StackProtection` builds the kernel and its Rust core with strong stack
canaries. `-Production` enables this automatically. These builds require
`nightly-2026-11-17-x86_64-pc-windows-gnu` with `rust-src` and require boot
entropy. The canary regression deliberately corrupts the guard and halts.

## Authenticated desktop

Provision an account database in a private location and rebuild the desktop.
The plaintext database contains salted password hashes. Seal it before building
production media. The vault uses XChaCha20-Poly1305 with a PBKDF2-derived key.
Keep the plaintext database, signing keys and build artifacts protected.

```powershell
python scripts/accounts.py local/accounts.bin init
python scripts/accounts.py local/accounts.bin add alice --uid 1000 --gid 1000
.\scripts\build-native.ps1 -Desktop -AccountsFile local/accounts.bin
python scripts/accounts.py local/accounts.bin seal local/accounts.sealed
.\scripts\build-native.ps1 -Desktop -SealedAccountsFile local/accounts.sealed
```

The account tool prompts for passwords. The `reset`, `remove` and `list` commands
manage existing accounts. Rebuild after changes. The `lock` and `logout` shell
commands control the session. Only the session owner can unlock it. The sealed
build prompts for the vault passphrase at boot, before individual login. Use a
strong, separate passphrase because a copied image permits offline guessing.
The decrypted database remains in kernel memory until reboot. Vault encryption
does not protect against a compromised running kernel or physical memory access.
`-AccountsFile` remains available for private development builds. Public preview
packaging rejects both account formats. Administrators
can create `/home` and `/home/alice` on the data volume. Standard accounts can
access their own home and `/groups/<primary-gid>` paths. These are kernel-enforced
path rules on FAT32, which has no per-file ownership metadata.
The authentication test builds its own disposable accounts and replaces the
current ISO. Run it before building media for your own accounts.

## Native inference

The [tensor library](../native/tensor/src/lib.rs) streams F32, F16, BF16, Q4_0,
Q4_1, Q5_0, Q5_1, Q8_0, Q2_K, Q3_K, Q4_K, Q5_K and Q6_K tensors. The [decoder](../native/tensor/src/decoder.rs) supports dense
Llama GGUF models with unscaled RoPE, RMS normalization, grouped-query causal
attention and SwiGLU. Unsupported tensor layouts and architectures are rejected.
Callers supply bounded scratch and KV storage and can stream greedy tokens.

The [tokenizer](../native/tensor/src/tokenizer.rs) loads Llama vocabularies and
implements score-based BPE with space escaping, byte fallback, optional
special-token recognition and space collapsing. Unsupported Unicode normalizers
and precompiled character maps are rejected.
The synthetic [fixture](../tests/fixtures/native-llama.gguf) is reproducible
with `python scripts/make-native-llama-fixture.py --check` and has independent
Python reference logits. K-quant decoding is checked against vectors generated
by pinned upstream GGML code using `scripts/make-native-kquant-reference.py`
and `scripts/make-native-quant-reference.py`.
Reproducing those vectors requires network access and a C compiler.

The transformer example emits a versioned JSON benchmark record over serial.
The test runner can export records to a new JSON file. Measurements include
prefill time, streaming generation time, backend, token counts and required
workspace and KV bytes. Generation time includes serial output. The current
fixture is synthetic. The real-model smoke tests cover the models listed below.

The [local ATLAS adapter](../scripts/atlas_native_bench.py) converts exports into
versioned reports. It compares runs only when model, backend, controller,
token counts, fixture and recorded environment match. Image hashes remain in
the report for provenance. Generation timing includes serial output. An external
ATLAS service or schema has not been verified.

```powershell
.\scripts\build-native.ps1 -TransformerExample
python tests/native_storage.py --transformer --controller ATA --benchmark-json build/run.json
python scripts/atlas_native_bench.py build/run.json --output build/atlas-run.json
# Compare against a previous native benchmark export.
python scripts/atlas_native_bench.py build/run.json --baseline build/baseline.json --output build/atlas-comparison.json
```

## Real-model smoke tests

The host example accepts a separately supplied GGUF and runs a short prompt.
An optional final argument limits vocabulary and decoder workspace in MiB.
The host reader streams weights through a fixed 64 KiB cache.
The QEMU test checks a pinned stories260K model from a disposable FAT32 volume.
The test uses a small, fixed workspace and checks the generated token IDs
against the host example. The larger stories15M Q4_0 model has been exercised
by the host example. Other models require their own validation.

```powershell
curl.exe -fL -o build/stories260K.gguf https://huggingface.co/ggml-org/models-moved/resolve/main/tinyllamas/stories260K.gguf
.\scripts\build-native.ps1 -RealModelExample
python tests/native_real_model.py --model build/stories260K.gguf
cargo run --manifest-path native/tensor/Cargo.toml --example validate-gguf --release --locked --target-dir "$env:TEMP/ziyou-cargo-host" -- build/stories260K.gguf
```

The QEMU test requires SHA-256
`270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d`.
The model is available from the [upstream model repository](https://huggingface.co/ggml-org/models-moved/blob/main/tinyllamas/stories260K.gguf).
For the Q4_0 host test, use [stories15M-q4_0.gguf](https://huggingface.co/ggml-org/tiny-llamas/blob/main/stories15M-q4_0.gguf)
with SHA-256 `6151b1929d7f5aa3385d9ddef3393e55587c0a55de661562322bc51dfda93a04`.

## Encrypted files

The optional [native file crypto SDK](../native/sdk/src/file_crypto.rs) streams
authenticated XChaCha20-Poly1305 chunks using a caller-owned 256-bit key and a
fresh kernel-generated nonce prefix. Destinations must be new. Failed operations
attempt to remove partial output. A power loss can leave a partial file, and
key storage and recovery remain the caller's responsibility. Test with
`-CryptoExample` and `python tests/native_storage.py --crypto --controller ATA`.

## Native networking

The optional [socket library](../native/network/src/lib.rs) provides IPv4 TCP and
UDP through smoltcp. Callers supply fixed socket slots and buffers and poll the
interface to drive packet delivery and retransmission. One capability-bearing
process owns the polling ISA NE2000 at I/O port `0x300`. The kernel enforces a
default-deny client firewall with an embedded [network policy](security-coverage.md#network-policy).
IPv6, DHCP and general kernel socket multiplexing remain open. Physical hardware
is unverified.

```powershell
.\scripts\build-native.ps1 -NetworkExample
python tests/native_network.py
```

The test boots QEMU with an NE2000 and verifies TCP and UDP echo against local
host listeners on port 18080. The build replaces the current native ISO. To test
denial, build with `-NetworkPolicy tests/fixtures/deny-network.policy` and run
`python tests/native_network.py --expect-denied`.

## Syscall allowlists

The native kernel can embed a build-time allowlist for the application.
Provide one uppercase ABI name per line. Comments begin with `#` and
`EXIT` is required. Unknown or duplicate names reject the build. The
kernel also checks capabilities and arguments for every allowed call.
The built-in conformance workload uses its own unrestricted policy.

```powershell
.\scripts\build-native.ps1 -Example -SyscallPolicy path/to/policy.txt
.\scripts\build-native.ps1 -SyscallPolicyTest
python tests/native.py --syscall-policy
```

## Recovery environment

Build a separate recovery image with a trusted account database. The kernel
accepts administrator accounts only in this mode. The console supports
`help`, `ls`, `cat`, `cp`, `free`, `clear`, `lock`, `logout` and
`shutdown confirm`. Copy creates a new destination and refuses to overwrite
an existing file. The console cannot delete files or create directories.
Recovery uses the same FAT32 driver as the desktop. Automated filesystem
repair and recovery of corrupted volumes remain open.

```powershell
.\scripts\build-native.ps1 -Recovery -AccountsFile <trusted-accounts.bin>
python tests/native_recovery.py
python tests/native_auth.py --sealed
```

The test creates disposable accounts and disks and replaces
`build/ziy-native.iso`. Preserve any image you need first. For a deployed
recovery image, use the production signing options and protect the account
database as described in [Security coverage](security-coverage.md).

## ACPI shutdown

The UEFI loader passes the firmware ACPI root pointer to the kernel. The kernel
validates table checksums and supports conventional system-I/O S5 controls with
a simple `_S5_` package. Unsupported register layouts or AML expressions leave
shutdown unavailable. The desktop shell accepts `shutdown confirm` for an
administrator. The kernel refuses shutdown while file handles remain open and
flushes the mounted FAT32 volume before requesting S5.

```powershell
.\scripts\build-native.ps1 -Desktop
python tests/native_shutdown.py
```

The test uses a disposable QEMU disk and verifies that a file survives power-off.
Physical firmware, hardware-reduced ACPI and other power states remain untested.
See the [ACPI specification](https://uefi.org/specs/ACPI/6.5/05_ACPI_Software_Programming_Model.html).
