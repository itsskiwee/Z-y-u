#![no_std]
#![no_main]
use aunivra_tiny_abi::{entry, key as shortcut, user::{self, Args}, TaskInfo};
use core::fmt::{self, Write};
use zi_ui::*;
entry!(main);

const COLS: usize = 52;
const ROWS: usize = 15;
const HISTORY: usize = 8;
const LIMIT: usize = 4096;

struct Output {
    bytes: [u8; LIMIT],
    len: usize,
}
impl Output {
    fn new() -> Self { Self { bytes: [0; LIMIT], len: 0 } }
    fn add(&mut self, bytes: &[u8]) -> fmt::Result {
        if bytes.len() > LIMIT - self.len { return Err(fmt::Error); }
        self.bytes[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}
impl Write for Output {
    fn write_str(&mut self, s: &str) -> fmt::Result { self.add(s.as_bytes()) }
}

struct Shell {
    data: bool,
    lines: [[u8; COLS]; 64],
    count: usize,
    input: [u8; 128],
    len: usize,
    cursor: usize,
    selected: bool,
    history: [[u8; 128]; HISTORY],
    lengths: [usize; HISTORY],
    history_len: usize,
    history_pos: usize,
}
impl Shell {
    fn new() -> Self {
        let mut s = Self {
            data: true, lines: [[b' '; COLS]; 64], count: 0,
            input: [0; 128], len: 0, cursor: 0, selected: false,
            history: [[0; 128]; HISTORY], lengths: [0; HISTORY],
            history_len: 0, history_pos: 0,
        };
        s.line(b"Ziyou shell. Type help for commands.");
        s
    }
    fn line(&mut self, bytes: &[u8]) {
        let mut row = [b' '; COLS];
        let mut n = 0;
        for &b in bytes {
            if b == b'\n' {
                self.push(row);
                row = [b' '; COLS];
                n = 0;
            } else {
                if n == COLS {
                    self.push(row);
                    row = [b' '; COLS];
                    n = 0;
                }
                row[n] = if (32..=126).contains(&b) { b } else { b'.' };
                n += 1;
            }
        }
        if n != 0 { self.push(row); }
    }
    fn push(&mut self, row: [u8; COLS]) {
        if self.count == self.lines.len() {
            self.lines.copy_within(1.., 0);
            self.count -= 1;
        }
        self.lines[self.count] = row;
        self.count += 1;
    }
    fn path(&self, name: &[u8], dst: &mut [u8; 37]) -> Option<usize> {
        let (prefix, name) = if let Some(n) = name.strip_prefix(b"/data/") {
            (b"data/".as_slice(), n)
        } else if let Some(n) = name.strip_prefix(b"/") {
            (b"".as_slice(), n)
        } else if let Some(n) = name.strip_prefix(b"data/") {
            (b"data/".as_slice(), n)
        } else {
            (if self.data { b"data/".as_slice() } else { b"".as_slice() }, name)
        };
        if name.is_empty() || name.len() > 32 || prefix.len() + name.len() > dst.len()
            || !name.iter().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(b))
            || name[0] == b'.' { return None; }
        dst[..prefix.len()].copy_from_slice(prefix);
        dst[prefix.len()..prefix.len() + name.len()].copy_from_slice(name);
        Some(prefix.len() + name.len())
    }
    fn run(&mut self, command: &[u8], input: &[u8]) -> Result<Output, &'static [u8]> {
        let mut parts = command.split(|b| b.is_ascii_whitespace()).filter(|p| !p.is_empty());
        let mut out = Output::new();
        let Some(cmd) = parts.next() else { return Ok(out); };
        let arg = parts.next().unwrap_or(b"");
        let result = (|| -> Result<(), &'static [u8]> {
            match cmd {
                b"help" => {
                    let _ = out.add(b"help clear pwd cd ls cat echo cp mv rm\ngrep find ps top free df mount history\nlspci, source FILE, pipes |, output > FILE\nshutdown confirm, reboot confirm\nUp/down recall. Left/right edit.\n");
                }
                b"shutdown" | b"reboot" => {
                    if arg != b"confirm" {
                        return Err(b"Type shutdown confirm or reboot confirm");
                    }
                    let _ = user::power(cmd == b"reboot");
                    return Err(b"Power request failed or is unsupported");
                }
                b"clear" => self.count = 0,
                b"pwd" => { let _ = out.add(if self.data { b"/data\n" } else { b"/\n" }); }
                b"cd" => {
                    self.data = match arg {
                        b"/" | b".." | b"/.." => false,
                        b"data" | b"/data" => true,
                        b"." => self.data,
                        _ => return Err(b"Directory not found"),
                    };
                }
                b"ls" | b"find" => {
                    let directory: &[u8] = if cmd == b"ls" && !arg.is_empty() {
                        match arg {
                            b"/" => b"/".as_slice(),
                            b"data" | b"/data" => b"data".as_slice(),
                            b"." => if self.data { b"data" } else { b"/" },
                            _ => return Err(b"Directory not found"),
                        }
                    } else if self.data { b"data" } else { b"/" };
                    let n = user::list(directory, &mut out.bytes).map_err(|_| b"Cannot list directory".as_slice())?;
                    out.len = n;
                    if cmd == b"find" && !arg.is_empty() {
                        let mut filtered = Output::new();
                        for line in out.bytes[..out.len].split(|&b| b == b'\n') {
                            if line.windows(arg.len()).any(|w| w == arg) {
                                let _ = filtered.add(line);
                                let _ = filtered.add(b"\n");
                            }
                        }
                        out = filtered;
                    }
                }
                b"echo" => {
                    let start = command.iter().position(|b| b.is_ascii_whitespace())
                        .map_or(command.len(), |i| i + 1);
                    let _ = out.add(&command[start..]);
                    let _ = out.add(b"\n");
                }
                b"cat" | b"grep" => {
                    let name = if cmd == b"grep" { parts.next().unwrap_or(b"") } else { arg };
                    if name.is_empty() {
                        out.add(input).map_err(|_| b"Output too large".as_slice())?;
                    } else {
                        let mut path = [0; 37];
                        let n = self.path(name, &mut path).ok_or(b"Invalid file name".as_slice())?;
                        out.len = user::read(&path[..n], &mut out.bytes).map_err(|_| b"Cannot read file".as_slice())?;
                    }
                    if cmd == b"grep" {
                        if arg.is_empty() { return Err(b"Usage: grep text file"); }
                        let mut filtered = Output::new();
                        for line in out.bytes[..out.len].split(|&b| b == b'\n') {
                            if line.windows(arg.len()).any(|w| w == arg) {
                                let _ = filtered.add(line);
                                let _ = filtered.add(b"\n");
                            }
                        }
                        out = filtered;
                    }
                }
                b"cp" | b"mv" => {
                    let dest = parts.next().unwrap_or(b"");
                    let mut src_path = [0; 37];
                    let mut dst_path = [0; 37];
                    let a = self.path(arg, &mut src_path).ok_or(b"Usage: cp source destination".as_slice())?;
                    let b = self.path(dest, &mut dst_path).ok_or(b"Usage: cp source destination".as_slice())?;
                    if src_path[..a].eq_ignore_ascii_case(&dst_path[..b]) { return Err(b"Source and destination are the same"); }
                    let n = user::read(&src_path[..a], &mut out.bytes).map_err(|_| b"Cannot read source".as_slice())?;
                    user::save(&dst_path[..b], &out.bytes[..n]).map_err(|_| b"Cannot write destination".as_slice())?;
                    if cmd == b"mv" {
                        user::remove(&src_path[..a]).map_err(|_| b"Copied, but cannot remove source".as_slice())?;
                    }
                }
                b"rm" => {
                    let mut path = [0; 37];
                    let n = self.path(arg, &mut path).ok_or(b"Invalid file name".as_slice())?;
                    user::remove(&path[..n]).map_err(|_| b"Cannot remove file".as_slice())?;
                }
                b"lspci" => {
                    if !arg.is_empty() { return Err(b"Usage: lspci"); }
                    list_pci(&mut out)?;
                }
                b"ps" | b"top" => {
                    let _ = out.add(b"ID  KiB  State  Name\n");
                    for i in 0..32 {
                        let mut task = TaskInfo::default();
                        match user::task(i, &mut task) {
                            Ok(true) => {
                                let n = task.name.iter().position(|&b| b == 0).unwrap_or(16);
                                let _ = write!(out, "{}  {}  {}  ", task.id, task.pages * 4, task.state);
                                let _ = out.add(&task.name[..n]);
                                let _ = out.add(b"\n");
                            }
                            Ok(false) => {}
                            Err(_) => break,
                        }
                    }
                }
                b"free" => { let _ = writeln!(out, "{} KiB free", user::free_pages() * 4); }
                b"df" => { let _ = out.add(b"/data: 12 files, 4096 bytes each\n"); }
                b"mount" => { let _ = out.add(b"/ read-only boot volume\n/data writable volume\n"); }
                b"history" => {
                    for i in 0..self.history_len {
                        let _ = out.add(&self.history[i][..self.lengths[i]]);
                        let _ = out.add(b"\n");
                    }
                }
                _ => return Err(b"Unknown command. Type help."),
            }
            Ok(())
        })();
        result?;
        Ok(out)
    }
    fn execute(&mut self, command: &[u8], depth: usize) {
        if depth > 4 { self.line(b"Script nesting limit reached"); return; }
        let command = trim(command);
        if let Some(name) = command.strip_prefix(b"source ") {
            let mut path = [0; 37];
            let Some(n) = self.path(trim(name), &mut path) else { self.line(b"Invalid script name"); return; };
            let mut script = [0; LIMIT];
            let Ok(nread) = user::read(&path[..n], &mut script) else { self.line(b"Cannot read script"); return; };
            for line in script[..nread].split(|&b| b == 10) {
                if !trim(line).is_empty() { self.execute(line, depth + 1); }
            }
            return;
        }
        let mut redirect = command.split(|&b| b == b'>');
        let pipeline = redirect.next().unwrap_or(b"");
        let destination = redirect.next().map(trim);
        if redirect.next().is_some() { self.line(b"Only one output redirection is supported"); return; }
        let mut output = Output::new();
        for stage in pipeline.split(|&b| b == b'|') {
            match self.run(trim(stage), &output.bytes[..output.len]) {
                Ok(next) => output = next,
                Err(message) => { self.line(message); return; }
            }
        }
        if let Some(name) = destination {
            let mut path = [0; 37];
            let Some(n) = self.path(name, &mut path) else { self.line(b"Invalid output file"); return; };
            if user::save(&path[..n], &output.bytes[..output.len]).is_err() {
                self.line(b"Cannot write output file");
            }
        } else {
            self.line(&output.bytes[..output.len]);
        }
    }
    fn key(&mut self, key: u8) {
        match key {
            shortcut::SELECT_ALL => self.selected = true,
            shortcut::COPY | shortcut::CUT if self.selected => {
                copy_text(&self.input[..self.len]);
                if key == shortcut::CUT { self.len = 0; self.cursor = 0; self.selected = false; }
            }
            b'\n' => {
                let command = self.input;
                let len = self.len;
                self.line(&command[..len]);
                if len != 0 {
                    if self.history_len == HISTORY {
                        self.history.copy_within(1.., 0);
                        self.lengths.copy_within(1.., 0);
                        self.history_len -= 1;
                    }
                    self.history[self.history_len] = command;
                    self.lengths[self.history_len] = len;
                    self.history_len += 1;
                    self.execute(&command[..len], 0);
                }
                self.len = 0;
                self.cursor = 0;
                self.selected = false;
                self.history_pos = self.history_len;
            }
            0x80 | 0x81 => {
                self.selected = false;
                if key == 0x80 { self.history_pos = self.history_pos.saturating_sub(1); }
                else { self.history_pos = (self.history_pos + 1).min(self.history_len); }
                if self.history_pos < self.history_len {
                    self.input = self.history[self.history_pos];
                    self.len = self.lengths[self.history_pos];
                } else { self.len = 0; }
                self.cursor = self.len;
            }
            0x82 => { self.selected = false; self.cursor = self.cursor.saturating_sub(1); }
            0x83 => { self.selected = false; self.cursor = (self.cursor + 1).min(self.len); }
            8 | 0x84 if self.selected => { self.len = 0; self.cursor = 0; self.selected = false; }
            8 if self.cursor > 0 => {
                self.input.copy_within(self.cursor..self.len, self.cursor - 1);
                self.cursor -= 1;
                self.len -= 1;
            }
            0x84 if self.cursor < self.len => {
                self.input.copy_within(self.cursor + 1..self.len, self.cursor);
                self.len -= 1;
            }
            b if (32..=126).contains(&b) && (self.selected || self.len < self.input.len()) => {
                if self.selected { self.len = 0; self.cursor = 0; self.selected = false; }
                self.input.copy_within(self.cursor..self.len, self.cursor + 1);
                self.input[self.cursor] = b;
                self.cursor += 1;
                self.len += 1;
            }
            _ => {}
        }
    }
    fn draw(&self) {
        let mut c = Canvas::new();
        c.bevel(6, 6, 424, 246, true);
        let start = self.count.saturating_sub(ROWS);
        for (row, line) in self.lines[start..self.count].iter().enumerate() {
            c.text(12, 10 + row as u16 * 16, BLACK, line);
        }
        c.text(10, 258, BLACK, if self.data { b"/data$" } else { b"/$" });
        let start = self.cursor.saturating_sub(42);
        let end = (start + 42).min(self.len);
        if self.selected { c.fill(64, 256, 340, 20, SELECT); }
        c.text(66, 258, if self.selected { WHITE } else { BLACK }, &self.input[start..end]);
        let x = 66 + (self.cursor - start) as u16 * 8;
        c.fill(x, 274, 7, 2, BLACK);
        c.present();
    }
}

