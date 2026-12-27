# Zìyóu project and security checklist

## Remediation status

The findings below record the original review. The following checklist tracks
the changes made afterward and the limits that remain.

- [x] **S1, scoped** Legacy permission changes and raw-sector access require the trusted shell authority. Programs loaded from the writable volume cannot access desktop files or networking, including after exec. Other tasks cannot modify the lock verifier. Trusted legacy applications still share a filesystem identity and do not have full per-user ownership.
- [x] **S2–S3** The kernel owns the legacy lock state, pauses other tasks while locked and protects the verifier. Unreadable or damaged lock state fails closed. The first boot without a configured lock remains unlocked.
- [x] **S4, scoped** Production builds require an encrypted account vault. Public preview packaging rejects account databases and vaults. Offline passphrase guessing and plaintext hashes in running kernel memory remain possible.
- [x] **S5–S6, tooling** Release archives require a signing key and version unless explicitly marked development. Native public packaging requires the recorded public-preview desktop profile and scans for private markers. The build host and recorded provenance must be trusted.
- [x] **S7, host protection** The updater checks store and trust-anchor permissions, including Windows ACLs. Rollback state remains host-controlled. Use a protected parent directory and independently verify the public key fingerprint.
- [ ] **S8, partial** The legacy browser supports strict offline CRLs and a build option that requires them. Default builds have no revocation data. Automatic revocation and root-store updates remain open.
- [ ] **S9, open** Native desktop applications still share one process. Keep third-party code out of the desktop until separate processes and capabilities are implemented.
- [ ] **S10, partial** Boot disables unclaimed PCI endpoint bus mastering. Claimed DMA devices still lack IOMMU isolation.
- [ ] **S11, partial** Supervisor user copies include an execution fence. Comprehensive speculative-execution and unsafe-code review, persistent audit logging and CPU-specific hardening remain open.
- [x] **S12** The vendored TLS PKI verifier features are disabled. The browser uses its own WebPKI verifier.

Legacy QEMU lock and permission regressions, native sealed-login QEMU tests,
browser host tests, release signing tests and Windows update-store tests passed
in an isolated copy. Existing `dist/` archives were preserved. They still need
independent provenance and signature verification before publication.

