#![no_std]

pub const BLACK: u8 = 0;
pub const SHADOW: u8 = 1;
pub const BORDER: u8 = 2;
pub const FACE: u8 = 3;
pub const LIGHT: u8 = 4;
pub const WHITE: u8 = 5;
pub const MUTED: u8 = 6;
pub const TITLE: u8 = 7;
pub const TITLE_LIGHT: u8 = 8;
pub const DESKTOP: u8 = 9;
pub const SELECT: u8 = 10;
pub const BLUE: u8 = 11;
pub const RED: u8 = 12;
pub const GREEN: u8 = 13;
pub const FRAME_SIZE: usize = 1536;

/// Persisted desktop preferences. Older two- and three-byte files remain valid.
pub const PREF_BYTES: usize = 8;
pub const SECONDS: usize = 0;
pub const COLOR: usize = 1;
pub const CONTRAST: usize = 2;
pub const DARK: usize = 3;
pub const AUTO_HIDE: usize = 4;
pub const RESOURCE: usize = 5;
pub const MINIMAL: usize = 6;

pub fn preferences(bytes: &[u8]) -> [u8; PREF_BYTES] {
    let mut prefs = [1, 0, 0, 0, 0, 0, 0, 0];
    if matches!(bytes.len(), 2 | 3 | PREF_BYTES) {
        let len = bytes.len();
        for i in 0..len { prefs[i] = u8::from(bytes[i] != 0); }
    }
    prefs
}

pub const APP_COUNT: usize = 7;
pub const APP_NAMES: [&[u8]; APP_COUNT] = [
    b"Files",
    b"Calculator",
    b"Clock",
    b"Settings",
    b"Tasks",
    b"Browser",
    b"Shell",
];
pub const COMMANDS: [&[u8]; APP_COUNT] = [
    b"files.elf",
    b"calc.elf",
    b"clock.elf",
    b"settings.elf",
    b"tasks.elf",
    b"browser.elf",
    b"shell.elf",
];
pub const SIZES: [(u16, u16); APP_COUNT] = [
    (350, 350),
    (232, 252),
    (216, 120),
    (312, 206),
    (360, 300),
    (470, 330),
    (444, 310),
];

/// A complete, bounded display list. Coordinates are relative to the client.
pub struct Canvas {
    bytes: [u8; FRAME_SIZE],
    len: usize,
}

