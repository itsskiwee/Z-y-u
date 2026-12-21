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

Super+L sets a local passphrase on first use. The lock protects the current
desktop session. Boot authentication, file permissions, and protection against
offline disk access remain unimplemented.

## Files

Files opens in /data. Use the tabs and the breadcrumb below the list to move
between folders. Backspace goes to the parent. Right-click a file for actions.
The keyboard also supports N for a file, F for a folder, R for rename, B for a
bulk prefix rename, Z for ZIP creation, T for Trash, U for undo, and H for
system-file visibility. Space marks files for a batch operation.

Open Places below the file list to browse recent files and bookmarked folders.
V opens recent files, K opens bookmarks, and A bookmarks the current data
folder. Select an entry and press Enter to open it. Press D to remove it from
the list. Places stores up to six recent files and four bookmarks in one data
volume entry.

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

Tasks lists process memory and state. Select a task and confirm Force close
to close its window. The desktop process cannot be closed from Tasks.

## Current limits

The QEMU target has VGA graphics, PS/2 input, IDE storage, and an RTC. Wi-Fi,
Bluetooth, audio and per-application volume, display brightness, battery
telemetry, power profiles, camera and microphone indicators, and hardware
permission controls need additional drivers and system interfaces. General
PDF viewing, adjustable display scaling, update rollback, session restoration,
and background-service management remain open. Physical hardware is
unverified.

## Verification

From the repository root run

```powershell
.\scripts\build-uefi.ps1
python tests/boot.py
python tests/desktop.py
python tests/workflows.py
python tests/boot.py --quick-desktop
python tests/boot.py --quick-clipboard
python tests/uefi.py
python tests/uefi.py --iso --no-data
```

The BIOS tests use disposable data images. The UEFI tests require QEMU and
its EDK II firmware. See [UEFI boot media](uefi.md) for setup.
