#![no_std]
#![no_main]

mod render;
use aunivra_tiny_abi::{
    TICKS_PER_SECOND, entry,
    user::{self, Args},
};
use render::{BAR, Rect, Renderer, SCREEN};
use zi_ui::*;
entry!(main);

struct Window {
    id: usize,
    x: u16,
    y: u16,
    minimized: bool,
    frame: [u8; FRAME_SIZE],
    frame_len: usize,
    incoming: [u8; FRAME_SIZE],
    received: usize,
    keys: [u8; 32],
    key_len: usize,
}

impl Window {
    const fn empty() -> Self {
        Self {
            id: 0,
            x: 0,
            y: 0,
            minimized: false,
            frame: [0; FRAME_SIZE],
            frame_len: 0,
            incoming: [0; FRAME_SIZE],
            received: 0,
            keys: [0; 32],
            key_len: 0,
        }
    }
    fn rect(&self, app: usize) -> Rect {
        Rect::new(self.x, self.y, SIZES[app].0, SIZES[app].1)
    }
    fn enqueue(&mut self, bytes: &[u8]) {
        if self.key_len + bytes.len() <= self.keys.len() {
            self.keys[self.key_len..self.key_len + bytes.len()].copy_from_slice(bytes);
            self.key_len += bytes.len();
        }
    }
    fn poll(&mut self) -> bool {
        if self.key_len != 0 && user::send(self.id, self.keys[0]).is_ok() {
            self.keys.copy_within(1..self.key_len, 0);
            self.key_len -= 1;
        }
        let mut buf = [0; 512];
        let Ok(n) = user::receive(self.id, &mut buf) else {
            return false;
        };
        if n == 0 {
            return false;
        }
        if self.received + n > FRAME_SIZE {
            self.received = 0;
            return false;
        }
        self.incoming[self.received..self.received + n].copy_from_slice(&buf[..n]);
        self.received += n;
        if self.received >= 2 {
            let len = u16::from_le_bytes([self.incoming[0], self.incoming[1]]) as usize;
            if !(2..=FRAME_SIZE).contains(&len) || self.received > len {
                self.received = 0;
            } else if self.received == len {
                self.frame[..len].copy_from_slice(&self.incoming[..len]);
                self.frame_len = len;
                self.received = 0;
                return true;
            }
        }
        false
    }
}

struct Desktop {
    buffers: *mut u8,
    windows: [Window; APP_COUNT],
    order: [usize; APP_COUNT],
    menu: bool,
    mouse: (u16, u16),
    buttons: u8,
    drag: Option<(usize, u16, u16)>,
    prefs: [u8; 3],
    time: [u8; 8],
}

static mut STATE: Desktop = Desktop {
    buffers: core::ptr::null_mut(),
    windows: [const { Window::empty() }; APP_COUNT],
    order: [0, 1, 2, 3, 4, 5, 6],
    menu: false,
    mouse: (320, 240),
    buttons: 0,
    drag: None,
    prefs: [1, 0, 0],
    time: *b"00:00:00",
};

