#![no_std]
#![no_main]
use aunivra_tiny_abi::{
    entry, key as shortcut,
    user::{self, Args},
};
use zi_ui::*;
entry!(main);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    List,
    Name,
    Edit,
    View,
    Delete,
}

struct Files {
    data: bool,
    names: [u8; 1024],
    len: usize,
    selected: usize,
    first: usize,
    mode: Mode,
    path: [u8; 37],
    path_len: usize,
    body: [u8; 4096],
    body_len: usize,
    body_selected: bool,
}

impl Files {
    fn refresh(&mut self) {
        self.len = user::list(if self.data { b"data" } else { b"/" }, &mut self.names).unwrap_or(0);
        if self.data {
            let mut written = 0;
            let mut start = 0;
            while start < self.len {
                let line = self.names[start..self.len].iter().position(|&b| b == b'\n').unwrap_or(self.len - start);
                if line != 0 && !self.names[start..start + line].starts_with(b"zi-") {
                    self.names.copy_within(start..start + line, written);
                    written += line;
                    self.names[written] = b'\n';
                    written += 1;
                }
                start += line + 1;
            }
            self.len = written;
        }
        self.selected = 0;
        self.first = 0;
    }
    fn names(&self) -> impl Iterator<Item = &[u8]> {
        self.names[..self.len]
            .split(|&b| b == b'\n')
            .filter(|n| !n.is_empty())
    }
    fn path(&mut self, name: &[u8]) {
        self.path_len = 0;
        if self.data {
            self.path[..5].copy_from_slice(b"data/");
            self.path_len = 5;
        }
        let n = name.len().min(self.path.len() - self.path_len);
        self.path[self.path_len..self.path_len + n].copy_from_slice(&name[..n]);
        self.path_len += n;
    }
    fn open(&mut self) {
        let mut name = [0; 32];
        let n = if let Some(s) = self.names().nth(self.selected) {
            let n = s.len().min(name.len());
            name[..n].copy_from_slice(&s[..n]);
            n
        } else {
            return;
        };
        if &name[..n] == b"data/" {
            self.data = true;
            self.refresh();
            return;
        }
        self.path(&name[..n]);
        self.body_selected = false;
        match user::read(&self.path[..self.path_len], &mut self.body) {
            Ok(len) if self.body[..len].starts_with(b"\x89PNG\r\n\x1a\n") => {
                open_image(&self.path[..self.path_len]);
            }
            Ok(len)
                if self.body[..len]
                    .iter()
                    .all(|&b| b == b'\n' || (32..=126).contains(&b)) =>
            {
                self.body_len = len;
                self.mode = if self.data { Mode::Edit } else { Mode::View };
            }
            _ => {
                self.body_len = 0;
                self.mode = Mode::View;
            }
        }
    }
    fn draw(&self) {
        let mut c = Canvas::new();
        match self.mode {
            Mode::List => {
                c.button(8, 5, 68, b"Root");
                c.button(80, 5, 68, b"Data");
                c.text(160, 10, MUTED, if self.data { b"/data" } else { b"/" });
                c.bevel(8, 36, 326, 170, true);
                for (i, name) in self.names().enumerate().skip(self.first).take(8) {
                    let y = 39 + (i - self.first) as u16 * 20;
                    if i == self.selected {
                        c.fill(11, y, 320, 20, SELECT);
                    }
                    c.text(
                        17,
                        y + 2,
                        if i == self.selected { WHITE } else { BLACK },
                        name,
                    );
                }
                c.button(8, 212, 80, b"Open");
                if self.data {
                    c.button(94, 212, 80, b"New");
                    c.button(180, 212, 80, b"Delete");
                }
            }
            Mode::Name => {
                c.text(10, 10, BLACK, b"New file name");
                c.bevel(10, 34, 320, 26, true);
                c.text(16, 39, BLACK, &self.path[5..self.path_len]);
                c.button(10, 68, 88, b"Create");
                c.button(104, 68, 88, b"Cancel");
            }
            Mode::Edit | Mode::View => {
                c.text(10, 4, BLACK, &self.path[..self.path_len]);
                c.bevel(8, 25, 326, 166, true);
                let mut y = 29;
                let mut start = 0;
                for line in self.body[..self.body_len].split(|&b| b == b'\n') {
                    if y >= 175 {
                        break;
                    }
                    let visible = &line[..line.len().min(39)];
                    if self.body_selected { c.fill(12, y, (visible.len() as u16 * 8 + 4).min(318), 16, SELECT); }
                    c.text(14, y, if self.body_selected { WHITE } else { BLACK }, visible);
                    y += 17;
                    start += line.len() + 1;
                }
                let _ = start;
                if self.mode == Mode::Edit {
                    c.button(8, 201, 88, b"Save");
                }
                c.button(102, 201, 88, b"Back");
            }
            Mode::Delete => {
                c.text(10, 12, BLACK, b"Delete this file?");
                c.text(10, 34, BLACK, &self.path[..self.path_len]);
                c.button(10, 62, 88, b"Delete");
                c.button(104, 62, 88, b"Cancel");
            }
        }
        c.present();
    }
    fn save(&mut self) {
        if user::save(&self.path[..self.path_len], &self.body[..self.body_len]).is_ok() {
            self.mode = Mode::List;
            self.refresh();
        }
    }
    fn key(&mut self, key: u8) {
        match self.mode {
            Mode::List => match key {
                0x80 if self.selected > 0 => {
                    self.selected -= 1;
                    self.first = self.first.min(self.selected);
                }
                0x81 if self.selected + 1 < self.names().count() => {
                    self.selected += 1;
                    if self.selected >= self.first + 8 {
                        self.first += 1;
                    }
                }
                b'\n' => self.open(),
                b'n' | b'N' if self.data => {
                    self.mode = Mode::Name;
                    self.path[..5].copy_from_slice(b"data/");
                    self.path_len = 5;
                }
                0x84 if self.data && self.names().count() != 0 => {
                    let mut name = [0; 32];
                    let len = self.names().nth(self.selected).map(|n| {
                        name[..n.len()].copy_from_slice(n);
                        n.len()
                    });
                    if let Some(len) = len {
                        self.path(&name[..len]);
                        self.mode = Mode::Delete;
                    }
                }
                _ => {}
            },
            Mode::Name => match key {
                27 => self.mode = Mode::List,
                8 if self.path_len > 5 => self.path_len -= 1,
                b'\n' if self.path_len > 5 => {
                    self.body_len = 0;
                    self.body_selected = false;
                    self.mode = Mode::Edit;
                }
                b if (b.is_ascii_alphanumeric() || b".-_".contains(&b)) && self.path_len < 37 => {
                    self.path[self.path_len] = b;
                    self.path_len += 1;
                }
                _ => {}
            },
            Mode::Edit | Mode::View => match key {
                27 => self.mode = Mode::List,
                shortcut::SELECT_ALL => self.body_selected = true,
                shortcut::COPY | shortcut::CUT if self.body_selected => {
                    copy_text(&self.body[..self.body_len]);
                    if key == shortcut::CUT && self.mode == Mode::Edit && self.body_len <= 1024 {
                        self.body_len = 0; self.body_selected = false;
                    }
                }
                19 if self.mode == Mode::Edit => self.save(),
                8 if self.mode == Mode::Edit && self.body_selected => {
                    self.body_len = 0; self.body_selected = false;
                }
                8 if self.mode == Mode::Edit && self.body_len > 0 => self.body_len -= 1,
                b if self.mode == Mode::Edit
                    && (b == b'\n' || (32..=126).contains(&b))
                    && (self.body_selected || self.body_len < self.body.len()) =>
                {
                    if self.body_selected { self.body_len = 0; self.body_selected = false; }
                    self.body[self.body_len] = b;
                    self.body_len += 1;
                }
                _ => {}
            },
            Mode::Delete => match key {
                b'\n' => {
                    let _ = user::remove(&self.path[..self.path_len]);
                    self.mode = Mode::List;
                    self.refresh();
                }
                27 => self.mode = Mode::List,
                _ => {}
            },
        }
    }
    fn click(&mut self, x: u16, y: u16) {
        match self.mode {
            Mode::List if y < 32 && x < 150 => {
                self.data = x >= 78;
                self.refresh();
            }
            Mode::List if (39..199).contains(&y) => {
                let i = self.first + ((y - 39) / 20) as usize;
                if i < self.names().count() {
                    if i == self.selected {
                        self.open();
                    } else {
                        self.selected = i;
                    }
                }
            }
            Mode::List if y >= 210 => {
                if x < 90 {
                    self.open();
                } else if self.data && x < 176 {
                    self.mode = Mode::Name;
                    self.path[..5].copy_from_slice(b"data/");
                    self.path_len = 5;
                } else if self.data && x < 262 {
                    self.key(0x84);
                }
            }
            Mode::Name if y >= 65 && y < 98 => {
                if x < 100 {
                    self.key(b'\n');
                } else {
                    self.key(27);
                }
            }
            Mode::Edit | Mode::View if y >= 198 => {
                if self.mode == Mode::Edit && x < 100 {
                    self.save();
                } else {
                    self.mode = Mode::List;
                }
            }
            Mode::Delete if (60..92).contains(&y) => {
                if x < 100 {
                    self.key(b'\n');
                } else {
                    self.key(27);
                }
            }
            _ => {}
        }
    }
}

fn main(_: Args) -> u8 {
    let mut files = Files {
        data: true,
        names: [0; 1024],
        len: 0,
        selected: 0,
        first: 0,
        mode: Mode::List,
        path: [0; 37],
        path_len: 0,
        body: [0; 4096],
        body_len: 0,
        body_selected: false,
    };
    files.refresh();
    loop {
        files.draw();
        match event() {
            Some(Event::Key(k)) => files.key(k),
            Some(Event::Paste(k)) if (32..=126).contains(&k) || k == b'\n' => {
                if files.mode == Mode::Edit { files.key(k); }
            }
            Some(Event::Click(x, y)) => files.click(x, y),
            _ => {}
        }
    }
}
