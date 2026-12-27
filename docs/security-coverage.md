# Security coverage

This checklist describes the experimental native x86-64 kernel. The default
i686 desktop has a separate security model and does not inherit these controls.
Development images use a local signing key and may boot without firmware Secure
Boot or entropy. Authenticated images require boot entropy and randomized kernel
placement. `-Production` additionally requires a signed EFI loader and checks
firmware Secure Boot. Firmware must trust the signing certificate independently.
These builds have not been independently audited or verified on physical hardware.

The default i686 desktop is not a security boundary between applications. It has
no accounts, address randomization, per-application permissions or boot
signature checks. A code segment limit keeps application data and stacks from
executing. The kernel console is unavailable in desktop images.

## Coverage by area

| Area | Implemented or available | Remaining work |
| --- | --- | --- |
| Boot | Ed25519 kernel signatures, signed kernel length and digest, minimum version in the loader, production Secure Boot enforcement, bounded ELF and boot information validation, authenticated recovery console | Persistent rollback protection, protected runtime boot configuration, physical recovery and firmware enrollment tests |
| Kernel | Ring 0/3 separation, supervisor page protection, guarded kernel stacks, validated user copies with an execution fence, checked bounds, SMEP/SMAP when supported, separate user page tables that omit the kernel, VERW buffer clearing, IBRS and IBPB on CPUs that report them, randomized kernel placement, optional compiler stack canaries and fail-stop panic | Comprehensive unsafe-code review, bounds-check speculation (Spectre v1) review, retpolines for CPUs without enhanced IBRS, AMD-specific speculation controls, SMP race protection and hardware CFI or shadow stacks |
| Memory | Separate page tables, NX and W^X, guarded stacks, restricted static PIE relocation and ASLR, memory budgets, zeroing on release and allocation, controlled sharing | IOMMU/DMA protection, comprehensive heap-corruption detection and stronger randomization on constrained images |
| Processes | Bounded process and thread slots, per-process memory accounting, bounded mailboxes, process-owned file handles, launch capabilities, syscall authorization and optional signed application allowlists | General process creation, per-application CPU quotas, separate desktop application processes and full environment policy |
| Authentication | Unique UIDs and primary GIDs, salted PBKDF2-HMAC-SHA256 with 600,000 rounds, login rate limiting, lock, idle expiry, logout and administrator accounts. Production requires a passphrase-encrypted account vault | Plain development databases remain readable in images. Vaults permit offline passphrase guessing and decrypted hashes remain in kernel memory. Online password changes and resets, MFA, recovery credentials and hardware-backed credential protection remain open |
| Access control | Administrator separation, kernel-enforced home and primary-group path rules, restricted hardware capabilities, default denial of unavailable capabilities | Persistent file ownership and mode bits, general execute permissions, controlled elevation and a configurable mandatory access policy |
| Filesystems | Canonical paths for authenticated access, create-new operations, bounded FAT32 I/O, partition validation and optional authenticated file encryption | Full-volume encryption, mount policies, device-file controls, persistent per-file permissions, robust filesystem recovery and secure deletion |
| Networking | Opt-in NE2000 and bounded smoltcp IPv4 TCP/UDP, kernel default-deny egress policy, stateful reply filtering, packet checksums and bounds, ARP tracking, flow and packet-rate limits, connection and denial auditing | TLS and certificate policy, network service isolation, inbound listeners, IPv6, secure remote administration and a separate legacy browser review |
| Cryptography | Firmware RNG or RDRAND seeds ChaCha20, Ed25519 verification, SHA-256/SHA-512, RustCrypto AES-GCM and ChaCha20-Poly1305, zeroization for selected secrets | Runtime entropy reseeding, key lifecycle and protected key storage, hardware-backed keys and independent cryptographic review |
| Drivers | Kernel-only device access, bounded ATA/AHCI/NVMe I/O, PCI resource checks and boot-time disabling of unclaimed endpoint bus mastering | IOMMU, USB policy, driver signing and unloading, user-mode driver isolation and physical device validation. A malicious device can still access memory once enabled |
| Applications | ELF validation, W^X, restricted PIE relocations, launch capabilities and signed kernel-embedded applications | Signed package installation, dependency verification, dynamic library policy and isolated desktop applications |
| Updates | Signed artifact manifests, host-managed offline ISO staging with verified fallback and a host-protected version high-water mark, release inventory generation | In-guest installation, trusted repository and delivery, hardware-protected rollback counters and automated recovery |
| Auditing | Bounded kernel audit ring for authentication, access denial, session, process and network events, sequence numbers and administrator-only access in authenticated builds | Persistent tamper-evident logs, rotation, wall-clock timestamps and configuration audit coverage |
| Resilience | Bounded inputs and allocations, process fault containment, guarded stacks, safe kernel halt, failure reporting, administrator recovery console and ACPI shutdown | Physical recovery and shutdown validation, automated repair, comprehensive denial-of-service and deadlock handling |
| Testing | Host unit tests, deterministic malformed-ELF, FAT and packet tests, QEMU malformed-syscall, canary, isolation, authentication, boot tampering and encrypted-file tests, CI unit tests, Clippy correctness and dependency audits | Coverage-guided fuzzing, independent audits, formal verification and hardware testing |