impl Canvas {
    pub fn new() -> Self {
        Self {
            bytes: [0; FRAME_SIZE],
            len: 2,
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        if self.len + bytes.len() <= self.bytes.len() {
            self.bytes[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
        }
    }

    pub fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: u8) {
        let [a, b] = x.to_le_bytes();
        let [c, d] = y.to_le_bytes();
        let [e, f] = w.to_le_bytes();
        let [g, h] = h.to_le_bytes();
        self.append(&[1, a, b, c, d, e, f, g, h, color]);
    }

    pub fn text(&mut self, x: u16, y: u16, color: u8, text: &[u8]) {
        let text = &text[..text.len().min(80)];
        let mut cmd = [0; 87];
        cmd[0] = 2;
        cmd[1..3].copy_from_slice(&x.to_le_bytes());
        cmd[3..5].copy_from_slice(&y.to_le_bytes());
        cmd[5] = color;
        cmd[6] = text.len() as u8;
        cmd[7..7 + text.len()].copy_from_slice(text);
        self.append(&cmd[..7 + text.len()]);
    }

    pub fn bevel(&mut self, x: u16, y: u16, w: u16, h: u16, pressed: bool) {
        if w < 4 || h < 4 {
            return;
        }
        self.fill(x, y, w, h, BLACK);
        self.fill(x + 1, y + 1, w - 2, h - 2, FACE);
        let (a, b) = if pressed {
            (SHADOW, LIGHT)
        } else {
            (WHITE, SHADOW)
        };
        self.fill(x + 1, y + 1, w - 2, 1, a);
        self.fill(x + 1, y + 1, 1, h - 2, a);
        self.fill(x + 2, y + h - 2, w - 3, 1, b);
        self.fill(x + w - 2, y + 2, 1, h - 3, b);
    }

    pub fn button(&mut self, x: u16, y: u16, w: u16, label: &[u8]) {
        self.bevel(x, y, w, 25, false);
        let width = (label.len() * 8) as u16;
        self.text(x + w.saturating_sub(width) / 2, y + 4, BLACK, label);
    }

    #[cfg(target_arch = "x86")]
    pub fn present(&mut self) {
        self.bytes[..2].copy_from_slice(&(self.len as u16).to_le_bytes());
        let _ = aunivra_tiny_abi::user::write(&self.bytes[..self.len]);
    }
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

pub enum Event {
    Key(u8),
    Click(u16, u16),
    RightClick(u16, u16),
    Drop(u16, u16),
    Paste(u8),
}

#[cfg(target_arch = "x86")]
pub fn event() -> Option<Event> {
    use aunivra_tiny_abi::user;
    let key = user::key(true).ok().flatten()?;
    decode_event(key)
}

#[cfg(target_arch = "x86")]
pub fn try_event() -> Option<Event> {
    let key = aunivra_tiny_abi::user::key(false).ok().flatten()?;
    decode_event(key)
}

#[cfg(target_arch = "x86")]
fn decode_event(key: u8) -> Option<Event> {
    use aunivra_tiny_abi::user;
    if key == 0xfd { return Some(Event::Paste(user::key(true).ok().flatten()?)); }
    if key == 0xfc {
        let mut bytes = [0u8; 4];
        for byte in &mut bytes { *byte = user::key(true).ok().flatten()?; }
        let x = u16::from(bytes[0].saturating_sub(1)) + u16::from(bytes[1].saturating_sub(1)) * 127;
        let y = u16::from(bytes[2].saturating_sub(1)) + u16::from(bytes[3].saturating_sub(1)) * 127;
        return Some(Event::Drop(x, y));
    }
    if key != 0xff {
        return Some(Event::Key(key));
    }
    let mut bytes = [0u8; 5];
    for byte in &mut bytes {
        *byte = user::key(true).ok().flatten()?;
    }
    let x = u16::from(bytes[0].saturating_sub(1)) + u16::from(bytes[1].saturating_sub(1)) * 127;
    let y = u16::from(bytes[2].saturating_sub(1)) + u16::from(bytes[3].saturating_sub(1)) * 127;
    Some(if bytes[4] == 2 { Event::RightClick(x, y) } else { Event::Click(x, y) })
}

/// Ask the desktop to close a window after the user confirms.
#[cfg(target_arch = "x86")]
pub fn close_task(task: &aunivra_tiny_abi::TaskInfo) {
    let mut packet = [0u8; 23];
    packet[..2].copy_from_slice(&23u16.to_le_bytes());
    packet[2] = 0xfa;
    packet[3..7].copy_from_slice(&task.id.to_le_bytes());
    packet[7..].copy_from_slice(&task.name);
    let _ = aunivra_tiny_abi::user::write(&packet);
}

/// Send text to the desktop clipboard without changing the displayed frame.
#[cfg(target_arch = "x86")]
pub fn copy_text(text: &[u8]) {
    let n = text.len().min(1024);
    let mut packet = [0; 1027];
    packet[..2].copy_from_slice(&((n + 3) as u16).to_le_bytes());
    packet[2] = 0xfe;
    packet[3..3 + n].copy_from_slice(&text[..n]);
    let _ = aunivra_tiny_abi::user::write(&packet[..3 + n]);
}

/// Ask the desktop to open a PNG in its image viewer.
#[cfg(target_arch = "x86")]
pub fn open_image(path: &[u8]) {
    let n = path.len().min(37);
    let mut packet = [0; 40];
    packet[..2].copy_from_slice(&((n + 3) as u16).to_le_bytes());
    packet[2] = 0xfb;
    packet[3..3 + n].copy_from_slice(&path[..n]);
    let _ = aunivra_tiny_abi::user::write(&packet[..3 + n]);
}

/// Ask the desktop to open a terminal in an absolute directory.
#[cfg(target_arch = "x86")]
pub fn open_terminal(path: &[u8]) {
    if path.is_empty() || path.len() > 38 { return; }
    let mut packet = [0; 41];
    packet[..2].copy_from_slice(&((path.len() + 3) as u16).to_le_bytes());
    packet[2] = 0xf9;
    packet[3..3 + path.len()].copy_from_slice(path);
    let _ = aunivra_tiny_abi::user::write(&packet[..3 + path.len()]);
}

pub fn decimal(mut n: u32, out: &mut [u8; 10]) -> &[u8] {
    let mut i = 10;
    loop {
        i -= 1;
        out[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return &out[i..];
        }
    }
}

pub fn clock_bytes(time: u32, seconds: bool) -> [u8; 8] {
    let mut out = *b"00:00:00";
    for (i, shift) in [(0, 16), (3, 8), (6, 0)] {
        let n = ((time >> shift) & 255) as u8;
        out[i] = b'0' + n / 10;
        out[i + 1] = b'0' + n % 10;
    }
    if !seconds {
        out[5..].fill(b' ');
    }
    out
}