Review date: 2026-12-26. Scope: the current working tree, including uncommitted changes. This is a targeted source and documentation review of both stacks, security boundaries, and release tooling; it is not a line by line audit of all unsafe code or dependencies. No builds, tests, live exploits, hardware checks, or dependency advisory scans were run for this review. Existing QEMU results are project reports, not fresh measurements. See [verification](#verification-and-release-gates) before treating anything as release ready.

## Current state

- [x] **Built:** two boot paths exist: the i686 desktop and the experimental native x86-64 UEFI stack. They have different features and security properties.
- [x] **Built:** the native stack has process address spaces, bounded memory, a desktop prototype, storage drivers, an SDK, authentication options, and an inference library.
- [ ] **Immediate:** choose and enforce which build is intended for trusted daily use. The default i686 desktop is not a boundary between applications; the native desktop is experimental and needs explicit build options for authentication and production boot protection.
- [ ] **Immediate:** validate the dirty tree and its three distribution archives together before publishing. The working tree contains source, lockfile, workflow, documentation and binary changes; their presence does not prove a matching successful build.

The current `dist/` directory contains three ZIPs and no detached manifests or public keys. A read of their entries found no literal `ZIYACCT1`, `PRIVATE KEY-----` or `crash dump begin` markers. This limited string scan does not rule out other secrets or establish image provenance.

Status labels below describe code present within the stated scope. A checked item is not a claim of independent security certification or physical hardware support.

## Implemented well within the stated scope

- [x] **Native memory:** separate user page tables, NX and W^X, guarded stacks, bounded regions and per-process allocation budgets. [Paging](../native/kernel/src/paging.rs), [virtual memory](../native/kernel/src/vma.rs), [ELF validation](../native/kernel/src/elf.rs).
- [x] **Native execution:** single-CPU preemption, limited secondary thread support, process fault handling, bounded IPC and CPU vector state switching. [Kernel](../native/kernel/src/main.rs), [FPU](../native/kernel/src/fpu.rs).
- [x] **Native boot:** signed kernel manifest, loader signature and version checks, optional production Secure Boot enforcement and entropy requirements. This depends on the firmware trust configuration. [Loader](../native/loader/src/main.rs), [build](../scripts/build-native.ps1).
- [x] **Native authentication:** optional provisioned identities, salted PBKDF2, login delay, lock and logout; native path rules restrict standard accounts to home and primary group directories. [Accounts](../native/security/src/accounts.rs), [session](../native/kernel/src/session.rs).
- [x] **Native storage:** bounded FAT32 access over ATA/AHCI/NVMe and optional UHCI mass storage; partition checks and create-new operations. [Storage](../native/kernel/src/storage_io.rs), [partition handling](../native/kernel/src/storage.rs).
- [x] **Native network policy:** opt-in NIC, bounded IPv4 flows and default-deny egress rules. [Firewall](../native/kernel/src/firewall.rs), [socket library](../native/network/src/lib.rs).
- [x] **File crypto library:** authenticated chunk encryption with a random prefix and per-chunk nonces, with tamper checks and buffer clearing. It is an application API, not volume encryption. [Crypto](../native/file-crypto/src/lib.rs), [SDK](../native/sdk/src/file_crypto.rs).
- [x] **Legacy desktop:** window manager, Files, shell, calculator, clock, settings, tasks, keyboard navigation, workspaces and bounded image tools are present. [Desktop](../crates/desktop/src), [apps](../crates/apps/src).
- [x] **Legacy browser:** HTTPS certificate and hostname validation, text rendering, navigation and history are implemented within a bounded text browser. [Verifier](../crates/browser/src/crypto.rs), [HTTP](../crates/browser/src/http.rs).
- [x] **Native inference:** dense Llama decoding, selected GGUF tensor formats, tokenizer, bounded KV cache, streaming and SIMD dispatch are implemented. This is not general model compatibility. [Tensor](../native/tensor/src), [benchmark guide](benchmarks.md).
- [x] **Engineering foundations:** source includes QEMU harnesses, malformed input tests, host unit tests, release signing tools, CI workflows, license notices and private reporting guidance. [Tests](../tests), [workflows](../.github/workflows), [security policy](../SECURITY.md).

## Incomplete or limited

- [ ] **P0 · Native desktop integration:** applications share one native process and privileges; browser is a placeholder. Port accepted legacy workflows and isolate applications before running untrusted code. [Native desktop](../native/desktop/src/main.rs), [roadmap](native-roadmap.md).
- [ ] **P0 · Identity lifecycle:** credentials are provisioned into a readable signed image; no in-guest password reset, account management or protected credential store. Add a private provisioning and recovery design. [Session](../native/kernel/src/session.rs), [build](../native/kernel/build.rs).
- [ ] **P0 · Filesystem authorization:** native rules are path based, not persistent per-file ownership or permissions. Define ownership, execute rights and permission checks for every operation before general multiuser use.
- [ ] **P0 · Release trust:** signing and host update staging exist, but public release key distribution, firmware enrollment, protected rollback state and in-guest updates remain incomplete. [Update tool](../scripts/native-update.py), [signing](../scripts/sign-artifact.py).
- [ ] **P0 · Isolation review:** native unsafe code, interrupt entry, user copies, page tables, driver DMA and speculative execution defenses need independent review. Single CPU assumptions must be revisited before SMP. [Security coverage](security-coverage.md).
- [ ] **P1 · Hardware:** QEMU coverage exists for selected devices; physical boot, storage, input, shutdown, entropy and firmware trust remain unverified. UHCI supports limited directly attached devices; no xHCI or hubs.
- [ ] **P1 · Storage:** FAT32 lacks journaling and general mount management; power-loss recovery, safe eject and repair need work. Legacy data has 12 entries and 4 KiB per file.
- [ ] **P1 · Networking:** native IPv4 socket support and firewall are limited; no native browser integration or native TLS stack. Legacy browser lacks revocation checks, modern page rendering and forms.
- [ ] **P1 · Kernel:** SMP, general process lifecycle, broader threading, mature synchronization, general virtual memory and persistent crash dumps remain incomplete.
- [ ] **P1 · Desktop usability:** native UI has a limited set of controls and an 8 KiB edit limit; legacy features do not automatically carry over. Accessibility, settings persistence and recovery need parity review.
- [ ] **P1 · AI:** real model support is restricted to supported architectures and quantizations; model management, broader tokenizer support, hardware verification and independent benchmark integration remain open.
- [ ] **P1 · Reliability:** project reports selected QEMU successes, including 64 MiB native desktop; 16 MiB native boot was not established. Full 24/72 hour runs and physical regression remain open. [Native roadmap](native-roadmap.md).

## Security findings and limits

Severity is relative to the stated deployment. Findings are from code inspection; exploitability and runtime behavior were not reproduced in this review. Historical findings marked fixed in [SECURITY-AUDIT.md](../SECURITY-AUDIT.md) are not treated as newly demonstrated exploits.

| ID | Priority and confidence | Finding and action |
| --- | --- | --- |
| S1 | **High if legacy apps are untrusted; code confirmed** | Legacy `chmod` checks directory traversal but does not check ownership or authority to change the target mode. Any app with a traversable path can change a protected file's mode and then read or write it. All tasks share one identity. [files.rs](../vendor/aunivra/crates/tiny-kernel/src/files.rs#L176). Remove security claims for legacy modes; add kernel-owned identities and authorize metadata changes. |
| S2 | **High if legacy lock protects sensitive data; code confirmed** | The legacy lock is a desktop UI and stores its verifier in `data/zi-lock`; other tasks retain filesystem syscalls and can alter or read the verifier subject to the weak mode rules in S1. A locked screen does not suspend or isolate them. [session.rs](../crates/desktop/src/session.rs#L24), [task.rs](../vendor/aunivra/crates/tiny-kernel/src/task.rs#L447). Use a kernel-enforced session boundary; do not rely on this lock against running programs. |
| S3 | **Medium, conditional; code confirmed** | Legacy `arm` returns unlocked after three failed storage probes. If a previously locked volume becomes available after those failures, startup can proceed without checking its stored verifier. [session.rs](../crates/desktop/src/session.rs#L35). Fail closed when lock state cannot be determined; add transient disk failure coverage. |
| S4 | **High for public credential exposure; documented design limit** | Native authenticated images embed password verifiers in the kernel; signatures do not encrypt them. Anyone with an image can attempt offline guessing. Keep authenticated images private, provision secrets separately, and plan protected storage and rotation. [accounts.rs](../native/security/src/accounts.rs), [build.rs](../native/kernel/build.rs). |
| S5 | **High for release integrity if trust is not established; code confirmed** | Archives can be generated unsigned, and their internal hashes are not independent authenticity evidence. The currently tracked archive changes have not been verified against an independently trusted release key here. Require signed manifests and publish a trusted key fingerprint separately. [release_archive.py](../scripts/release_archive.py), [sign-artifact.py](../scripts/sign-artifact.py). |
| S6 | **Medium, release control gap; code confirmed** | Native packaging rejects a set of kernel features and scans markers, but does not reject arbitrary embedded applications or all application test modes. The build record has only an `application` boolean; an example or custom ELF can reach packaging if the markers pass. Require an explicit release build identity and allowlisted artifact provenance. [package-native.py](../scripts/package-native.py), [build-native.ps1](../scripts/build-native.ps1). No package was built to reproduce this. |
| S7 | **Medium, conditional; code confirmed** | Host update rollback protection relies on editable `state.json`; a party able to alter the update store can lower its high-water mark or choose an older signed release. Windows directory mode `0700` does not establish an NTFS ACL. Protect the store and trusted key with verified ACLs; use hardware-backed monotonic state for stronger guarantees. [native-update.py](../scripts/native-update.py#L104). |
| S8 | **Medium, known limitation** | Legacy TLS checks certificate chain and hostname but does not check revocation; clock correctness and the bundled trust store matter. Plan a trust store update path and a documented revocation policy. [crypto.rs](../crates/browser/src/crypto.rs#L290). |
| S9 | **Medium, architectural exposure** | Native desktop applications share one process. A compromised component can use that process's capabilities and session identity. Split applications into independently authorized processes before accepting third-party apps. [native desktop](../native/desktop/src/main.rs), [capabilities](../native/kernel/src/main.rs#L163). |
| S10 | **Medium, conditional** | DMA is not isolated by an IOMMU; physical devices and optional USB drivers remain a trust boundary. Restrict device support and review DMA bounds before physical deployment. [Security coverage](security-coverage.md), [UHCI](../native/kernel/src/uhci.rs). |
| S11 | **Medium, hardening gap** | Spectre v1, CPU specific mitigations, persistent audit logs and complete unsafe review remain open. Existing VERW/IBRS/IBPB and page table separation reduce some risks but do not establish complete protection. [Security coverage](security-coverage.md). |
| S12 | **Low to medium, latent** | The vendored `embedded-tls` PKI verifier was previously reported unsafe and is not the browser's active WebPKI verifier. Keep unsafe verifier paths disabled and remove or review unused code before reuse. [Prior audit](../SECURITY-AUDIT.md), [browser verifier](../crates/browser/src/crypto.rs). |

### Previously reported fixes

- [x] **H1/H2, regression checks:** desktop lock and browser address formatting tests passed. [Desktop lock](../tests/desktop_lock.py), [address formatting](../crates/browser/src/address.rs).
- [x] **M1/M4/M5, scoped:** native page-table isolation and fault tests passed. Legacy raw-sector and executable restrictions were reviewed in [the kernel](../vendor/aunivra/crates/tiny-kernel/src/task.rs).
- [ ] **M2:** native logout and session isolation passed. A dedicated secondary-thread logout regression remains to be rerun.
- [x] **H3, dependency scan:** cargo-audit 0.23.0 scanned all 11 tracked project lockfiles against the freshly fetched advisory database on 2026-12-26. No advisories were reported under the CI policy. The vendored upstream lockfile is unused and excluded.
- [x] **M6/L4/L5, tooling:** release signing, Windows key ACLs and disabled TLS verifier paths passed focused tests.
- [ ] **L1–L3:** queue timeout and interrupt fault injection and a fresh terminal-filter regression remain to be run. [Prior security audit](../SECURITY-AUDIT.md).

## Not implemented or not established

- [ ] **P0:** independent security review and a threat model covering physical access, malicious applications, malicious network peers, update keys and recovery.
- [ ] **P1:** installer, safe partition selection, USB installation, in-guest signed updates and protected rollback; automated repair and restore procedures.
- [ ] **P1:** full multiuser file ownership and permissions, per-app isolation and elevation policy, signed package installation and dependency management.
- [ ] **P1:** SMP, xHCI/modern USB, Wi-Fi, audio, battery/temperature monitoring, selected real hardware drivers and physical hardware compatibility testing.
- [ ] **P1:** IPv6, general network management and diagnostics, native browser networking and a secure transport policy.
- [ ] **P1:** full-duration endurance runs, coverage-guided fuzz campaigns, crash dump persistence and reproducible whole-system releases across machines.
- [ ] **P2:** optional POSIX/C library compatibility, WebAssembly, GPU/NPU compute, swap or compressed memory, advanced power states and multi-monitor support. Prioritize only after core stability and security.

## Verification and release gates

### Repair verification

The native verification suite passed in an isolated workspace with separate
build targets. Legacy BIOS boot, desktop interactions, locking, file workflows,
permissions, settings, interrupted writes, UEFI disk and ISO boot, and hybrid
BIOS boot passed in QEMU. ISO boot without a data volume was checked for
fail-closed locking. Host library tests, browser CRL tests, release-tool tests,
Windows ACL tests and reproducible UEFI loader builds also passed.
The dependency audit passed for all 11 tracked project lockfiles using the
same vulnerability and unsoundness policy as CI, with yanked-crate checks disabled.

These checks cover emulated hardware and the tested build profiles. They do
not establish physical hardware support, a complete security review, or the
provenance of the existing `dist/` archives.

### Do first

- [x] **P0 / release owner, documentation:** README identifies the legacy trusted-app scope and experimental native desktop. Deployment still requires independent review and a trusted release key.
- [x] **P0 / kernel, scoped:** S1–S3 restrict legacy metadata and verifier access and fail closed when lock state is unavailable. Per-user file ownership remains open.
- [ ] **P0 / release:** packaging requires an allowlisted public-preview build and signing key. Independently verify the existing archives and published key fingerprint before release.
- [ ] **P0 / security:** public packaging rejects account databases and vaults. Private sealed provisioning works in QEMU. Complete operational key rotation and recovery procedures before deployment.
- [x] **P0 / storage, host protection:** the updater checks Windows ACLs on the store and key. Rollback state remains vulnerable to the trusted host account or an administrator.

### Validate before release

- [ ] Review current `git diff` and untracked files; preserve existing work. Confirm each `dist` image corresponds to its recorded source, options and signing key.
- [ ] Run `scripts/verify.ps1` and the relevant CI workflows; record commands, exit codes, environment and skips. Run dependency audits for every tracked lockfile with current advisory data.
- [ ] Run QEMU boot, desktop, lock, authentication, storage, power loss, boot tamper, network denial, recovery, shutdown and syscall fuzz harnesses from `tests/`. Record which build flags each result covers.
- [ ] Add focused regressions for S1–S3 and S6; verify rollback store ACLs and signature failure cases on Windows. Test signed release verification with a separately trusted key.
- [ ] Run 24 and 72 hour workloads and test selected physical BIOS/UEFI machines and devices. Record failures and recovery behavior.
- [ ] Publish only after reviewing release provenance, private data scans, independent signatures and rollback instructions.

## Source inventories

The [feature inventory checklist](feature-audit-inventory.md) groups all 169 entries from [FEATURE_STATUS.md](../FEATURE_STATUS.md) by status and priority. The broader project checklist is in [development-checklist.md](development-checklist.md). Both source documents include historical labels that need reconciliation: for example, the latter still marks native USB, identity and ASLR work unchecked despite newer native implementations. Use [native-roadmap.md](native-roadmap.md) for native scope and the source paths above for the current implementation. A feature marked implemented in a legacy build is not automatically available in the native build.
