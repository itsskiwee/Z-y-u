# Desktop guide

The desktop uses local applications and stores preferences on the writable data
disk. Create that disk with `python scripts/init-data.py NEW_FILE` and attach it
as the primary IDE slave. A read-only boot without the data disk cannot save
changes.

## Desktop

Right-click the desktop, a window, or a file for available actions. Drag a title
bar to move a window and drag its lower-right corner to resize it. Double-click
the title bar to maximize or restore. Drag to a screen edge or corner to snap.
Drag a desktop application icon onto the taskbar to pin it. Window placement
and pins are saved on the data disk.

| Shortcut | Action |
| --- | --- |
| Super+E, Super+T | Files, terminal |
| Super+L, Super+D | Lock, show desktop |
| Super+S, Super+I | Search, settings |
| Super+Left/Right | Snap to a half |
| Super+Up/Down after snapping | Snap to a quarter |
| Ctrl+Super+Left/Right | Switch virtual desktops |
| Alt+Tab | Switch windows |
| Ctrl+Shift+Esc | Tasks |
| Ctrl+Shift+V | Paste plain text |
| Print Screen | Save a screenshot |
| Super+Shift+S | Select a screenshot region |

The taskbar clock opens quick settings. Settings also controls dark mode,
automatic taskbar hiding, minimal effects, and the optional CPU and RAM
indicator. Its CPU value estimates activity from scheduler idle ticks. RAM
shows the used share of the application page pool. The clipboard panel is
available from quick settings.

Open Clock with F3 for the calendar. Use the arrow keys or the on-screen
buttons to change months and T to return to today.

Open Settings with F4, then select More. Press S to choose applications
to open at the next desktop start. Press B to export or import desktop
preferences and startup selections. The backup is stored on the data volume
as `zi-settings-backup`. Import asks for confirmation.

On the main Settings page, press H for hardware information or L for the
system log. The hardware page lists the CPU name, free memory and PCI functions
on bus zero. The log shows the most recent 64 boot, process start, exit and
fault events. Use the arrow keys to page through either view. The desktop
also warns when memory is low or at least ten of the twelve data slots are used.

Super+L sets a local passphrase on first use. The lock protects the current
desktop session. Boot authentication and protection against offline disk
access remain unimplemented.

## Files

Files opens in /data. Use the tabs and the breadcrumb below the list to move
between folders. Backspace goes to the parent. Right-click a file for actions.
The keyboard also supports N for a file, F for a folder, R for rename, B for a
bulk prefix rename, Z for ZIP creation, T for Trash, U for undo, and H for
system-file visibility. Space marks files for a batch operation.

Press S to cycle sorting, / to filter names and Esc to clear the filter.
Press P for the selected file's properties. In the text editor, Ctrl+F finds
text and Ctrl+R replaces all matches. Tab moves between the find and
replacement fields.

Open Places from the bottom of Files or press V for recent files and K for
bookmarks. Press A in a data folder to bookmark it. In Places, press D to
remove the selected entry. Bookmarks and recent files share one data slot and
are limited to four folders and six files. Press I to inspect storage by file
size, including system files and folders. The analyzer also shows occupied
slots and logical bytes.
Press E or click Terminal to open a shell in the current folder. If a shell is
already open, Files opens a new tab when space is available.

Ctrl+C and Ctrl+X copy or cut selected files inside Files. Navigate to a
destination and press Ctrl+V. The transfer dialog can pause or cancel between
files. Completed changes remain available to undo. Dropping files onto a
folder or another Data tab moves them. Copy path is available in the context
menu. Existing destinations are preserved.

Open a ZIP to extract individual entries or all supported entries into the
current folder. Extraction validates names and checksums and skips existing
files. Nested ZIP entries are extracted by their leaf name. Files can be
created or edited in the built-in text view. Drafts are saved for recovery.
Empty folders can be renamed or deleted. Folder deletion is permanent and
requires confirmation.

The writable volume has 12 entries and a 4 KiB limit per file, including
settings, recovery data, and Trash. ZIP archives must also fit this limit.
Screenshots are indexed PNGs. Complex captures that exceed 4 KiB can be
captured as a smaller region. The image viewer supports the indexed PNG format
used by screenshots.

## Terminal and tasks

In the terminal, Tab completes commands and filenames. Ctrl+K searches
history, Ctrl+N opens a tab, and Ctrl+J toggles split panes. Click a tab or
pane to focus it. Use `theme dark` or `theme light` to change the terminal
appearance. Type `help` for commands.

Use `stat FILE` to inspect a mode and `chmod 640 FILE` to change it.
The data volume enforces the owner read, write and execute bits. Directory
traversal requires execute permission, and creating or removing entries
requires write permission on the parent. Executing a data-volume ELF requires
read and execute permission. All applications currently share one identity
and can change modes on reachable entries. Group and other bits are stored for
future use. Older data-volume entries retain mode 777 until changed. New files
start at 666 and new directories at 777. The boot volume is read-only.
File manager copies and moves preserve modes. Shell `mv` preserves the source
mode.

The first write with mode support updates the data-volume format. Back up the
data image before upgrading. Older builds can reject the volume or recover an
earlier directory copy.

Tasks lists process memory and state. Select a task and confirm Force close
to close its window. The desktop process cannot be closed from Tasks.

## Browser

Use Ctrl+L to select the address, then enter an HTTPS URL. Ctrl+J and Ctrl+K
move between links. Tab cycles the address and navigation buttons. Back,
Forward and Reload are also available by clicking the buttons. History holds
the last 16 successful pages for the current browser session.

The browser requests an IPv4 address, gateway and DNS servers through DHCP.
It reports a timeout when no lease is available. The network stack currently
uses the QEMU NE2000 Ethernet driver.

## Current limits

The QEMU target has VGA graphics, PS/2 input, IDE storage, and an RTC. Wi-Fi,
Bluetooth, audio and per-application volume, display brightness, battery
telemetry, power profiles, camera and microphone indicators, and hardware
permission controls need additional drivers and system interfaces. General
PDF viewing, adjustable display scaling, automatic time synchronization, update
rollback, session restoration, and background-service management remain open.
Focus mode, portable settings, per-application resource limits, a network
monitor, and automatic temporary-file cleanup are also unavailable. Physical
hardware is unverified.

## Verification

From the repository root run

```powershell
.\scripts\build-uefi.ps1
python tests/boot.py
python tests/desktop.py
python tests/workflows.py
python tests/permissions.py
python tests/boot.py --quick-desktop
python tests/boot.py --quick-clipboard
python tests/uefi.py
python tests/uefi.py --iso --no-data
```

The BIOS tests use disposable data images. The UEFI tests require QEMU and
its EDK II firmware. See [UEFI boot media](uefi.md) for setup.
