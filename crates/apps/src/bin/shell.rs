#![no_std]
#![no_main]
use aunivra_tiny_abi::{entry, key as shortcut, user::{self, Args}, TaskInfo};
use core::fmt::{self, Write};
use zi_apps::environment::Environment;
use zi_apps::fat32;
use zi_ui::*;
entry!(main);

const COLS: usize = 52;
const ROWS: usize = 15;
const HISTORY: usize = 8;
const LIMIT: usize = 4096;
const COMMANDS: &[&[u8]] = &[
    b"help", b"clear", b"pwd", b"cd", b"ls", b"cat", b"echo", b"cp", b"mv", b"rm",
    b"grep", b"find", b"ps", b"top", b"free", b"df", b"mount", b"history", b"lspci",
    b"source", b"env", b"set", b"unset", b"shutdown", b"reboot", b"mkdir", b"rmdir", b"fsck", b"theme",
    b"chmod", b"stat",
];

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
    cwd: [u8; 32],
    cwd_len: usize,
    env: Environment,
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
    searching: bool,
    query: [u8; 64],
    query_len: usize,
    match_pos: usize,
    dark: bool,
}
impl Shell {
    #[inline(never)]
    fn new() -> Self {
        let mut s = Self {
            data: true, cwd: [0; 32], cwd_len: 0, env: Environment::new(), lines: [[b' '; COLS]; 64], count: 0,
            input: [0; 128], len: 0, cursor: 0, selected: false,
            history: [[0; 128]; HISTORY], lengths: [0; HISTORY],
            history_len: 0, history_pos: 0,
            searching: false, query: [0; 64], query_len: 0, match_pos: 0,
            dark: { let mut p = [0; PREF_BYTES]; user::read(b"data/prefs", &mut p).is_ok() && p[7] != 0 },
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
    fn history_match(&self, before: usize) -> Option<usize> {
        (0..before.min(self.history_len)).rev().find(|&i| {
            let line = &self.history[i][..self.lengths[i]];
            self.query_len == 0 || line.windows(self.query_len).any(|w| w == &self.query[..self.query_len])
        })
    }
    fn complete(&mut self) {
        if self.selected || self.cursor != self.len { return; }
        let start = self.input[..self.len].iter().rposition(u8::is_ascii_whitespace).map_or(0, |i| i + 1);
        let mut prefix = [0; 128];
        let prefix_len = self.len - start;
        prefix[..prefix_len].copy_from_slice(&self.input[start..self.len]);
        let mut common = [0u8; 128];
        let mut common_len = 0;
        let mut matches = 0;
        let mut found = [[0u8; 32]; 32];
        let mut lengths = [0usize; 32];
        let mut add = |word: &[u8]| {
            if !word.starts_with(&prefix[..prefix_len]) || word.len() > 32 || matches == found.len() { return; }
            if matches == 0 { common[..word.len()].copy_from_slice(word); common_len = word.len(); }
            else { common_len = common[..common_len].iter().zip(word).take_while(|(a,b)| a == b).count(); }
            found[matches][..word.len()].copy_from_slice(word); lengths[matches] = word.len(); matches += 1;
        };
        if start == 0 { for &word in COMMANDS { add(word); } }
        else {
            let mut names = [0; 1024];
            if let Ok(n) = user::list(if self.data { b"data" } else { b"/" }, &mut names) {
                for name in names[..n].split(|&b| b == b'\n').filter(|n| !n.is_empty()) { add(name); }
            }
        }
        if matches == 0 { return; }
        if common_len > prefix_len && start + common_len <= self.input.len() {
            self.input[start..start+common_len].copy_from_slice(&common[..common_len]);
            self.len = start + common_len; self.cursor = self.len;
        }
        if matches == 1 && start == 0 && self.len < self.input.len() {
            self.input[self.len] = b' '; self.len += 1; self.cursor = self.len;
        } else if matches > 1 && common_len == prefix_len {
            for i in 0..matches { self.line(&found[i][..lengths[i]]); }
        }
    }
    fn path(&self, name: &[u8], dst: &mut [u8; 37]) -> Option<usize> {
        let (data, cwd, name) = if let Some(n) = name.strip_prefix(b"/data/").or_else(|| name.strip_prefix(b"data/")) {
            (true, b"".as_slice(), n)
        } else if let Some(n) = name.strip_prefix(b"/") {
            (false, b"".as_slice(), n)
        } else { (self.data, &self.cwd[..self.cwd_len], name) };
        if name.is_empty() || name.split(|&b| b == b'/').any(|part| part.is_empty() || part[0] == b'.'
            || !part.iter().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(b))) { return None; }
        let mut n = 0;
        if data { dst[..5].copy_from_slice(b"data/"); n = 5; }
        if data && !cwd.is_empty() {
            if n + cwd.len() + 1 + name.len() > dst.len() { return None; }
            dst[n..n + cwd.len()].copy_from_slice(cwd); n += cwd.len(); dst[n] = b'/'; n += 1;
        }
        if n + name.len() > dst.len() || (!data && name.contains(&b'/')) { return None; }
        dst[n..n + name.len()].copy_from_slice(name);
        Some(n + name.len())
    }
    fn directory(&self, name: &[u8], dst: &mut [u8; 37]) -> Option<usize> {
        match name {
            b"/" => { dst[0] = b'/'; Some(1) }
            b"data" | b"/data" | b"/data/" => { dst[..4].copy_from_slice(b"data"); Some(4) }
            b"" | b"." | b".." => {
                if !self.data || (name == b".." && self.cwd_len == 0) { dst[0] = b'/'; return Some(1); }
                let len = if name == b".." { self.cwd[..self.cwd_len].iter().rposition(|&b| b == b'/').unwrap_or(0) }
                    else { self.cwd_len };
                dst[..4].copy_from_slice(b"data");
                if len != 0 { dst[4] = b'/'; dst[5..5+len].copy_from_slice(&self.cwd[..len]); Some(5+len) }
                else { Some(4) }
            }
            _ => self.path(name.strip_suffix(b"/").unwrap_or(name), dst),
        }
    }
    fn change_directory(&mut self, target: &[u8]) -> Result<(), &'static [u8]> {
        let mut path = [0; 37];
        let n = self.directory(target, &mut path).ok_or(b"Invalid directory" as &[u8])?;
        user::list(&path[..n], &mut [0; 1024]).map_err(|_| b"Directory not found" as &[u8])?;
        self.data = path[..n] != *b"/";
        self.cwd_len = if self.data && n > 5 { n - 5 } else { 0 };
        if self.cwd_len != 0 { self.cwd[..self.cwd_len].copy_from_slice(&path[5..n]); }
        let mut pwd = [0; 38]; pwd[0] = b'/';
        if path[..n] != *b"/" { pwd[1..n+1].copy_from_slice(&path[..n]); }
        let len = if path[..n] == *b"/" { 1 } else { n + 1 };
        let _ = self.env.set(b"PWD", &pwd[..len]);
        Ok(())
    }
    #[inline(never)]
    fn run(&mut self, command: &[u8], input: &[u8]) -> Result<Output, &'static [u8]> {
        let mut parts = command.split(|b| b.is_ascii_whitespace()).filter(|p| !p.is_empty());
        let mut out = Output::new();
        let Some(cmd) = parts.next() else { return Ok(out); };
        let arg = parts.next().unwrap_or(b"");
        let result = (|| -> Result<(), &'static [u8]> {
            match cmd {
                b"help" => {
                    let _ = out.add(b"help clear pwd cd ls cat echo cp mv rm\nmkdir rmdir chmod stat grep find ps top\nfree df fsck mount history env set unset\nlspci source FILE pipes | output > FILE\nshutdown confirm, reboot confirm\ntheme dark|light, Tab completes\nCtrl+N opens tab, Ctrl+J splits\nCtrl+K searches history. Arrows recall/edit.\n");
                }
                b"shutdown" | b"reboot" => {
                    if arg != b"confirm" {
                        return Err(b"Type shutdown confirm or reboot confirm");
                    }
                    let _ = user::power(cmd == b"reboot");
                    return Err(b"Power request failed or is unsupported");
                }
                b"theme" => {
                    if arg.is_empty() { let _ = out.add(if self.dark { b"dark\n" } else { b"light\n" }); }
                    else {
                        let dark = match arg { b"dark" => true, b"light" => false, _ => return Err(b"Usage: theme dark|light") };
                        let mut stored = [0; PREF_BYTES];
                        let n = user::read(b"data/prefs", &mut stored).unwrap_or(0);
                        let mut prefs = preferences(&stored[..n]); prefs[7] = u8::from(dark);
                        user::save(b"data/prefs", &prefs).map_err(|_| b"Could not save theme".as_slice())?;
                        self.dark = dark;
                    }
                }
                b"clear" => self.count = 0,
                b"pwd" => {
                    let _ = out.add(if self.data { b"/data" } else { b"/" });
                    if self.data && self.cwd_len != 0 { let _ = out.add(b"/"); let _ = out.add(&self.cwd[..self.cwd_len]); }
                    let _ = out.add(b"\n");
                }
                b"cd" => {
                    let target = if arg.is_empty() { b"/data".as_slice() } else if arg == b"/.." { b"/" } else { arg };
                    self.change_directory(target)?;
                }
                b"env" => {
                    if !arg.is_empty() { return Err(b"Usage: env"); }
                    for (name, value) in self.env.iter() {
                        out.add(name).and_then(|_| out.add(b"=")).and_then(|_| out.add(value))
                            .and_then(|_| out.add(b"\n")).map_err(|_| b"Output too large".as_slice())?;
                    }
                }
                b"set" => {
                    let assignment = trim(&command[cmd.len()..]);
                    let split = assignment.iter().position(|&b| b == b'=')
                        .ok_or(b"Usage: set NAME=value".as_slice())?;
                    self.env.set(&assignment[..split], &assignment[split + 1..])?;
                }
                b"unset" => {
                    if arg.is_empty() || parts.next().is_some() { return Err(b"Usage: unset NAME"); }
                    self.env.remove(arg)?;
                }
                b"ls" if arg == b"/esp" || arg.starts_with(b"/esp/") => {
                    fat_list(arg.strip_prefix(b"/esp/").unwrap_or(b""), &mut out)?;
                }
                b"ls" | b"find" => {
                    let mut path = [0; 37];
                    let n = self.directory(if cmd == b"ls" { arg } else { b"" }, &mut path)
                        .ok_or(b"Invalid directory".as_slice())?;
                    let directory = &path[..n];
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
                b"cat" if arg.starts_with(b"/esp/") => {
                    fat_cat(&arg[5..], &mut out)?;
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
                    let mode = if cmd == b"mv" {
                        Some(user::file_mode(&src_path[..a]).map_err(|_| b"Cannot inspect source".as_slice())?)
                    } else { None };
                    let n = user::read(&src_path[..a], &mut out.bytes).map_err(|_| b"Cannot read source".as_slice())?;
                    if cmd == b"mv" {
                        user::create_file(&dst_path[..b], &out.bytes[..n], mode.unwrap())
                            .map_err(|_| b"Cannot create destination".as_slice())?;
                        user::remove(&src_path[..a]).map_err(|_| b"Copied, but cannot remove source".as_slice())?;
                    } else {
                        user::save(&dst_path[..b], &out.bytes[..n]).map_err(|_| b"Cannot write destination".as_slice())?;
                    }
                }
                b"rm" => {
                    let mut path = [0; 37];
                    let n = self.path(arg, &mut path).ok_or(b"Invalid file name".as_slice())?;
                    user::remove(&path[..n]).map_err(|_| b"Cannot remove file".as_slice())?;
                }
                b"chmod" => {
                    let target = parts.next().unwrap_or(b"");
                    if arg.len() != 3 || !arg.iter().all(|b| (b'0'..=b'7').contains(b))
                        || target.is_empty() || parts.next().is_some() { return Err(b"Usage: chmod 640 FILE"); }
                    let permissions = arg.iter().fold(0u16, |mode, &b| mode * 8 + u16::from(b - b'0'));
                    let mut path = [0; 37];
                    let n = self.path(target, &mut path).ok_or(b"Invalid file name".as_slice())?;
                    user::chmod(&path[..n], permissions).map_err(|_| b"Cannot change permissions".as_slice())?;
                }
                b"stat" => {
                    if arg.is_empty() || parts.next().is_some() { return Err(b"Usage: stat FILE"); }
                    let mut path = [0; 37];
                    let n = self.path(arg, &mut path).ok_or(b"Invalid file name".as_slice())?;
                    let permissions = user::file_mode(&path[..n]).map_err(|_| b"Cannot inspect file".as_slice())?;
                    let _ = writeln!(out, "{permissions:03o}");
                }
                b"mkdir" | b"rmdir" => {
                    let mut path = [0; 37];
                    let n = self.path(arg, &mut path).ok_or(b"Invalid directory name".as_slice())?;
                    if cmd == b"mkdir" {
                        user::mkdir(&path[..n]).map_err(|_| b"Cannot create directory".as_slice())?;
                    } else {
                        user::list(&path[..n], &mut [0; 1024]).map_err(|_| b"Directory not found".as_slice())?;
                        user::remove(&path[..n]).map_err(|_| b"Directory is not empty or cannot be removed".as_slice())?;
                    }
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
                b"df" => { let _ = out.add(b"/data: 12 entries, 4096 bytes per file\n"); }
                b"fsck" => {
                    if !arg.is_empty() { return Err(b"Usage: fsck"); }
                    let (files, dirs) = check_volume()?;
                    let _ = writeln!(out, "/data: {files} files, {dirs} directories checked");
                }
                b"fatls" | b"fatcat" => {
                    let path = if arg == b"/esp" { b"".as_slice() } else { arg.strip_prefix(b"/esp/").unwrap_or(arg) };
                    if cmd == b"fatls" {
                        fat_list(path, &mut out)?;
                    } else {
                        if path.is_empty() { return Err(b"Usage: fatcat FILE"); }
                        fat_cat(path, &mut out)?;
                    }
                }
                b"mount" => {
                    let _ = out.add(b"/ read-only boot volume\n/data writable volume\n");
                    if fat32::Volume::mount(&mut read_sector).is_ok() { let _ = out.add(b"/esp read-only FAT32 on primary disk\n"); }
                }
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
    #[inline(never)]
    fn execute(&mut self, command: &[u8], depth: usize) {
        if depth > 4 { self.line(b"Script nesting limit reached"); return; }
        let command = trim(command);
        if let Some(name) = command.strip_prefix(b"source ") {
            let mut expanded = [0; 128];
            let n = match self.env.expand(trim(name), &mut expanded) {
                Ok(n) => n, Err(e) => { self.line(e); return; }
            };
            let mut path = [0; 37];
            let Some(n) = self.path(trim(&expanded[..n]), &mut path) else { self.line(b"Invalid script name"); return; };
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
            let mut expanded = [0; 512];
            let n = match self.env.expand(trim(stage), &mut expanded) {
                Ok(n) => n, Err(e) => { self.line(e); return; }
            };
            match self.run(trim(&expanded[..n]), &output.bytes[..output.len]) {
                Ok(next) => output = next,
                Err(message) => {
                    self.line(message);
                    if message == b"Unknown command. Type help." {
                        let cmd = trim(&expanded[..n]).split(u8::is_ascii_whitespace).next().unwrap_or(b"");
                        if let Some(suggested) = suggestion(cmd) {
                            self.line(b"Did you mean?");
                            self.line(suggested);
                        }
                    }
                    return;
                }
            }
        }
        if let Some(name) = destination {
            let mut expanded = [0; 128];
            let n = match self.env.expand(name, &mut expanded) {
                Ok(n) => n, Err(e) => { self.line(e); return; }
            };
            let mut path = [0; 37];
            let Some(n) = self.path(trim(&expanded[..n]), &mut path) else { self.line(b"Invalid output file"); return; };
            if user::save(&path[..n], &output.bytes[..output.len]).is_err() {
                self.line(b"Cannot write output file");
            }
        } else {
            self.line(&output.bytes[..output.len]);
        }
    }
    #[inline(never)]
    fn key(&mut self, key: u8) {
        if key == 0x8a && !self.searching {
            self.searching = true; self.query_len = 0; self.match_pos = self.history_len; return;
        }
        if self.searching {
            match key {
                27 => self.searching = false,
                b'\n' => {
                    if let Some(i) = self.history_match(self.match_pos.saturating_add(1)) {
                        self.input = self.history[i]; self.len = self.lengths[i]; self.cursor = self.len; self.selected = false;
                    }
                    self.searching = false;
                }
                0x8a | 0x80 => { self.match_pos = self.history_match(self.match_pos).unwrap_or(0); }
                8 if self.query_len > 0 => { self.query_len -= 1; self.match_pos = self.history_match(self.history_len).unwrap_or(0); }
                b if (32..=126).contains(&b) && self.query_len < self.query.len() => {
                    self.query[self.query_len] = b; self.query_len += 1;
                    self.match_pos = self.history_match(self.history_len).unwrap_or(0);
                }
                _ => {}
            }
            return;
        }
        match key {
            9 => self.complete(),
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
    #[inline(never)]
    fn draw(&self) {
        let mut c = Canvas::new();
        c.bevel(6, 6, 424, 246, true);
        if self.dark { c.fill(10, 10, 416, 238, BLACK); }
        let ink = if self.dark { WHITE } else { BLACK };
        let start = self.count.saturating_sub(ROWS);
        for (row, line) in self.lines[start..self.count].iter().enumerate() {
            c.text(12, 10 + row as u16 * 16, ink, line);
        }
        if self.searching {
            c.text(10, 258, BLACK, b"Search:");
            c.text(74, 258, BLACK, &self.query[..self.query_len.min(40)]);
            if let Some(i) = self.history_match(self.match_pos.saturating_add(1)) {
                c.text(12, 236, TITLE, &self.history[i][..self.lengths[i].min(COLS)]);
            }
            c.present(); return;
        }
        let mut buffer = [0; 39];
        let prompt = self.prompt(&mut buffer, 26);
        c.text(10, 258, BLACK, prompt);
        let x = 18 + prompt.len() as u16 * 8;
        let width = (424 - usize::from(x)).saturating_sub(8) / 8;
        let start = self.cursor.saturating_sub(width.saturating_sub(1));
        let end = (start + width).min(self.len);
        if self.selected { c.fill(x, 256, (width * 8) as u16, 20, SELECT); }
        let input = &self.input[start..end];
        if self.selected { c.text(x, 258, WHITE, input); }
        else {
            let word = input.iter().position(u8::is_ascii_whitespace).unwrap_or(input.len());
            let known = COMMANDS.iter().any(|&cmd| cmd == &input[..word]);
            c.text(x, 258, if known { GREEN } else { BLACK }, &input[..word]);
            c.text(x + word as u16 * 8, 258, BLACK, &input[word..]);
        }
        let cursor_x = x + (self.cursor - start) as u16 * 8;
        c.fill(cursor_x, 274, 7, 2, BLACK);
        c.present();
    }

    fn prompt<'a>(&self, out: &'a mut [u8; 39], max: usize) -> &'a [u8] {
        let mut n;
        if self.data {
            out[..5].copy_from_slice(b"/data"); n = 5;
            if self.cwd_len != 0 {
                out[n] = b'/'; n += 1;
                out[n..n + self.cwd_len].copy_from_slice(&self.cwd[..self.cwd_len]); n += self.cwd_len;
            }
        } else { out[0] = b'/'; n = 1; }
        out[n] = b'$'; n += 1;
        if n > max {
            let start = n - max + 1;
            out.copy_within(start..n, 1); out[0] = b'~'; n = max;
        }
        &out[..n]
    }
    fn draw_pane(&self, c: &mut Canvas, x: u16, width: usize, active: bool) {
        c.bevel(x, 34, (width * 8 + 12) as u16, 214, true);
        if self.dark { c.fill(x + 3, 37, (width * 8 + 6) as u16, 208, BLACK); }
        let rows = 12usize;
        let line_width = width.max(1);
        let mut total = 0;
        for line in &self.lines[..self.count] {
            let n = line.iter().rposition(|&b| b != b' ').map_or(0, |i| i + 1);
            total += n.max(1).div_ceil(line_width);
        }
        let skip = total.saturating_sub(rows);
        let mut index = 0;
        for line in &self.lines[..self.count] {
            let n = line.iter().rposition(|&b| b != b' ').map_or(0, |i| i + 1);
            for part in 0..n.max(1).div_ceil(line_width) {
                if index >= skip {
                    let a = (part * line_width).min(n);
                    let b = (a + line_width).min(n);
                    c.text(x + 6, 39 + ((index - skip) * 16) as u16, if self.dark { WHITE } else { BLACK }, &line[a..b]);
                }
                index += 1;
            }
        }
        let mut buffer = [0; 39];
        let label: &[u8] = if self.searching { b"Search:" } else { self.prompt(&mut buffer, (line_width / 2).max(2)) };
        c.text(x + 6, 258, if active { TITLE } else { MUTED }, label);
        let input = if self.searching { &self.query[..self.query_len] } else { &self.input[..self.len] };
        let available = line_width.saturating_sub(label.len() + 1);
        let start = input.len().saturating_sub(available);
        c.text(x + 6 + (label.len() as u16 + 1) * 8, 258, BLACK, &input[start..]);
    }
}

fn trim(mut bytes: &[u8]) -> &[u8] {
    while bytes.first().is_some_and(u8::is_ascii_whitespace) { bytes = &bytes[1..]; }
    while bytes.last().is_some_and(u8::is_ascii_whitespace) { bytes = &bytes[..bytes.len()-1]; }
    bytes
}

fn suggestion(word: &[u8]) -> Option<&'static [u8]> {
    if word.is_empty() || word.len() > 24 { return None; }
    let mut best = 3;
    let mut result = None;
    for &command in COMMANDS {
        let mut row = [0usize; 25];
        for (i, v) in row[..=word.len()].iter_mut().enumerate() { *v = i; }
        for (i, &a) in command.iter().enumerate() {
            let mut diagonal = row[0]; row[0] = i + 1;
            for (j, &b) in word.iter().enumerate() {
                let old = row[j+1];
                row[j+1] = (row[j] + 1).min(old + 1).min(diagonal + usize::from(a != b));
                diagonal = old;
            }
        }
        if row[word.len()] < best { best = row[word.len()]; result = Some(command); }
    }
    result
}

fn read_sector(lba: u32, out: &mut fat32::Sector) -> bool { user::read_sector(lba, out).is_ok() }

#[inline(never)]
fn fat_list(path: &[u8], out: &mut Output) -> Result<(), &'static [u8]> {
    let volume = fat32::Volume::mount(&mut read_sector).map_err(|_| b"FAT32 volume unavailable".as_slice())?;
    let mut full = false;
    volume.list(&mut read_sector, path, &mut |entry| {
        if out.add(entry.name()).is_err() || (entry.directory && out.add(b"/").is_err())
            || out.add(b"\n").is_err() { full = true; false } else { true }
    }).map_err(|_| b"Cannot list FAT32 directory".as_slice())?;
    if full { Err(b"Output too large") } else { Ok(()) }
}

#[inline(never)]
fn fat_cat(path: &[u8], out: &mut Output) -> Result<(), &'static [u8]> {
    let volume = fat32::Volume::mount(&mut read_sector).map_err(|_| b"FAT32 volume unavailable".as_slice())?;
    out.len = volume.read_file(&mut read_sector, path, &mut out.bytes)
        .map_err(|_| b"Cannot read FAT32 file or file exceeds 4 KiB".as_slice())?;
    Ok(())
}

// Reading each file verifies its stored CRC. Listing validates both directory
// copies and each directory's parent before returning names.
#[inline(never)]
fn check_volume() -> Result<(usize, usize), &'static [u8]> {
    let mut paths = [[0u8; 37]; 13];
    let mut lengths = [0usize; 13];
    paths[0][..4].copy_from_slice(b"data"); lengths[0] = 4;
    let (mut head, mut tail, mut files) = (0, 1, 0);
    let mut names = [0; 1024];
    let mut contents = [0; 4096];
    while head < tail {
        let n = lengths[head];
        let count = user::list(&paths[head][..n], &mut names).map_err(|_| b"Invalid directory or volume".as_slice())?;
        for name in names[..count].split(|&b| b == b'\n').filter(|s| !s.is_empty()) {
            let dir = name.ends_with(b"/");
            let leaf = name.strip_suffix(b"/").unwrap_or(name);
            if leaf.is_empty() || n + 1 + leaf.len() > 37 { return Err(b"Invalid entry"); }
            let mut path = paths[head]; path[n] = b'/'; path[n+1..n+1+leaf.len()].copy_from_slice(leaf);
            let len = n + 1 + leaf.len();
            if dir {
                if tail == paths.len() { return Err(b"Too many directories"); }
                paths[tail] = path; lengths[tail] = len; tail += 1;
            } else {
                user::read(&path[..len], &mut contents).map_err(|_| b"File checksum or read failed".as_slice())?;
                files += 1;
            }
        }
        head += 1;
    }
    Ok((files, tail - 1))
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
    const TABS: usize = 3;
    let pages = (core::mem::size_of::<Shell>() * TABS).div_ceil(4096);
    let Ok(memory) = (unsafe { user::pages(pages) }) else { return 1; };
    let ptr = memory.cast::<Shell>();
    for i in 0..TABS { unsafe { ptr.add(i).write(Shell::new()); } }
    let shells = unsafe { core::slice::from_raw_parts_mut(ptr, TABS) };
    let mut count = 1;
    let mut active = 0;
    let mut split: Option<(usize, usize)> = None;
    loop {
        if count == 1 && split.is_none() { shells[active].draw(); }
        else {
            let mut c = Canvas::new();
            for i in 0..count {
                let x = 8 + i as u16 * 104;
                c.bevel(x, 5, 100, 25, i == active);
                c.text(x + 8, 10, BLACK, &[b'T', b'a', b'b', b' ', b'1' + i as u8]);
            }
            if let Some((left, right)) = split {
                shells[left].draw_pane(&mut c, 8, 24, active == left);
                shells[right].draw_pane(&mut c, 220, 24, active == right);
            } else { shells[active].draw_pane(&mut c, 8, 50, true); }
            c.present();
        }
        match event() {
            Some(Event::Key(0xf8)) => {
                let Some(new_tab) = user::key(true).ok().flatten() else { continue; };
                let Some(length) = user::key(true).ok().flatten() else { continue; };
                let len = usize::from(length.saturating_sub(1));
                let mut path = [0; 38];
                if len == 0 || len > path.len() { continue; }
                for b in &mut path[..len] { *b = user::key(true).ok().flatten().unwrap_or(0); }
                if new_tab == 2 && count < TABS {
                    active = count; count += 1; split = None;
                    let dark = shells[0].dark;
                    shells[active] = Shell::new(); shells[active].dark = dark;
                } else if new_tab == 2 && shells[active].len != 0 {
                    shells[active].line(b"All terminal tabs are busy. Finish the current input first.");
                    continue;
                }
                if let Err(message) = shells[active].change_directory(&path[..len]) { shells[active].line(message); }
            }
            Some(Event::Key(14)) => {
                split = None;
                if count < shells.len() { active = count; count += 1; }
                else { active = (active + 1) % count; }
            }
            Some(Event::Key(0x89)) => {
                if count == 1 { count = 2; }
                split = if split.is_some() { None } else { Some((active, if active == 0 { 1 } else { 0 })) };
            }
            Some(Event::Click(x, y)) if count > 1 && (5..30).contains(&y) && x >= 8 => {
                let tab = usize::from((x - 8) / 104);
                if tab < count {
                    active = tab;
                    if split.is_some_and(|(a,b)| tab != a && tab != b) { split = None; }
                }
            }
            Some(Event::Click(x, _)) if split.is_some() => {
                let (left, right) = split.unwrap(); active = if x >= 220 { right } else { left };
            }
            Some(Event::Key(key)) => {
                let dark = shells[active].dark;
                shells[active].key(key);
                if shells[active].dark != dark {
                    let dark = shells[active].dark;
                    for shell in shells.iter_mut() { shell.dark = dark; }
                }
            }
            Some(Event::Paste(key)) if (32..=126).contains(&key) => shells[active].key(key),
            _ => {}
        }
    }
}
