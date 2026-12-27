# Zìyóu security audit

Scope: deep read of both stacks — the legacy i686 "Aunivra" kernel + userspace
(`vendor/aunivra`, `crates/*`, vendored `embedded-tls`), and the experimental
native x86-64 stack (`native/*`), plus host build/sign/package scripts, CI, and
the committed `dist/*` images. Findings are from source reading and dependency
inspection. Nothing was changed. No in-VM exploit was run to completion, so
every item below is marked **Confirmed (by code)** or **Suspected**.

## Status after fixes (2026-12-25)

The findings below describe the code before these changes.

| Finding | Status | Change and evidence |
| --- | --- | --- |
| H1 | Fixed | Input no longer stops the desktop, desktop images have no kernel console, and a stored passphrase locks the desktop at every start. `tests/desktop_lock.py` fails on the old image and passes now. |
| H2 | Fixed | A loaded page always shows the end of its host, and "HTTPS verified" disappears while the address is edited. Unit tests, and old and new screenshots compared. |
| H3 | Fixed | The affected crates were upgraded. All 11 lockfiles pass `cargo audit` with no exceptions, and CI now fails on advisories. |
| M1 | Fixed for Meltdown, reduced for Spectre and MDS | User code runs on page tables that omit the kernel. A boot self-test checks this and fails when isolation is removed. VERW, IBRS and IBPB are used when the CPU reports them. Spectre v1, retpolines and AMD-specific controls remain open. |
| M2 | Fixed | Confirmed as a real bug: after logout from a second thread, the old kernel never returned to the login prompt. The new one does. |
| M3 | Fixed for publishing, inherent otherwise | Packaging refuses authenticated and test builds. Real images of both kinds were rejected. Hashes are still readable in an authenticated image, so keep those private. |
| M4 | Fixed | Only the shell from the read-only volume may read raw sectors. |
| M5 | Reduced | Application data, heap and stack no longer execute (checked on a real CPU), and flat writable-code programs are rejected. ASLR, verified boot and per-application permissions remain open and are documented. |
| M6 | Fixed in the repository | Actions are pinned by commit with read-only permissions. Packaging can write a detached signature, but the current archives are unsigned until a release key exists. |
| L1 | Fixed, not fault-tested | Commands have unique IDs, and a timed-out queue refuses further work. |
| L2 | Fixed, not fault-tested | Spurious IRQ 7 and 15 are handled. NMI and machine check use the emergency stack. |
| L3 | Fixed | Control bytes are replaced, and authenticated builds prefix application lines with `app:`. |
| L4 | Fixed | Keys are limited to the owner and SYSTEM on Windows, including the existing development key. |
| L5 | Fixed | Enabling the unsafe verifier is now a compile error. |
| L6 | Open, documented | The browser has no source of revocation data. |

Correction: this audit first reported the committed `dist/ziy-native.zip` as
clean. It had no account data, but it did contain crash-test diagnostics. All
three archives have been rebuilt from the fixed code.

---

Ranked most urgent first.

---

## HIGH — act first

### H1. Legacy desktop lock is bypassable; a full keyboard queue kills the scheduler into an unauthenticated kernel shell
**Confirmed (by code).**
- `vendor/aunivra/crates/tiny-kernel/src/main.rs` `Console::interrupted()` returns
  `true` when a serial `0x03` (Ctrl+C) arrives, **and** when the 32-byte key queue
  overflows (`"input queue full, cancelled"`), and it is called on every timer tick
  (main.rs ~672) and on `call::KEY` for task 0 (~812).
- `task.rs` `schedule()` returns `Ok(())` on interrupt; `run()` then drops every
  task and `_start` falls into `command_loop` (main.rs:432) — an **unauthenticated**
  `> ` prompt exposing `ls/cat/save/rm/readsector/run` (dispatch at main.rs:480).
