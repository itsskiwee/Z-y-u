# Zìyóu

Zìyóu is a small Rust desktop operating system built on a vendored snapshot of
the Aunivra i686 kernel. The current target is a BIOS PC with 16 MiB of RAM,
standard VGA, a PS/2 mouse and keyboard, IDE storage, and an NE2000 Ethernet
adapter.

See [Feature status](FEATURE_STATUS.md) for the requested roadmap and the
current implementation limits. The [desktop guide](docs/desktop-guide.md) lists
shortcuts and file workflows.

The [experimental native x86-64 kernel](docs/native-kernel.md) boots from UEFI
and supports an opt-in graphical desktop. Build it with
`.\scripts\build-native.ps1 -Desktop`. The default desktop uses the 32-bit
kernel. The [six-phase native roadmap](docs/native-roadmap.md) tracks progress
and remaining work. The
[development checklist](docs/development-checklist.md) tracks all 201 items
and their remaining scope.

The [security coverage checklist](docs/security-coverage.md) records native
protections, verification commands and remaining production requirements.

The legacy desktop is intended for trusted applications. It does not provide
per-user filesystem ownership or isolation between trusted applications. The
native desktop remains experimental. Review the [audit checklist](docs/project-audit-checklist.md)
before deploying either build with sensitive data or publishing an image.

## Run

The Windows build uses Rust, Python 3, and QEMU. The pinned Rust toolchains can
be installed with

```powershell
rustup toolchain install 1.99.0-x86_64-pc-windows-gnu --profile minimal --target x86_64-unknown-none
rustup toolchain install nightly-2026-11-17-x86_64-pc-windows-gnu --profile minimal --component rust-src
.\scripts\build.ps1
.\scripts\run.ps1
```

Run those commands from the repository root. QEMU is located under MSYS2
UCRT64 or on `PATH`. The build creates `build/ziy-boot.img`. The first run
creates `local/ziy-data.img` and later runs retain its contents. Use
`./scripts/run.ps1 -TemporaryData` to discard writes from that session.
The boot disk is opened as a snapshot. Keep a copy of the data image to back up
your files.

A prebuilt image is available in [dist/ziy-boot.zip](dist/ziy-boot.zip).
It includes the image checksum. After rebuilding, run
`python scripts/package.py --development` to refresh an unsigned development package.

For x64 UEFI and ISO media, install the UEFI target and use the separate build.

```powershell
rustup target add x86_64-unknown-uefi --toolchain 1.99.0-x86_64-pc-windows-gnu
.\scripts\build-uefi.ps1
python tests/uefi.py
python tests/uefi.py --iso --no-data
python tests/uefi.py --bios
python scripts/package-uefi.py --development
```

See [UEFI boot media](docs/uefi.md) for the hybrid disk, ISO, and limitations.
Prebuilt UEFI media and checksums are in [dist/ziy-uefi.zip](dist/ziy-uefi.zip).

For the native kernel and example, run

```powershell
.\scripts\build-native.ps1 -Example
python tests/native.py --app
.\scripts\build-native.ps1 -InferenceExample
python tests/native_storage.py --inference
.\scripts\build-native.ps1 -TransformerExample
python tests/native_storage.py --transformer
.\scripts\build-native.ps1
```

The default native image and checksum are in [dist/ziy-native.zip](dist/ziy-native.zip).
Tracked archives predate the current verification gates. Rebuild and verify
their signatures before distributing them.
The packaging scripts require `--development` for unsigned archives. For a
signed release, pass `--key` and `--version`. This writes a signed manifest
beside the archive. Distribute the trusted public key fingerprint separately.

For a signed native preview, build with
`.\scripts\build-native.ps1 -Desktop -PublicPreview -SigningKey <boot-key.pem>`,
then package with `python scripts/package-native.py --key <release-key.pem> --version 1`.
The public preview has no account database or login protection. Authenticated
images and test builds remain private and are rejected by public packaging.
Run `.\scripts\verify.ps1` for the full build and regression suite.

## Desktop

