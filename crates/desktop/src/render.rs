use aunivra_tiny_abi::{Draw, user};
use zi_ui::*;

pub const SCREEN: Rect = Rect::new(0, 0, 640, 480);
pub const BAR: Rect = Rect::new(0, 450, 640, 30);
const STRIDE: usize = 80;
const PLANE: usize = STRIDE * 480;
pub const BUFFER_SIZE: usize = 8 * PLANE;
static FONT: &[u8; 4096] = include_bytes!("font8x16.bin");

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(self, x: u16, y: u16) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn intersection(self, b: Self) -> Option<Self> {
        let x = self.x.max(b.x);
        let y = self.y.max(b.y);
        let r = (self.x as u32 + self.w as u32).min(b.x as u32 + b.w as u32);
        let d = (self.y as u32 + self.h as u32).min(b.y as u32 + b.h as u32);
        if r <= x as u32 || d <= y as u32 {
            None
        } else {
            Some(Self::new(
                x,
                y,
                (r - x as u32) as u16,
                (d - y as u32) as u16,
            ))
        }
    }
}

pub struct Renderer<'a> {
    pub clip: Rect,
    buffers: &'a mut [u8],
}

impl<'a> Renderer<'a> {
    pub fn new(clip: Rect, buffers: &'a mut [u8]) -> Self {
        Self { clip, buffers }
    }
    fn pixel_byte(&mut self, offset: usize, bits: u8, color: u8) {
        if offset >= PLANE || bits == 0 {
            return;
        }
        for plane in 0..4 {
            let p = &mut self.buffers[plane * PLANE + offset];
            if color & (1 << plane) != 0 {
                *p |= bits;
            } else {
                *p &= !bits;
            }
        }
    }
    fn push(&mut self, d: Draw) {
        if d.kind == 0 {
            let left = usize::from(d.x);
            let right = (left + usize::from(d.w)).min(640);
            if left >= right {
                return;
            }
            for y in usize::from(d.y)..(usize::from(d.y) + usize::from(d.h)).min(480) {
                for x in left / 8..right.div_ceil(8) {
                    let lo = left.saturating_sub(x * 8).min(8);
                    let hi = right.saturating_sub(x * 8).min(8);
                    let bits = (0xffu8 >> lo) & (0xffu8 << (8 - hi));
                    self.pixel_byte(y * STRIDE + x, bits, d.color);
                }
            }
        } else {
            let x = usize::from(d.x);
            let y = usize::from(d.y);
            if x >= 640 {
                return;
            }
            for (row, &bits) in d.mask.iter().enumerate() {
                if y + row >= 480 {
                    break;
                }
                let offset = (y + row) * STRIDE + x / 8;
                let shift = x % 8;
                self.pixel_byte(offset, bits >> shift, d.color);
                if shift != 0 && x / 8 + 1 < STRIDE {
                    self.pixel_byte(offset + 1, bits << (8 - shift), d.color);
                }
            }
        }
    }
    pub fn flush(&mut self) {
        let (frame, previous) = self.buffers.split_at_mut(4 * PLANE);
        let mut left = 80;
        let mut right = 0;
        let mut top = 480;
        let mut bottom = 0;
        for y in usize::from(self.clip.y)..(usize::from(self.clip.y) + usize::from(self.clip.h)).min(480) {
            for x in usize::from(self.clip.x) / 8..((usize::from(self.clip.x) + usize::from(self.clip.w)).min(640)).div_ceil(8) {
                let offset = y * STRIDE + x;
                if (0..4).any(|p| frame[p * PLANE + offset] != previous[p * PLANE + offset]) {
                    left = left.min(x);
                    right = right.max(x + 1);
                    top = top.min(y);
                    bottom = bottom.max(y + 1);
                }
            }
        }
        if left < right && top < bottom &&
            user::present(frame, (left * 8) as u16, top as u16, (right * 8) as u16, bottom as u16).is_ok()
        {
            for p in 0..4 {
                for y in top..bottom {
                    let start = p * PLANE + y * STRIDE + left;
                    let end = p * PLANE + y * STRIDE + right;
                    previous[start..end].copy_from_slice(&frame[start..end]);
                }
            }
        }
    }
    pub fn fill(&mut self, r: Rect, color: u8) {
        if let Some(r) = self.clip.intersection(r) {
            self.push(Draw {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                color,
                kind: 0,
                mask: [0; 16],
            });
        }
    }
    pub fn bevel(&mut self, r: Rect, pressed: bool) {
        if r.w < 4 || r.h < 4 {
            return;
        }
        self.fill(r, BLACK);
        self.fill(Rect::new(r.x + 1, r.y + 1, r.w - 2, r.h - 2), FACE);
        let (a, b) = if pressed {
            (SHADOW, LIGHT)
        } else {
            (WHITE, SHADOW)
        };
        self.fill(Rect::new(r.x + 1, r.y + 1, r.w - 2, 1), a);
        self.fill(Rect::new(r.x + 1, r.y + 1, 1, r.h - 2), a);
        self.fill(Rect::new(r.x + 2, r.y + r.h - 2, r.w - 3, 1), b);
        self.fill(Rect::new(r.x + r.w - 2, r.y + 2, 1, r.h - 3), b);
    }
    pub fn mask(&mut self, x: u16, y: u16, color: u8, rows: &[u8; 16]) {
        let Some(r) = self.clip.intersection(Rect::new(x, y, 8, 16)) else {
            return;
        };
        let mut mask = [0; 16];
        let mut bits = 0u8;
        for col in r.x..r.x + r.w {
            bits |= 0x80 >> (col - x);
        }
        for row in r.y..r.y + r.h {
            mask[(row - y) as usize] = rows[(row - y) as usize] & bits;
        }
        if mask.iter().any(|&v| v != 0) {
            self.push(Draw {
                x,
                y,
                w: 8,
                h: 16,
                kind: 1,
                color,
                mask,
            });
        }
    }
    pub fn text(&mut self, x: u16, y: u16, color: u8, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            let Some(x) = x.checked_add((i as u16).saturating_mul(8)) else {
                break;
            };
            if x >= 640 {
                break;
            }
            let i = b as usize * 16;
            self.mask(x, y, color, FONT[i..i + 16].try_into().unwrap());
        }
    }
    pub fn frame(&mut self, client: Rect, bytes: &[u8]) {
        let old = self.clip;
        let Some(clip) = old.intersection(client) else {
            return;
        };
        self.clip = clip;
        self.fill(client, FACE);
        let mut p = 2;
        while p < bytes.len() {
            let word = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
            match bytes[p] {
                1 if p + 10 <= bytes.len() => {
                    let x = word(p + 1);
                    let y = word(p + 3);
                    let w = word(p + 5);
                    let h = word(p + 7);
                    self.fill(
                        Rect::new(client.x.saturating_add(x), client.y.saturating_add(y), w, h),
                        bytes[p + 9],
                    );
                    p += 10;
                }
                2 if p + 7 <= bytes.len() => {
                    let x = word(p + 1);
                    let y = word(p + 3);
                    let n = bytes[p + 6] as usize;
                    if p + 7 + n > bytes.len() {
                        break;
                    }
                    self.text(
                        client.x.saturating_add(x),
                        client.y.saturating_add(y),
                        bytes[p + 5],
                        &bytes[p + 7..p + 7 + n],
                    );
                    p += 7 + n;
                }
                _ => break,
            }
        }
        self.clip = old;
    }
    pub fn icon(&mut self, index: usize, x: u16, y: u16) {
        let r = |dx, dy, w, h| Rect::new(x + dx, y + dy, w, h);
        match index {
            0 => {
                self.fill(r(1, 5, 12, 6), SHADOW);
                self.fill(r(2, 6, 10, 5), TITLE_LIGHT);
                self.fill(r(1, 9, 23, 14), BLACK);
                self.fill(r(2, 10, 21, 12), TITLE_LIGHT);
                self.fill(r(3, 11, 19, 1), LIGHT);
            }
            1 => {
                self.bevel(r(4, 1, 18, 23), false);
                self.fill(r(7, 4, 12, 5), SHADOW);
                for row in 0..3 {
                    for col in 0..3 {
                        self.fill(r(7 + col * 4, 11 + row * 4, 3, 3), BORDER);
                    }
                }
            }
            2 => {
                self.bevel(r(1, 1, 23, 23), false);
                self.fill(r(4, 4, 17, 17), WHITE);
                self.fill(r(12, 6, 1, 7), BLACK);
                self.fill(r(12, 12, 6, 1), BLACK);
            }
            3 => {
                self.bevel(r(1, 2, 23, 21), false);
                for row in 0..3 {
                    self.fill(r(4, 6 + row * 5, 16, 1), SHADOW);
                    self.fill(r(7 + row * 4, 5 + row * 5, 3, 3), TITLE);
                }
            }
            4 => {
                self.bevel(r(1, 2, 23, 21), false);
                self.fill(r(4, 5, 17, 13), BLACK);
                for col in 0..4 {
                    self.fill(r(6 + col * 4, 15 - col * 2, 2, 3 + col * 2), GREEN);
                }
            }
            _ => {
                self.bevel(r(1, 1, 23, 23), false);
                self.fill(r(5, 5, 15, 15), SELECT);
                self.fill(r(6, 9, 13, 2), BLUE);
                self.fill(r(6, 15, 13, 2), BLUE);
                self.fill(r(11, 6, 2, 13), BLUE);
            }
        }
    }
}