- The desktop lock (`crates/desktop/src/session.rs`) is **only process-local state**
  (`LockMode`), stored in the running desktop. It is never re-armed at boot, and the
  kernel console sits underneath it. So:
  - A serial `Ctrl+C`, or any fault/exit of task 0 (the desktop), drops straight to
    the kernel prompt regardless of lock state.
  - Typing more than 32 keys while the desktop is not draining input (e.g. during the
    lock screen's 600k-round PBKDF2) overflows the queue and triggers the same path
    from the **physical keyboard**.
- Impact: full read/write of the data volume and arbitrary program launch with no
  authentication, defeating the lock entirely.
- Fix: the lock/authentication boundary must live below userspace (kernel must not
  expose an interactive console in a desktop build; gate `command_loop` behind the
  session state), and queue overflow must drop input, not tear down the scheduler.

### H2. Browser address bar truncates the host, enabling origin spoofing next to "HTTPS verified"
**Confirmed (by code).** `crates/browser/src/main.rs` `draw()` shows only the last
42 chars (`start = self.len.saturating_sub(42)`). A long attacker URL
(`https://bank.example.com.attacker.tld/...padding...`) renders a trustworthy tail
while the status line still reads HTTPS-verified. Certificate verification is for
the *real* host, so the lock is honest but the displayed identity is not.
- Fix: always render the scheme+host (origin), eliding the path, not the tail.

### H3. Known-vulnerable dependencies with a non-blocking audit
**Confirmed (by code) for the advisory wiring; reachability Suspected.**
- CI runs the dependency audit with `continue-on-error: true`, so a vulnerable crate
  never fails the build. The legacy lock reports RUSTSEC-2026-0620 (curve25519/ed25519
  dalek), RUSTSEC-2026-0387, and RUSTSEC-2023-0071 (`rsa` Marvin timing).
- From the browser code (`crates/browser/src/crypto.rs`, `net.rs`), only public-key
  RSA *verification* is used, so the `rsa` private-key timing oracle looks unreachable
  (Suspected not exploitable). The dalek advisory concerns an AVX-512 backend not used
  on i686 (Suspected not applicable). These need `cargo audit` + a reachability pass to
  confirm; `cargo-audit` is **not installed** here so this was not run.
- CI also does not audit `uefi-loader/Cargo.lock`.
- Fix: make the audit blocking (drop `continue-on-error`), or record explicit, dated
  `cargo audit --ignore` entries with the reachability rationale; audit all lockfiles.

---

## MEDIUM

### M1. Native kernel maps the supervisor kernel into every user address space with no Meltdown/Spectre mitigation
**Confirmed (by code).** `native/kernel/src/paging.rs` `install_user` keeps the 4 GiB
kernel identity map (supervisor-only) resident in each user CR3. No KPTI/PTI, no
retpoline/IBRS, no `verw`/MDS flush was seen, and `docs/security-coverage.md` does
not list the gap. On affected CPUs, user code can transiently read kernel memory
(password-hash material, session keys). The W^X/SMEP/SMAP controls do not stop
speculative reads.
- Fix: at minimum document the gap; ideally KPTI-style separation, or restrict to
  CPUs with hardware mitigations.

### M2. Native logout from a secondary thread only tears down that thread
**Suspected** (depends on whether `native/desktop` spawns a secondary thread; the SDK
and `native/example` show the one-secondary-thread model exists).
`native/sdk` `session_logout()` → `SESSION_CONTROL == 1` calls `session::logout()` then
`finish_user(slot, 0)`. If called from `slot == 1`, only that thread ends; process 0
keeps running with identity cleared and `ACTIVE` false — manual/idle lock stops
working, no login screen returns, and already-open file handles remain usable (read/
write do not re-check `permits`). `native/desktop/src/main.rs:454` calls
`session_logout()`; confirm which thread runs it.
- Fix: logout/lock must terminate the whole process (all threads) and invalidate open
  handles.

### M3. Password hashes ship inside the unencrypted, authenticated image
**Confirmed (by code), partially.** `accounts.bin` (PBKDF2-HMAC-SHA256, 600k) is
embedded in the signed kernel on a plaintext ISO. Signing provides integrity, not
confidentiality, so anyone with the image can mount offline password cracking.
`scripts/package-native.py` packages whatever `build/ziy-native.iso` currently is, with
no guard against an authenticated or `crash-test` build being shipped. I confirmed the
**currently committed** `dist/ziy-native.zip` contains no `ZIYACCT1` marker and no PEM
(good), but nothing in the pipeline enforces that.
- Fix: never embed real credential DBs in distributed images; add a packaging check that
  refuses authenticated/crash-test builds; consider full-volume encryption (already noted
  as a gap in the coverage doc).

### M4. Legacy raw sector read has no privilege check
**Confirmed (by code).** `tiny-kernel/src/task.rs` `READ_SECTOR` calls
`ata_pio::Disk::read_physical(a, sector)` with no per-app capability check.
`ata_pio.rs` confirms `read_physical` always targets the **boot master** (`Disk::Boot`),
read-only — so it leaks raw boot-volume sectors (bypassing file modes/ACLs) but cannot
reach the writable data slave or arbitrary ports. Combined with H1 it is fully
unauthenticated.
- Fix: gate `READ_SECTOR` behind a capability, or remove it from the program ABI.

### M5. Legacy stack has no core hardening and no boot-chain verification
**Confirmed (by code).** Data/stack pages mapped with flags `7` (no NX); fixed load
addresses (no ASLR); any program may call chmod/save/remove/network/log/task; `POWER`
gated only by task-name prefix `shell`. The legacy BIOS boot path performs no signature
verification in the parts read. The coverage doc already states legacy has none of the
native protections.
- Fix: treat legacy as non-security-bearing and document it as such, or port W^X/ASLR and
  a verified boot path.

### M6. CI / release supply chain
**Confirmed (by code).** Workflows pin mutable refs (`actions/checkout@v4`,
`dtolnay/rust-toolchain@stable`) and declare no top-level `permissions:` block (default
token is broad). Prebuilt `dist/*.zip` are committed with the SHA-256 **inside the same
zip** (`package-native.py`), so the checksum is not an independent integrity control and
there is no detached signature over the archive.
- Fix: pin actions by commit SHA; add least-privilege `permissions:`; publish a detached
  signature (the Ed25519 tooling already exists) rather than an in-archive hash.

---

## LOW / latent / reliability

- **L1 (Confirmed).** `native/kernel/src/nvme.rs` always uses CID 0 and does not reset
  the queue after a timeout; a late completion can be matched to the next command →
  stale/wrong data. Reliability, not directly security.
- **L2 (Confirmed).** Native IDT has no handlers for vectors 39/47 (spurious IRQ7/15);
  NMI and machine-check lack an IST. A spurious IRQ or nested fault can become a fatal
  kernel fault (availability).
- **L3 (Confirmed).** Native `WRITE` syscall forwards unfiltered bytes to the serial
  console with no capability, allowing terminal-escape injection / spoofed login text on
  a serial console.
- **L4 (Confirmed).** `scripts/sign-artifact.py` protects the generated signing key with
  POSIX mode `0o600`, which is a no-op on Windows. The dev key
  `local/boot-signing/development-ed25519.pem` is on an NTFS path where
  `Authenticated Users` has Modify (`icacls` confirmed) — fine for a *development* key,
  but the script's own hardening is ineffective on this platform.
- **L5 (latent, Confirmed by code).** `vendor/embedded-tls/src/pki.rs` verifier is not
  wired into the browser (the browser uses its own verifier in `crypto.rs`), but as code
  it has weaknesses: no CA `basicConstraints` check, CN fallback even when SANs exist, and
  `unwrap()` on peer-supplied keys. Dead for now; a hazard if ever enabled.
- **L6 (Suspected).** Browser TLS passes no CR/revocation data, so revoked certs are
  accepted. Common for embedded clients; note it.

---

## Looked sound on reading
Ed25519 manifest/loader verification and the UEFI loader's ELF + memory-map checks;
native syscall pointer validation and SMAP handling; VMA/ELF parsing; path
canonicalisation (`Name`/`from_path` reject `..` and enforce the charset);
native account DB parsing + constant-time compare; file-crypto AEAD construction;
egress firewall; ACPI parser; UHCI bounds; `native-update.py`; the patched
embedded-tls handshake ordering (Certificate, CertificateVerify and Finished all
required); the GGUF decoder/tokenizer (bounded, overflow-checked, fuzz-tested);
`hardroxide-fat` directory/cluster walks (cycle-bounded, cluster-range checked).

## Not covered / not run
- No build, unit tests, QEMU boot, or end-to-end PoC completed. H1's physical-keyboard
  overflow path and M2's thread scope are the two I would confirm next in QEMU.
- `cargo audit` not run (`cargo-audit` not installed); reachability of H3 advisories not
  proven.
- Not fully read: `crates/ui`, parts of `crates/apps` UI (`files_ui`, `places`,
  `environment`), `crates/desktop` render/png/capture, tiny-loader asm, several
  embedded-tls modules beyond those cited, `native/desktop` full tree.