Open Files, Calculator, Clock, Settings, Tasks, Browser, and Shell from the
desktop or Start menu. F1 through F7 open or focus them in that order. Tab
cycles open windows. Ctrl+arrow keys move the active window, and Ctrl+W closes
it. You can also drag title bars and use their buttons to minimize or close.

Win+S opens search, Win+E opens Files, Win+T opens Shell, and Win+I opens
Settings. Win+arrow tiles the active window. Ctrl+Win+left or right switches
workspaces, Win+D shows the desktop, and Alt+Tab switches windows.
Print Screen saves a PNG and Win+Shift+S selects a region. Screenshots share
the 4 KiB per-file storage limit. Open saved PNGs from Files.

Win+L sets up or opens the desktop lock. It uses a salted PBKDF2 passphrase
and requires writable storage and RDRAND. Once a passphrase is set, the
desktop also starts locked after a reboot or a crash. The data disk is not
encrypted, so the lock does not protect it from someone who can remove it.
If the stored passphrase is damaged, the desktop stays locked. System-wide
accounts remain open.
Ctrl+A, Ctrl+C, Ctrl+X and Ctrl+V support text in the browser address,
file editor and shell input, up to 1 KiB.

Files starts in the writable data volume. Press N to name a file, Enter to
edit, and Ctrl+S to save. Enter opens a selected file or folder. F creates a
folder, R renames, B adds a prefix to selected file names, and U undoes a
recent operation. Delete prompts before moving a file to Trash. T opens Trash,
where files can be restored or permanently deleted. Escape returns to the list.
The editor stores a recovery draft while typing. Use Z to create a ZIP from
selected files. Open a ZIP and press Enter to extract an entry or A to extract
all entries into the current folder. Ctrl+C, Ctrl+X and Ctrl+V copy and move
selected files between folders. Existing destinations are preserved. The data
volume has 12 shared file and directory entries, with up to 4 KiB per file and
a 32-byte path limit after `data/`. Folder renaming and deletion require an
empty folder. Root shows the read-only boot volume.
Use V for recent files, K for bookmarks, A to bookmark the current folder,
I for storage usage, and E to open a terminal in the current folder.

The calculator supports addition, subtraction, multiplication, and division
with three decimal places. The clock reads the PC real-time clock. In Settings,
1 toggles taskbar seconds, 2 changes the desktop color, and 3 toggles high
contrast. Tasks lists process pages and free physical pages. Select an
application and press Enter to request that its window close.
The optional taskbar indicator estimates CPU activity and application RAM use.

Shell supports help, clear, pwd, cd, ls, cat, echo, cp, mv, rm, grep, find,
ps, top, free, df, mount, mkdir, rmdir, fsck, chmod, stat, env, set, unset,
lspci, and source.
Use `set NAME=value` and `$NAME` or `${NAME}` to expand shell variables.
Up and down recall commands,
and left and right move the cursor. Pipes and output redirection are bounded
to 4 KiB. Scripts contain one command per line. The writable data volume supports
nested directories. `fsck` checks its directory records and file checksums.
Tab completes names. Ctrl+K searches history, Ctrl+N opens a tab, and Ctrl+J
toggles split view.
On a primary disk with a FAT32 partition, `ls /esp` and `cat /esp/PATH` read
8.3 names. FAT32 is read-only. `fatls` and `fatcat` are also available.

Use `shutdown confirm` or `reboot confirm` for guest power control. Shutdown
currently requires QEMU's PC ACPI interface.

## Browser

Enter a hostname or HTTPS URL and press Enter or Go. Hostnames use HTTPS
automatically. Ctrl+L selects the address, the arrow
keys or scrollbar buttons move through the page, and clicking a linked line
follows its link. Ctrl+J and Ctrl+K select the next and previous links.
Enter follows the selected link.
Tab cycles the address and navigation controls. Back, Forward and Reload
are available below the page.