## Priority status

| Priority | Status |
| --- | --- |
| P0 | Partial. Native privilege separation, memory protections, syscall checks and bounded resources exist. File permissions use path rules, and secure randomness requires a working entropy source. |
| P1 | Partial. Authenticated sessions, ASLR/KASLR, a default-deny client firewall, audit events and offline signed ISO staging exist. Package installation and in-guest updates remain open. |
| P2 | Partial. Secure Boot integration, SMEP/SMAP and launch capabilities exist. Full-disk encryption, IOMMU and general MAC remain open. |
| P3 | Open. TPM-backed storage, measured boot, attestation, CFI, shadow stacks, driver isolation and formal verification remain unimplemented. |

## Verification

```powershell
cargo test --manifest-path native/kernel/Cargo.toml --lib --locked
cargo test --manifest-path native/security/Cargo.toml --lib --locked
cargo test --manifest-path native/file-crypto/Cargo.toml --lib --locked
.\scripts\build-native.ps1
python tests/native_boot_security.py
python tests/native.py --cpu max --require-avx
python tests/native.py --no-nx
.\scripts\build-native.ps1 -SyscallFuzz
python tests/native.py --syscall-fuzz --cpu max
.\scripts\build-native.ps1 -CanaryTest
python tests/native.py --canary --cpu max
.\scripts\build-native.ps1 -NetworkExample
python tests/native_network.py
.\scripts\build-native.ps1 -NetworkExample -NetworkPolicy tests/fixtures/deny-network.policy
python tests/native_network.py --expect-denied
.\scripts\build-native.ps1 -CryptoExample
python tests/native_storage.py --crypto --controller ATA
python tests/native_auth.py
.\scripts\build-native.ps1 -SyscallPolicyTest
python tests/native.py --syscall-policy
python -m unittest discover -s tests -p test_native_update.py
```

Builds and the authentication test replace `build/ziy-native.iso`. Preserve any
media you need before running them. The test disks are disposable. Use
`-Production` with separately protected signing keys and a firmware-enrolled
certificate for a Secure Boot deployment. The static version floor in a loader
cannot prevent replay of an older trusted loader.

## Offline image updates

The host tool stages signed native ISOs in a private directory and atomically
selects a verified release. It retains the last confirmed image for an explicit
rollback. A rollback keeps the highest accepted version, so new installations
must advance it. New Windows stores receive a restricted ACL. The tool checks
store permissions before use and rejects stores writable by other users.
Existing stores with broader permissions must be secured by their owner before
use. The trusted public key and its containing directory must also be owned
and restricted to the current user and SYSTEM on Windows. On POSIX use a
user-owned directory with mode `0700` and a key not writable by others.
Use a dedicated protected directory and verify the key fingerprint separately.
Place the update store and key directory under a trusted parent that other
users cannot rename or replace. The tool does not validate every ancestor.
Its state
is not hardware protected, and the tool does not update the running guest or
write physical disks. Filesystem power-loss guarantees depend on the host.