fn palette(prefs: [u8; 3]) {
    let mut colors = [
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
    if prefs[1] != 0 {
        colors[DESKTOP as usize] = (64, 73, 94);
    }
    if prefs[2] != 0 {
        colors[BLACK as usize] = (0, 0, 0);
        colors[SHADOW as usize] = (45, 45, 45);
        colors[BORDER as usize] = (75, 75, 75);
        colors[FACE as usize] = (255, 255, 255);
        colors[LIGHT as usize] = (255, 255, 255);
        colors[WHITE as usize] = (255, 255, 255);
        colors[MUTED as usize] = (0, 0, 0);
        colors[TITLE as usize] = (0, 0, 0);
        colors[DESKTOP as usize] = (0, 0, 0);
        colors[SELECT as usize] = (0, 0, 0);
    }
    for (i, (r, g, b)) in colors.into_iter().enumerate() {
        let _ = user::palette(i as u8, r, g, b);
    }
}

impl Desktop {
    fn preferences(&mut self) -> bool {
        let mut p = [1, 0, 0];
        if matches!(user::read(b"data/prefs", &mut p), Ok(2 | 3)) {
            let changed = self.prefs != p;
            self.prefs = p;
            changed
        } else {
            false
        }
    }
    fn active(&self) -> Option<usize> {
        self.order
            .iter()
            .rev()
            .copied()
            .find(|&i| self.windows[i].id != 0 && !self.windows[i].minimized)
    }
    fn focus(&mut self, i: usize) {
        self.windows[i].minimized = false;
        if let Some(p) = self.order.iter().position(|&n| n == i) {
            self.order.copy_within(p + 1.., p);
            self.order[APP_COUNT - 1] = i;
        }
    }
    fn open(&mut self, i: usize) {
        if self.windows[i].id == 0 {
            let id = match user::spawn(COMMANDS[i]) {
                Ok(id) => id,
                Err(code) => {
                    let _ = user::write(b"ZIYOU: SPAWN_FAILED ");
                    let mut n = [0; 10];
                    let _ = user::write(decimal(code.unsigned_abs(), &mut n));
                    let _ = user::write(b"\n");
                    return;
                }
            };
            let _ = user::write(b"ZIYOU: OPEN ");
            let _ = user::write(APP_NAMES[i]);
            let _ = user::write(b"\n");
            let w = &mut self.windows[i];
            w.id = id;
            w.x = (92 + i as u16 * 19).min(632 - SIZES[i].0);
            w.y = (35 + i as u16 * 15).min(446 - SIZES[i].1);
            w.minimized = false;
            w.frame_len = 0;
            w.received = 0;
            w.key_len = 0;
        }
        self.focus(i);
        self.menu = false;
    }
    fn close(&mut self, i: usize) {
        let _ = user::close(self.windows[i].id);
        self.windows[i].id = 0;
        self.windows[i].frame_len = 0;
        self.windows[i].key_len = 0;
    }
    fn key(&mut self, key: u8) {
        if key == 23 {
            if let Some(i) = self.active() {
                self.close(i);
            }
        } else if (0x85..=0x88).contains(&key) {
            if let Some(i) = self.active() {
                let w = &mut self.windows[i];
                match key {
                    0x85 => w.y = w.y.saturating_sub(10),
                    0x86 => w.y = (w.y + 10).min(450 - SIZES[i].1),
                    0x87 => w.x = w.x.saturating_sub(10),
                    _ => w.x = (w.x + 10).min(640 - SIZES[i].0),
                }
            }
        } else if (0x90..0x90 + APP_COUNT as u8).contains(&key) {
            self.open((key - 0x90) as usize);
        } else if self.menu {
            if key == 27 {
                self.menu = false;
            } else if (b'1'..b'1' + APP_COUNT as u8).contains(&key) {
                self.open((key - b'1') as usize);
            }
        } else if key == 9 {
            if let Some(i) = self.active() {
                let next = (0..APP_COUNT)
                    .map(|n| (i + n + 1) % APP_COUNT)
                    .find(|&j| self.windows[j].id != 0);
                if let Some(j) = next {
                    self.focus(j);
                }
            }
        } else if let Some(i) = self.active() {
            self.windows[i].enqueue(&[key]);
        }
    }
    fn click(&mut self, x: u16, y: u16) {
        if y >= 450 {
            if x < 85 {
                self.menu = !self.menu;
                return;
            }
            for i in 0..APP_COUNT {
                let r = Rect::new(88 + i as u16 * 65, 453, 62, 24);
                if r.contains(x, y) && self.windows[i].id != 0 {
                    if self.active() == Some(i) {
                        self.windows[i].minimized = true;
                    } else {
                        self.focus(i);
                    }
                    self.menu = false;
                    return;
                }
            }
            return;
        }
        if self.menu {
            if x < 180 && (240..450).contains(&y) {
                let i = ((y - 240) / 30) as usize;
                if i < APP_COUNT {
                    self.open(i);
                }
                return;
            }
            self.menu = false;
            return;
        }
        for &i in self.order.iter().rev() {
            let w = &self.windows[i];
            if w.id == 0 || w.minimized || !w.rect(i).contains(x, y) {
                continue;
            }
            let r = w.rect(i);
            let (lx, ly) = (x - r.x, y - r.y);
            if ly < 23 {
                if lx >= r.w - 23 {
                    self.close(i);
                } else if lx >= r.w - 44 {
                    self.windows[i].minimized = true;
                } else {
                    self.focus(i);
                    self.drag = Some((i, lx, ly));
                }
            } else {
                self.focus(i);
                let cx = lx.saturating_sub(4);
                let cy = ly.saturating_sub(24);
                let bytes = [
                    0xff,
                    (cx % 127 + 1) as u8,
                    (cx / 127 + 1) as u8,
                    (cy % 127 + 1) as u8,
                    (cy / 127 + 1) as u8,
                    1,
                ];
                self.windows[i].enqueue(&bytes);
            }
            return;
        }
        if x < 76 {
            let i = (y / 66) as usize;
            if i < APP_COUNT {
                self.open(i);
            }
        }
    }
    fn window(&self, r: &mut Renderer, i: usize) {
        let w = &self.windows[i];
        let b = w.rect(i);
        if r.clip.intersection(b).is_none() {
            return;
        }
        r.bevel(b, false);
        let active = self.active() == Some(i);
        r.fill(
            Rect::new(b.x + 3, b.y + 3, b.w - 6, 19),
            if active { TITLE } else { SHADOW },
        );
        r.text(b.x + 8, b.y + 4, WHITE, APP_NAMES[i]);
        let close = Rect::new(b.x + b.w - 22, b.y + 4, 17, 17);
        let mini = Rect::new(b.x + b.w - 42, b.y + 4, 17, 17);
        r.bevel(close, false);
        r.bevel(mini, false);
        r.text(close.x + 5, close.y, BLACK, b"x");
        r.fill(Rect::new(mini.x + 4, mini.y + 11, 9, 2), BLACK);
        let client = Rect::new(b.x + 4, b.y + 24, b.w - 8, b.h - 28);
        r.fill(client, FACE);
        if w.frame_len >= 2 {
            r.frame(client, &w.frame[..w.frame_len]);
        }
    }
    fn paint(&self, clip: Rect) {
        let Some(clip) = clip.intersection(SCREEN) else {
            return;
        };
        // Only the desktop accesses these pages, and painting is synchronous.
        let buffers = unsafe { core::slice::from_raw_parts_mut(self.buffers, render::BUFFER_SIZE) };
        let mut r = Renderer::new(clip, buffers);
        r.fill(SCREEN, DESKTOP);
        for i in 0..APP_COUNT {
            let y = 7 + i as u16 * 66;
            r.icon(i, 18, y);
            let name = APP_NAMES[i];
            let x = 38u16.saturating_sub((name.len() as u16 * 8) / 2);
            r.text(x + 1, y + 27, BLACK, name);
            r.text(x, y + 26, WHITE, name);
        }
        for &i in &self.order {
            if self.windows[i].id != 0 && !self.windows[i].minimized {
                self.window(&mut r, i);
            }
        }
        r.bevel(BAR, false);
        r.bevel(Rect::new(3, 453, 79, 24), self.menu);
        r.text(10, 456, BLACK, b"Start");
        for i in 0..APP_COUNT {
            if self.windows[i].id == 0 {
                continue;
            }
            let b = Rect::new(88 + i as u16 * 65, 453, 62, 24);
            r.bevel(b, self.active() == Some(i));
            let name = match i {
                1 => b"Calc" as &[u8],
                3 => b"Setup",
                _ => APP_NAMES[i],
            };
            r.text(b.x + 4, b.y + 3, BLACK, name);
        }
        r.bevel(Rect::new(559, 453, 78, 24), true);
        let n = if self.prefs[0] != 0 { 8 } else { 5 };
        r.text(565, 456, BLACK, &self.time[..n]);
        if self.menu {
            r.bevel(Rect::new(2, 240, 178, 210), false);
            for i in 0..APP_COUNT {
                let y = 241 + i as u16 * 30;
                r.icon(i, 9, y + 2);
                r.text(40, y + 5, BLACK, APP_NAMES[i]);
            }
        }
        let (x, y) = self.mouse;
        const OUTLINE: [u8; 16] = [
            0x80, 0xc0, 0xe0, 0xf0, 0xf8, 0xfc, 0xfe, 0xff, 0xf8, 0xd8, 0x8c, 0x0c, 0x06, 0x06,
            0x03, 0,
        ];
        const INSIDE: [u8; 16] = [
            0, 0x40, 0x60, 0x70, 0x78, 0x7c, 0x7e, 0x78, 0x68, 0x48, 0x04, 0x04, 0x02, 0x02, 0, 0,
        ];
        r.mask(x, y, BLACK, &OUTLINE);
        r.mask(x, y, WHITE, &INSIDE);
        r.flush();
    }
}

fn main(_: Args) -> u8 {
    let Ok(buffers) = (unsafe { user::pages(render::BUFFER_SIZE.div_ceil(4096)) }) else {
        return 1;
    };
    let d = unsafe { &mut *core::ptr::addr_of_mut!(STATE) };
    d.buffers = buffers;
    d.preferences();
    palette(d.prefs);
    d.time = clock_bytes(user::time(), d.prefs[0] != 0);
    d.paint(SCREEN);
    let _ = user::write(b"ZIYOU: DESKTOP_READY\n");
    let mut sampled = user::ticks();
    loop {
        let mut repaint = false;
        let mut active = false;
        for i in 0..APP_COUNT {
            if d.windows[i].id == 0 {
                continue;
            }
            let first_frame = d.windows[i].frame_len == 0;
            if d.windows[i].poll() {
                active = true;
                if i == 5 && first_frame {
                    let _ = user::write(b"ZIYOU: FREE_KIB ");
                    let mut digits = [0; 10];
                    let _ = user::write(decimal(user::free_pages() * 4, &mut digits));
                    let _ = user::write(b"\n");
                }
                if i == 3 && d.preferences() {
                    palette(d.prefs);
                    repaint = true;
                }
                if !d.windows[i].minimized {
                    d.paint(d.windows[i].rect(i));
                }
            }
        }
        let p = user::pointer();
        let pos = ((p & 1023) as u16, ((p >> 10) & 511) as u16);
        let buttons = ((p >> 19) & 7) as u8;
        if pos != d.mouse {
            active = true;
            let old = d.mouse;
            d.mouse = pos;
            if let Some((i, dx, dy)) = d.drag {
                if buttons & 1 != 0 {
                    let before = d.windows[i].rect(i);
                    d.windows[i].x = pos.0.saturating_sub(dx).min(640 - SIZES[i].0);
                    d.windows[i].y = pos.1.saturating_sub(dy).min(450 - SIZES[i].1);
                    d.paint(before);
                    d.paint(d.windows[i].rect(i));
                }
            }
            d.paint(Rect::new(old.0, old.1, 8, 16));
            d.paint(Rect::new(pos.0, pos.1, 8, 16));
        }
        if buttons & 1 != 0 && d.buttons & 1 == 0 {
            active = true;
            d.click(pos.0, pos.1);
            repaint = true;
        }
        if buttons & 1 == 0 {
            d.drag = None;
        }
        d.buttons = buttons;
        if let Ok(Some(key)) = user::key(false) {
            active = true;
            if d.menu || key == 9 || key == 23 || (0x85..=0x88).contains(&key) || (0x90..0x90 + APP_COUNT as u8).contains(&key) {
                repaint = true;
            }
            d.key(key);
        }
        let now = user::ticks();
        if now.wrapping_sub(sampled) >= TICKS_PER_SECOND {
            sampled = now;
            let time = clock_bytes(user::time(), d.prefs[0] != 0);
            if time != d.time {
                d.time = time;
                d.paint(BAR);
            }
        }
        if repaint {
            d.paint(SCREEN);
        }
        // Poll more often during input and drawing, and back off while idle.
        let _ = user::sleep(if active || d.drag.is_some() {
            1
        } else {
            TICKS_PER_SECOND / 10
        });
    }
}