fn trim(mut bytes: &[u8]) -> &[u8] {
    while bytes.first().is_some_and(u8::is_ascii_whitespace) { bytes = &bytes[1..]; }
    while bytes.last().is_some_and(u8::is_ascii_whitespace) { bytes = &bytes[..bytes.len()-1]; }
    bytes
}

fn list_pci(out: &mut Output) -> Result<(), &'static [u8]> {
    for bus in 0..=255u16 {
        for device in 0..32u16 {
            let mut functions = 1;
            for function in 0..8u16 {
                if function >= functions { break; }
                let bdf = (bus << 8) | (device << 3) | function;
                let mut words = [0; 3];
                if !user::pci_info(bdf, &mut words).map_err(|_| b"PCI read failed".as_slice())? {
                    continue;
                }
                if function == 0 && (words[2] >> 16) & 0x80 != 0 { functions = 8; }
                write!(out, "{bus:02x}:{device:02x}.{function} {:04x}:{:04x} class {:04x}\n",
                    words[0] & 0xffff, words[0] >> 16, words[1] >> 16)
                    .map_err(|_| b"PCI list exceeds output limit".as_slice())?;
            }
        }
    }
    Ok(())
}

fn main(_: Args) -> u8 {
    let mut shell = Shell::new();
    loop {
        shell.draw();
        match event() {
            Some(Event::Key(key)) => shell.key(key),
            Some(Event::Paste(key)) if (32..=126).contains(&key) => shell.key(key),
            _ => {}
        }
    }
}
