#![no_std]
#![no_main]

use core::panic::PanicInfo;
use zi_apps::Calculator;
use zi_native_desktop::{Frame, Path};
use zi_ui::*;
use ziy_native_sdk as sys;

const COLORS: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (82, 79, 75),
    (135, 130, 124),
    (198, 194, 186),
    (230, 227, 220),
    (255, 255, 255),
    (75, 75, 75),
    (132, 67, 34),
    (198, 120, 66),
    (48, 77, 79),
    (38, 60, 103),
    (76, 140, 193),
    (180, 45, 38),
    (52, 154, 73),
    (230, 186, 70),
    (110, 104, 95),
];
const LABELS: [&[u8]; 7] = [
    b"Files",
    b"Calculator",
    b"Clock",
    b"Settings",
    b"Tasks",
    b"Browser",
    b"Shell",
];
const KEYS: [[u8; 4]; 4] = [*b"789/", *b"456*", *b"123-", *b"0.=+"];
const EDIT_BYTES: usize = 8192;
const ROWS: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum View {
    Home,
    Files,
    Calculator,
    Clock,
    Settings,
    Tasks,
    Browser,
    Shell,
}
impl View {
    fn from_index(index: usize) -> Self {
        [
            Self::Files,
            Self::Calculator,
            Self::Clock,
            Self::Settings,
            Self::Tasks,
            Self::Browser,
            Self::Shell,
        ][index]
    }
    fn title(self) -> &'static [u8] {
        match self {
            Self::Home => b"Desktop",
            Self::Files => LABELS[0],
            Self::Calculator => LABELS[1],
            Self::Clock => LABELS[2],
            Self::Settings => LABELS[3],
            Self::Tasks => LABELS[4],
            Self::Browser => LABELS[5],
            Self::Shell if cfg!(feature = "recovery") => b"Recovery",
            Self::Shell => LABELS[6],
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum FileMode {
    List,
    NameFile,
    NameDirectory,
    Edit,
    Preview,
    Delete,
}

struct Desktop {
    view: View,
    calc: Calculator,
    path: Path,
    first: u64,
    selected: usize,
    entries: [sys::DirectoryEntry; ROWS],
    count: usize,
    mounted: bool,
    file_mode: FileMode,
    file_path: Path,
    input: [u8; 96],
    input_len: usize,
    edit: [u8; EDIT_BYTES],
    edit_len: usize,
    dirty_file: bool,
    new_file: bool,
    status: &'static [u8],
    dark: bool,
    shell_lines: [[u8; 60]; 9],
    shell_count: usize,
}
impl Desktop {
    const fn new() -> Self {
        Self {
            view: View::Home,
            calc: Calculator::new(),
            path: Path::root(),
            first: 0,
            selected: 0,
            entries: [sys::DirectoryEntry::empty(); ROWS],
            count: 0,
            mounted: false,
            file_mode: FileMode::List,
            file_path: Path::root(),
            input: [0; 96],
            input_len: 0,
            edit: [0; EDIT_BYTES],
            edit_len: 0,
            dirty_file: false,
            new_file: false,
            status: b"",
            dark: false,
            shell_lines: [[0; 60]; 9],
            shell_count: 0,
        }
    }
    fn open(&mut self, view: View) {
        if self.view == View::Files && self.file_mode == FileMode::Edit && self.dirty_file {
            self.status = b"Save or discard the current edit first";
            return;
        }
        self.view = view;
        self.status = b"";
        self.input_len = 0;
        if view == View::Files {
            self.file_mode = FileMode::List;
            self.reload();
        }
        if view == View::Shell && self.shell_count == 0 {
            self.shell_line(if cfg!(feature = "recovery") {
                b"Recovery console. Type help for commands."
            } else {
                b"Native shell. Type help for commands."
            });
        }
    }
    fn reload(&mut self) {
        self.count = 0;
        self.mounted = true;
        for i in 0..ROWS {
            match sys::directory_entry(
                self.path.as_str(),
                self.first + i as u64,
                &mut self.entries[i],
            ) {
                Ok(true) => self.count += 1,
                Ok(false) => break,
                Err(()) => {
                    self.mounted = false;
                    break;
                }
            }
        }
        self.selected = self.selected.min(self.count.saturating_sub(1));
    }
    fn selected_path(&self) -> Option<Path> {
        let entry = self.entries.get(self.selected)?;
        if self.selected >= self.count {
            return None;
        }
        self.path.join(&entry.name[..usize::from(entry.name_bytes)])
    }
    fn open_selected(&mut self) {
        let Some(path) = self.selected_path() else {
            return;
        };
        if self.entries[self.selected].flags & 1 != 0 {
            self.path = path;
            self.first = 0;
            self.selected = 0;
            self.reload();
            return;
        }
        let Ok(mut file) = sys::File::open(path.as_str(), sys::OpenMode::Read) else {
            self.status = b"Could not open file";
            return;
        };
        let Ok(size) = file.size() else {
            self.status = b"Could not read file size";
            return;
        };
        self.edit_len = 0;
        let limit = (size as usize).min(EDIT_BYTES);
        while self.edit_len < limit {
            let end = (self.edit_len + sys::MAX_FILE_TRANSFER).min(limit);
            match file.read(&mut self.edit[self.edit_len..end]) {
                Ok(n) if n != 0 => self.edit_len += n,
                _ => {
                    self.status = b"Could not read file";
                    return;
                }
            }
        }
        self.file_path = path;
        self.file_mode = if size as usize > EDIT_BYTES {
            FileMode::Preview
        } else {
            FileMode::Edit
        };
        self.dirty_file = false;
        self.new_file = false;
        self.status = if self.file_mode == FileMode::Preview {
            b"Read-only preview of first 8 KiB"
        } else {
            b""
        };
    }
    fn save_edit(&mut self) {
        let mode = if self.new_file {
            sys::OpenMode::CreateNew
        } else {
            sys::OpenMode::Write
        };
        let Ok(mut file) = sys::File::open(self.file_path.as_str(), mode) else {
            self.status = b"Could not open file for writing";
            return;
        };
        self.new_file = false;
        let mut offset = 0;
        while offset < self.edit_len {
            let end = (offset + sys::MAX_FILE_TRANSFER).min(self.edit_len);
            match file.write(&self.edit[offset..end]) {
                Ok(n) if n != 0 => offset += n,
                _ => {
                    self.status = b"Write failed; file may be incomplete";
                    return;
                }
            }
        }
        if file.close().is_ok() {
            self.dirty_file = false;
            self.status = b"Saved";
            let _ = sys::write(b"ZIYOU native: desktop file saved\n");
        } else {
            self.status = b"Could not flush file";
        }
    }
    fn name_key(&mut self, key: u8) {
        match key {
            27 => {
                self.file_mode = FileMode::List;
                self.input_len = 0;
            }
            8 => self.input_len = self.input_len.saturating_sub(1),
            b'\n' => {
                let Some(path) = self.path.join(&self.input[..self.input_len]) else {
                    self.status = b"Invalid name";
                    return;
                };
                if sys::File::open(path.as_str(), sys::OpenMode::Read).is_ok() {
                    self.status = b"File already exists";
                    return;
                }
                if self.file_mode == FileMode::NameDirectory {
                    self.status = if sys::create_directory(path.as_str()).is_ok() {
                        b"Folder created"
                    } else {
                        b"Could not create folder"
                    };
                    self.file_mode = FileMode::List;
                    self.reload();
                } else {
                    self.file_path = path;
                    self.edit_len = 0;
                    self.dirty_file = true;
                    self.new_file = true;
                    self.file_mode = FileMode::Edit;
                    self.status = b"Ctrl+S saves the file";
                }
                self.input_len = 0;
            }
            32..=126 if self.input_len < self.input.len() => {
                self.input[self.input_len] = key;
                self.input_len += 1;
            }
            _ => {}
        }
    }
    fn file_key(&mut self, key: u8) {
        match self.file_mode {
            FileMode::NameFile | FileMode::NameDirectory => self.name_key(key),
            FileMode::Delete => {
                if key == b'y' || key == b'Y' {
                    self.status = match self.selected_path() {
                        Some(p) if sys::remove_path(p.as_str()).is_ok() => b"Deleted",
                        _ => b"Could not delete",
                    };
                    self.file_mode = FileMode::List;
                    self.reload();
                } else {
                    self.file_mode = FileMode::List;
                    self.status = b"Cancelled";
                }
            }
            FileMode::Edit => match key {
                19 => self.save_edit(),
                27 if !self.dirty_file => {
                    self.file_mode = FileMode::List;
                    self.status = b"";
                    self.reload();
                }
                27 => {
                    self.status = b"Ctrl+S saves. Ctrl+D discards.";
                }
                4 => {
                    self.dirty_file = false;
                    self.file_mode = FileMode::List;
                    self.status = b"Edit discarded";
                    self.reload();
                }
                8 if self.edit_len != 0 => {
                    self.edit_len -= 1;
                    self.dirty_file = true;
                }
                10 | 32..=126 if self.edit_len < self.edit.len() => {
                    self.edit[self.edit_len] = key;
                    self.edit_len += 1;
                    self.dirty_file = true;
                }
                _ => {}
            },
            FileMode::Preview if key == 27 => {
                self.file_mode = FileMode::List;
                self.status = b"";
            }
            FileMode::List => match key {
                27 | 8 => {
                    self.path = self.path.parent();
                    self.first = 0;
                    self.selected = 0;
                    self.reload();
                }
                sys::KEY_UP => {
                    if self.selected > 0 {
                        self.selected -= 1;
                    } else if self.first > 0 {
                        self.first -= 1;
                        self.reload();
                    }
                }
                sys::KEY_DOWN => {
                    if self.selected + 1 < self.count {
                        self.selected += 1;
                    } else if self.count == ROWS {
                        let mut next = sys::DirectoryEntry::empty();
                        if sys::directory_entry(
                            self.path.as_str(),
                            self.first + ROWS as u64,
                            &mut next,
                        ) == Ok(true)
                        {
                            self.first += 1;
                            self.reload();
                        }
                    }
                }
                b'\n' => self.open_selected(),
                b'n' | b'N' => {
                    self.file_mode = FileMode::NameFile;
                    self.input_len = 0;
                }
                b'f' | b'F' => {
                    self.file_mode = FileMode::NameDirectory;
                    self.input_len = 0;
                }
                b'd' | b'D' if self.count != 0 => self.file_mode = FileMode::Delete,
                b'r' | b'R' => {
                    self.reload();
                    self.status = b"Refreshed";
                }
                _ => {}
            },
            _ => {}
        }
    }
    fn shell_line(&mut self, line: &[u8]) {
        if self.shell_count == self.shell_lines.len() {
            self.shell_lines.copy_within(1.., 0);
            self.shell_count -= 1;
        }
        let row = &mut self.shell_lines[self.shell_count];
        row.fill(0);
        let n = line.len().min(row.len());
        row[..n].copy_from_slice(&line[..n]);
        self.shell_count += 1;
    }
    fn shell_execute(&mut self) {
        let input = self.input;
        let line = &input[..self.input_len];
        self.shell_line(line);
        let split = line.iter().position(|&b| b == b' ').unwrap_or(line.len());
        let command = &line[..split];
        let arg = if split < line.len() {
            &line[split + 1..]
        } else {
            b""
        };
        if cfg!(feature = "recovery")
            && !matches!(
                command,
                b"" | b"help"
                    | b"ls"
                    | b"cat"
                    | b"cp"
                    | b"free"
                    | b"clear"
                    | b"lock"
                    | b"logout"
                    | b"shutdown"
            )
        {
            self.shell_line(b"Command unavailable in recovery");
            let _ = sys::write(b"ZIYOU native: recovery command denied\n");
            self.input_len = 0;
            return;
        }
        let path = Path::parse(arg);
        match command {
            b"" => {}
            b"help" => self.shell_line(if cfg!(feature = "recovery") {
                b"help ls cat cp free clear lock logout shutdown"
            } else {
                b"help ls cat cp mkdir rm free clear lock logout shutdown"
            }),
            b"shutdown" if arg == b"confirm" => {
                let _ = sys::power_off();
                self.shell_line(b"Shutdown unavailable or storage could not be synced");
            }
            b"shutdown" => self.shell_line(b"Usage: shutdown confirm"),
            b"lock" => {
                if sys::session_lock().is_err() {
                    self.shell_line(b"Session locking unavailable");
                }
            }
            b"logout" => {
                if sys::session_logout().is_err() {
                    self.shell_line(b"Session logout unavailable");
                }
            }
            b"clear" => {
                self.shell_count = 0;
                self.shell_lines.fill([0; 60]);
            }
            b"free" => {
                let mut line = [0; 60];
                let prefix = b"Free pages: ";
                line[..prefix.len()].copy_from_slice(prefix);
                let mut digits = [0; 10];
                let d = decimal(sys::free_pages() as u32, &mut digits);
                line[prefix.len()..prefix.len() + d.len()].copy_from_slice(d);
                self.shell_line(&line[..prefix.len() + d.len()]);
            }
            b"ls" if path.is_some() => {
                let path = path.unwrap();
                for index in 0..64 {
                    let mut e = sys::DirectoryEntry::empty();
                    match sys::directory_entry(path.as_str(), index, &mut e) {
                        Ok(true) => self.shell_line(&e.name[..usize::from(e.name_bytes)]),
                        Ok(false) => break,
                        Err(()) => {
                            self.shell_line(b"Cannot read directory");
                            break;
                        }
                    }
                }
            }
            b"cat" if !arg.is_empty() && path.is_some() => {
                match sys::File::open(path.unwrap().as_str(), sys::OpenMode::Read) {
                    Ok(mut file) => {
                        let mut buf = [0; 60];
                        for _ in 0..9 {
                            match file.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => self.shell_line(&buf[..n]),
                                Err(()) => {
                                    self.shell_line(b"Read failed");
                                    break;
                                }
                            }
                        }
                    }
                    Err(()) => self.shell_line(b"Cannot open file"),
                }
            }
            b"mkdir" | b"rm" if !arg.is_empty() && path.is_some() => {
                let p = path.unwrap();
                let result = if command == b"mkdir" {
                    sys::create_directory(p.as_str())
                } else {
                    sys::remove_path(p.as_str())
                };
                self.shell_line(if result.is_ok() {
                    b"Done"
                } else {
                    b"Operation failed"
                });
            }
            b"cp" => {
                let paths = arg.iter().position(|&b| b == b' ').and_then(|split| {
                    Some((Path::parse(&arg[..split])?, Path::parse(&arg[split + 1..])?))
                });
                match paths {
                    Some((src, dst)) if !src.is_root() && !dst.is_root() => {
                        if sys::copy_file(src.as_str(), dst.as_str()).is_ok() {
                            self.shell_line(b"Copied");
                            let _ = sys::write(b"ZIYOU native: desktop file copied\n");
                        } else {
                            self.shell_line(b"Copy failed; destination must be new");
                        }
                    }
                    _ => self.shell_line(b"Usage: cp source destination"),
                }
            }
            _ => self.shell_line(b"Unknown command or invalid path"),
        }
        self.input_len = 0;
    }
    fn shell_key(&mut self, key: u8) {
        match key {
            b'\n' => self.shell_execute(),
            8 => self.input_len = self.input_len.saturating_sub(1),
            32..=126 if self.input_len < self.input.len() => {
                self.input[self.input_len] = key;
                self.input_len += 1;
            }
            _ => {}
        }
    }
    fn key(&mut self, key: u8) {
        if cfg!(feature = "recovery") {
            self.shell_key(key);
            return;
        }
        if (sys::KEY_F1..sys::KEY_F1 + 7).contains(&key) {
            self.open(View::from_index(usize::from(key - sys::KEY_F1)));
            return;
        }
        if key == 27 && self.view != View::Home && self.view != View::Files {
            self.open(View::Home);
            return;
        }
        match self.view {
            View::Home if (b'1'..=b'7').contains(&key) => {
                self.open(View::from_index(usize::from(key - b'1')))
            }
            View::Files => self.file_key(key),
            View::Calculator => self.calc.input(key),
            View::Settings if key == b'1' => self.dark = !self.dark,
            View::Shell => self.shell_key(key),
            _ => {}
        }
    }
    fn click(&mut self, x: usize, y: usize) {
        if cfg!(feature = "recovery") {
            return;
        }
        if self.view == View::Home {
            for i in 0..7 {
                let (left, top) = (24 + i % 4 * 150, 86 + i / 4 * 133);
                if (left..left + 132).contains(&x) && (top..top + 110).contains(&y) {
                    self.open(View::from_index(i));
                    return;
                }
            }
        } else {
            if (550..580).contains(&x) && (42..66).contains(&y) {
                self.open(View::Home);
                return;
            }
            match self.view {
                View::Files if self.file_mode == FileMode::List => {
                    if (100..130).contains(&y) {
                        if (70..146).contains(&x) {
                            self.file_key(8);
                        } else if (155..231).contains(&x) {
                            self.file_key(b'n');
                        } else if (240..326).contains(&x) {
                            self.file_key(b'f');
                        } else if (335..411).contains(&x) {
                            self.file_key(b'r');
                        }
                    } else if (148..348).contains(&y) {
                        let row = (y - 148) / 20;
                        if row < self.count {
                            self.selected = row;
                        }
                    } else if (372..398).contains(&y) && (70..160).contains(&x) {
                        self.open_selected();
                    }
                }
                View::Calculator if (166..318).contains(&y) && (176..400).contains(&x) => {
                    let (col, row) = ((x - 176) / 56, (y - 166) / 38);
                    if row < 4 && col < 4 {
                        self.calc.input(KEYS[row][col]);
                    }
                }
                View::Calculator if (328..354).contains(&y) && (176..248).contains(&x) => {
                    self.calc.input(b'C');
                }
                View::Settings if (142..170).contains(&y) => self.dark = !self.dark,
                _ => {}
            }
        }
        if y >= 450 && x < 95 {
            self.open(View::Home);
        }
    }
    fn draw(&self, f: &mut Frame, mouse: (u16, u16), clock: u32) {
        f.fill(0, 0, 640, 480, DESKTOP);
        f.fill(0, 0, 640, 59, TITLE);
        f.fill(0, 57, 640, 2, TITLE_LIGHT);
        f.text(24, 13, WHITE, b"ZIYOU");
        f.text(
            24,
            32,
            WHITE,
            if cfg!(feature = "recovery") {
                b"Recovery environment"
            } else {
                b"Native desktop"
            },
        );
        if self.view == View::Home {
            for (i, label) in LABELS.iter().enumerate() {
                let (x, y) = (24 + i % 4 * 150, 86 + i / 4 * 133);
                f.bevel(x, y, 132, 110, false);
                f.fill(
                    x + 41,
                    y + 12,
                    50,
                    50,
                    [BLUE, GREEN, TITLE_LIGHT, SHADOW, SELECT, RED, BORDER][i],
                );
                f.fill(x + 45, y + 16, 42, 42, FACE);
                f.text(x + 62, y + 28, BLACK, &[(b'1' + i as u8)]);
                f.text(x + (132 - label.len() * 8) / 2, y + 77, BLACK, label);
            }
            f.text(24, 376, WHITE, b"Choose an application or press F1-F7.");
        } else {
            f.bevel(44, 38, 552, 400, false);
            f.fill(50, 44, 540, 24, TITLE);
            f.text(60, 48, WHITE, self.view.title());
            if !cfg!(feature = "recovery") {
                f.button(552, 44, 34, b"X");
            }
            match self.view {
                View::Files => self.draw_files(f),
                View::Calculator => {
                    f.bevel(176, 112, 224, 38, true);
                    let mut buf = [0; 20];
                    let text = self.calc.format(&mut buf);
                    f.text(388usize.saturating_sub(text.len() * 8), 122, BLACK, text);
                    for (r, row) in KEYS.iter().enumerate() {
                        for (c, key) in row.iter().enumerate() {
                            f.button(176 + c * 56, 166 + r * 38, 52, &[*key]);
                        }
                    }
                    f.button(176, 328, 72, b"Clear");
                }
                View::Clock => {
                    f.text(80, 104, BLACK, b"System clock");
                    f.bevel(80, 138, 260, 52, true);
                    f.text(100, 155, BLACK, &clock_bytes(clock, true));
                    f.text(80, 222, MUTED, b"Time is read from the PC real-time clock.");
                }
                View::Settings => {
                    f.text(80, 104, BLACK, b"Appearance");
                    f.button(
                        80,
                        140,
                        180,
                        if self.dark {
                            b"Use light theme"
                        } else {
                            b"Use dark theme"
                        },
                    );
                    f.text(80, 202, MUTED, b"Press 1 to change the theme.");
                    f.text(80, 244, BLACK, b"Display: VGA 640 x 480");
                    if let Some((width, height)) = sys::firmware_display_size() {
                        let mut digits = [0; 10];
                        f.text(80, 272, MUTED, b"Firmware mode");
                        f.text(220, 272, BLACK, decimal(width, &mut digits));
                        f.text(270, 272, BLACK, b"x");
                        f.text(286, 272, BLACK, decimal(height, &mut digits));
                    }
                }
                View::Tasks => {
                    f.text(80, 104, BLACK, b"Native processes");
                    let mut digits = [0; 10];
                    let mut y = 136;
                    for index in 0..2 {
                        let Ok(Some(info)) = sys::process_info(index) else { continue; };
                        f.text(80, y, BLACK, b"PID");
                        f.text(112, y, BLACK, decimal(info.id as u32, &mut digits));
                        let state: &[u8] = match info.state {
                            sys::PROCESS_RUNNING => b"Running",
                            sys::PROCESS_READY => b"Ready",
                            sys::PROCESS_SLEEPING => b"Sleeping",
                            sys::PROCESS_INPUT_WAIT => b"Waiting for input",
                            sys::PROCESS_MAILBOX_WAIT => b"Waiting for message",
                            sys::PROCESS_JOIN_WAIT => b"Waiting for thread",
                            sys::PROCESS_EXITED => b"Exited",
                            _ => b"Unknown",
                        };
                        f.text(160, y, MUTED, state);
                        y += 26;
                        f.text(80, y, BLACK, b"Committed pages");
                        f.text(280, y, BLACK, decimal(info.committed_pages as u32, &mut digits));
                        y += 26;
                        f.text(80, y, BLACK, b"Peak pages");
                        f.text(280, y, BLACK, decimal(info.peak_pages as u32, &mut digits));
                        y += 26;
                        f.text(80, y, BLACK, b"Allocation failures");
                        f.text(280, y, BLACK, decimal(info.failed_requests.min(u32::MAX as u64) as u32, &mut digits));
                        y += 32;
                    }
                    f.text(80, y, BLACK, b"Free physical pages");
                    f.text(
                        280,
                        y,
                        BLACK,
                        decimal(sys::free_pages() as u32, &mut digits),
                    );
                }
                View::Browser => {
                    f.text(80, 104, BLACK, b"Browser");
                    f.text(
                        80,
                        140,
                        MUTED,
                        b"Native Browser networking is not connected.",
                    );
                    f.text(
                        80,
                        164,
                        MUTED,
                        b"The 32-bit desktop includes the HTTPS browser.",
                    );
                }
                View::Shell => {
                    f.bevel(70, 90, 500, 284, true);
                    for i in 0..self.shell_count {
                        let row = &self.shell_lines[i];
                        let n = row.iter().position(|&b| b == 0).unwrap_or(row.len());
                        f.text(82, 102 + i * 25, BLACK, &row[..n]);
                    }
                    f.text(82, 390, BLACK, b">");
                    f.text(98, 390, BLACK, &self.input[..self.input_len]);
                }
                View::Home => {}
            }
            if !self.status.is_empty() {
                f.text(70, 410, RED, self.status);
            }
        }
        f.bevel(0, 450, 640, 30, false);
        f.button(4, 452, 90, b"Desktop");
        f.text(112, 457, BLACK, self.view.title());
        f.bevel(550, 452, 85, 26, true);
        f.text(556, 457, BLACK, &clock_bytes(clock, true));
        let (mx, my) = (usize::from(mouse.0), usize::from(mouse.1));
        for row in 0..13 {
            f.fill(mx, my + row, row / 2 + 1, 1, BLACK);
            if row > 1 {
                f.fill(mx + 1, my + row, row / 2, 1, WHITE);
            }
        }
    }
    fn draw_files(&self, f: &mut Frame) {
        f.text(70, 76, BLACK, self.path.bytes());
        match self.file_mode {
            FileMode::List => {
                for (x, w, label) in [
                    (70, 76, b"Up" as &[u8]),
                    (155, 76, b"New"),
                    (240, 86, b"Folder"),
                    (335, 76, b"Refresh"),
                ] {
                    f.button(x, 100, w, label);
                }
                f.bevel(70, 144, 500, 212, true);
                if !self.mounted {
                    f.text(82, 158, MUTED, b"No FAT32 data volume is available.");
                }
                for i in 0..self.count {
                    let e = &self.entries[i];
                    let y = 148 + i * 20;
                    if i == self.selected {
                        f.fill(76, y, 488, 20, SELECT);
                    }
                    let ink = if i == self.selected { WHITE } else { BLACK };
                    f.text(
                        84,
                        y + 2,
                        ink,
                        if e.flags & 1 != 0 { b"DIR" } else { b"FILE" },
                    );
                    let n = usize::from(e.name_bytes).min(40);
                    f.text(132, y + 2, ink, &e.name[..n]);
                }
                f.button(70, 372, 90, b"Open");
                f.text(180, 378, MUTED, b"Enter opens, D deletes, N creates.");
            }
            FileMode::NameFile | FileMode::NameDirectory => {
                f.text(
                    70,
                    130,
                    BLACK,
                    if self.file_mode == FileMode::NameFile {
                        b"New file name"
                    } else {
                        b"New folder name"
                    },
                );
                f.bevel(70, 162, 500, 34, true);
                f.text(80, 171, BLACK, &self.input[..self.input_len]);
                f.text(70, 216, MUTED, b"Enter confirms. Esc cancels.");
            }
            FileMode::Delete => {
                f.text(70, 140, RED, b"Delete selected entry? Press Y to confirm.");
                f.text(70, 170, MUTED, b"Any other key cancels.");
            }
            FileMode::Edit | FileMode::Preview => {
                f.text(70, 102, BLACK, self.file_path.bytes());
                f.bevel(70, 130, 500, 242, true);
                for (i, line) in self.edit[..self.edit_len]
                    .split(|&b| b == b'\n')
                    .take(11)
                    .enumerate()
                {
                    f.text(80, 138 + i * 20, BLACK, &line[..line.len().min(60)]);
                }
                f.text(
                    70,
                    382,
                    MUTED,
                    if self.file_mode == FileMode::Preview {
                        b"Esc returns to the list."
                    } else {
                        b"Ctrl+S saves, Ctrl+D discards, Esc returns."
                    },
                );
            }
        }
    }
}

static mut DESKTOP_STATE: Desktop = Desktop::new();
#[cfg(not(feature = "low-memory"))]
static mut PIXELS: [u8; sys::VIDEO_BYTES] = [0; sys::VIDEO_BYTES];
#[cfg(feature = "low-memory")]
static mut PIXELS: [u8; sys::VIDEO_BAND_BYTES] = [0; sys::VIDEO_BAND_BYTES];

#[cfg(not(feature = "low-memory"))]
fn render(desktop: &Desktop, mouse: (u16, u16), clock: u32) -> bool {
    let pixels = unsafe { &mut *(&raw mut PIXELS) };
    let mut frame = Frame::new(pixels);
    desktop.draw(&mut frame, mouse, clock);
    sys::video_present(frame.bytes(), (0, 0, 640, 480)).is_ok()
}

#[cfg(feature = "low-memory")]
fn render(desktop: &Desktop, mouse: (u16, u16), clock: u32) -> bool {
    let pixels = unsafe { &mut *(&raw mut PIXELS) };
    for top in (0..sys::VIDEO_HEIGHT).step_by(sys::VIDEO_BAND_HEIGHT) {
        let mut frame = Frame::band(pixels, top).unwrap();
        desktop.draw(&mut frame, mouse, clock);
        if sys::video_present_band(frame.bytes(), top).is_err() { return false; }
    }
    true
}

fn palette(dark: bool) {
    let mut colors = COLORS;
    if dark {
        colors[BLACK as usize] = (235, 235, 235);
        colors[SHADOW as usize] = (23, 23, 23);
        colors[BORDER as usize] = (65, 65, 65);
        colors[FACE as usize] = (52, 52, 52);
        colors[LIGHT as usize] = (79, 79, 79);
        colors[MUTED as usize] = (192, 192, 192);
    }
    for (index, color) in colors.into_iter().enumerate() {
        let _ = sys::video_palette(index as u8, color);
    }
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
extern "C" fn _start() -> ! {
    if sys::video_init().is_err() {
        sys::exit(1);
    }
    palette(false);
    let d = unsafe { &mut *(&raw mut DESKTOP_STATE) };
    if let Ok(info) = sys::session_info() {
        if info.admin == 0 && (1..=24).contains(&info.name_bytes) {
            let mut home = [0u8; 30];
            home[..6].copy_from_slice(b"/home/");
            let n = info.name_bytes as usize;
            home[6..6 + n].copy_from_slice(&info.name[..n]);
            if let Some(path) = Path::parse(&home[..6 + n]) {
                d.path = path;
            }
        }
    }
    if cfg!(feature = "recovery") {
        d.open(View::Shell);
    }
    let mut mouse = (320, 240, 0);
    let mut clock = u32::MAX;
    let mut redraw = true;
    let mut dark = false;
    let mut announced = false;
    let mut shown = View::Home;
    loop {
        let position = sys::pointer();
        if position != mouse {
            if position.2 & 1 != 0 && mouse.2 & 1 == 0 {
                d.click(position.0 as usize, position.1 as usize);
            }
            mouse = position;
            redraw = true;
        }
        while let Some(key) = sys::poll_key() {
            d.key(key);
            redraw = true;
        }
        let now = sys::clock_time();
        if now != clock {
            clock = now;
            redraw = true;
        }
        if dark != d.dark {
            dark = d.dark;
            palette(dark);
            redraw = true;
        }
        if redraw {
            if render(d, (mouse.0, mouse.1), clock) {
                if !announced {
                    let _ = sys::write(if cfg!(feature = "recovery") {
                        b"ZIYOU native: RECOVERY_READY\n"
                    } else {
                        b"ZIYOU native: DESKTOP_READY\n"
                    });
                    announced = true;
                }
                if shown != d.view {
                    let _ = sys::write(b"ZIYOU native: VIEW ");
                    let _ = sys::write(d.view.title());
                    let _ = sys::write(b"\n");
                    shown = d.view;
                }
            }
            redraw = false;
        }
        let _ = sys::wait_input(1000);
    }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    sys::exit(255)
}