Sign an image with a protected release key. Distribute its public key through
an independently trusted channel. Use a different output path for the public
key emitted by the signing command, and verify its fingerprint before use.

```powershell
python scripts/sign-artifact.py sign build/ziy-native.iso --key <release-private.pem> --public-key <release-public.bin> --manifest <release.manifest> --kind update --version 2
python scripts/native-update.py --root <new-private-directory> --trusted-key <trusted-public.bin> init
python scripts/native-update.py --root <new-private-directory> --trusted-key <trusted-public.bin> install build/ziy-native.iso <release.manifest>
python scripts/native-update.py --root <new-private-directory> --trusted-key <trusted-public.bin> status
# Boot the image reported by status and confirm it after checking it.
python scripts/native-update.py --root <new-private-directory> --trusted-key <trusted-public.bin> confirm 2
# If a later release fails, select the previous confirmed release.
python scripts/native-update.py --root <new-private-directory> --trusted-key <trusted-public.bin> rollback
```

The first release has no fallback until a second release is installed after
confirmation. ISO descriptor checks catch packaging mistakes. Boot success
still requires testing the selected image.

## Release inventory and dependency advisories

Generate a CycloneDX inventory bound to the ISO SHA-256 with Python 3.11 or
later. The inventory includes all packages in the selected lockfiles, including
optional and host dependencies. It is a conservative source inventory.
Sign the resulting JSON as a `package` artifact when publishing it.

```powershell
python scripts/native-sbom.py --image build/ziy-native.iso --version 2 --output build/ziy-native.cdx.json
python scripts/sign-artifact.py sign build/ziy-native.cdx.json --key <release-private.pem> --public-key <release-public.bin> --manifest <sbom.manifest> --kind package --version 2
```

CI audits every lockfile and fails on a vulnerability or an unsoundness
advisory. It has no exceptions. The audit excludes yanked-crate checks. Native
kernel and loader builds use Dalek's serial backend to keep vector registers
out of kernel code.

## Network policy

Network access is opt-in. Supply `-NetworkPolicy path/to/policy.txt` with an
application build to enable the native NIC and embed the policy in the signed
kernel. An empty policy denies all IP traffic. Rules permit only outbound TCP
or UDP to the listed IPv4 address and port. Replies must match a tracked flow.
The optional gateway entry permits ARP resolution of the next hop.

```text
gateway 10.0.2.2
tcp 10.0.2.2 18080
udp 10.0.2.2 18080
```

The bundled network example uses this QEMU-only policy. The firewall supports
up to 16 destination rules and 32 concurrent flows. It has no inbound listener
rules, IPv6 or TLS support. ARP is unauthenticated on the local network, so use
TLS for application confidentiality and peer authentication when available.

## Application syscall allowlists

Build with `-SyscallPolicy path/to/policy` to restrict the application and its
threads. The signed kernel embeds the policy. Each line contains an uppercase
name from `native/abi.rs`, such as `EXIT`, `WRITE` or `PROCESS_ID`. `EXIT` is
required. Unknown and duplicate names cause the build to fail. Kernel
capability and argument checks remain active. The boot conformance processes
use their own policy. A restricted desktop may lose features if their calls
are omitted.

## Legacy browser certificate revocation

The legacy browser validates certificate chains, dates and hostnames with its
own WebPKI verifier. By default it has no revocation data. To require offline
CRL checking, set `ZI_BROWSER_CRL_DIR` to a directory of trusted DER CRLs and
set `ZI_BROWSER_REQUIRE_CRLS=1` before running `scripts/build.ps1`. Include
one current CRL per issuer needed for the entire chain. With CRLs configured,
unknown status, invalid signatures and expired CRLs reject the connection.
Missing coverage can prevent access to many sites. The build accepts up to
eight CRLs totaling 256 KiB. Obtain updates through a trusted channel and
rebuild before expiry. There is no automatic CRL or OCSP retrieval. The root
store is pinned by `webpki-roots` in `crates/browser/Cargo.toml` and `Cargo.lock`.
Review and update both through the normal dependency audit and browser tests.
The vendored TLS library's bundled PKI verifier features are disabled.