The browser uses DNS, TCP, TLS 1.3, and WebPKI certificate validation with
Mozilla trust roots. Default builds do not check revocation. Optional strict
offline CRL checking is described in [security coverage](docs/security-coverage.md).
A loaded page's address always shows the end of its host name.
The PC clock must be set correctly in UTC. TLS requires
the CPU's RDRAND feature and fails if hardware entropy is unavailable.
The current renderer displays HTML and plain text with a CP437 bitmap font.
It supports redirects and chunked responses. The browser streams responses,
retaining up to 128 KiB of filtered content and reading at most 8 MiB on the
wire. A partial status appears when a limit is reached. TLS handshake messages
can span records, including the certificate chains used by Instagram.
JavaScript, CSS, images, forms, cookies, and a general-purpose modern web
engine remain unimplemented. Instagram's text response can be fetched over
verified HTTPS. Its interactive sign-in and feed are unavailable. The browser
obtains its IPv4 address, gateway and DNS servers through DHCP. The tested
Ethernet device is QEMU's NE2000 adapter.

## Graphics and memory

Window management, fonts, and application UI are in userspace. The kernel
exposes clipped VGA drawing primitives. The VGA controller expands colors and
pixel masks into its four hardware planes and scans them out. The CPU still
issues drawing commands and writes the VGA aperture. There is no modern GPU
driver or general GPU command API yet.

The desktop composes damaged regions in memory, compares them with the last
presented frame, and copies changed regions to VGA. This avoids displaying
intermediate drawing operations. The copy starts at vertical retrace when
available. VGA presentation can still tear during scanout. The two desktop
buffers use 300 KiB. Applications sleep while awaiting
input. The timer runs at 25 Hz and input packets are drained together. The
browser allocates its 1 MiB heap only when opened. The automated boot test runs
with exactly 16 MiB of guest RAM and reports free application pages after
opening the desktop programs.

On the development machine, the guest reported 13,776 KiB free with all six
programs open. A 10-second headless QEMU idle sample used 2.81% of one host
logical core. Emulator overhead affects that measurement. Physical hardware
and active browsing CPU usage remain unmeasured.

## Verification

```powershell
cargo test -p zi-apps --lib
cargo test -p zi-desktop --lib
cargo test -p zi-browser --lib
python scripts/make-font.py --check
python tests/boot.py
python tests/boot.py --https --url https://www.wikipedia.org/ --tls-reject
python tests/boot.py --quick-shell
python tests/boot.py --quick-env
python tests/boot.py --quick-dirs
python tests/boot.py --quick-fat
python tests/boot.py --quick-tasks
python tests/workflows.py
python tests/boot.py --quick-pci
python tests/boot.py --quick-desktop
python tests/boot.py --quick-clipboard
python tests/boot.py --quick-address
python tests/desktop.py
python tests/boot.py --quick-https instagram.com
python tests/boot.py --quick-reject
python tests/boot.py --quick-history
python tests/boot.py --quick-dhcp-timeout
python tests/permissions.py
python tests/workflows.py
python tests/boot.py --quick-power shutdown
python tests/boot.py --quick-power reboot
python tests/boot.py --measure-idle
```

The QEMU test checks mouse interaction, window titles, calculator output, file
editing, settings, and persistence across a reboot. The optional HTTPS checks need network access.
The rejection test also requires OpenSSL on `PATH`. Use
`--screenshots build/test-shots` to keep PPM screenshots. Set `QEMU` to the
QEMU executable if it is outside `PATH`.

## Source layout

- `crates/desktop` contains the window manager and renderer.
- `crates/ui` contains the shared drawing and input protocol.
- `crates/apps` contains Files, Calculator, Clock, Settings, and Tasks.
- `crates/browser` contains the network stack, TLS verifier, and text renderer.
- `vendor/aunivra` contains the kernel, loader, ABI, and upstream provenance.
- `vendor/terminus` contains the bitmap font source and its license.

Zìyóu is distributed under the repository's GPL version 3 license. The Aunivra
snapshot retains its MIT and Apache-2.0 licenses. The font uses the SIL Open
Font License 1.1. Cargo dependency notices are in
`THIRD_PARTY_NOTICES.txt` and can be regenerated with
`python scripts/licenses.py`.
