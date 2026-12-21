use aunivra_tiny_abi::{Draw, user};
use zi_ui::*;
pub use zi_desktop::workspace::Rect;

pub const SCREEN: Rect = Rect::new(0, 0, 640, 480);
pub const BAR: Rect = Rect::new(0, 450, 640, 30);
pub const STRIDE: usize = 80;
pub const PLANE: usize = STRIDE * 480;
pub const BUFFER_SIZE: usize = 8 * PLANE;
static FONT: &[u8; 4096] = include_bytes!("font8x16.bin");

pub struct Renderer<'a> {
    pub clip: Rect,
    pub minimal: bool,
    buffers: &'a mut [u8],
}

impl<'a> Renderer<'a> {
    pub fn new(clip: Rect, buffers: &'a mut [u8]) -> Self {
        Self { clip, buffers, minimal: false }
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

    pub fn image(&mut self, dest: Rect, image: &zi_desktop::png::Image, colors: &[(u8, u8, u8); 16]) {
        let Some(clip) = self.clip.intersection(dest) else { return; };
        let mut map = [0u8; 16];
        for (i, &(r, g, b)) in image.palette.iter().enumerate() {
            let distance = |&(cr, cg, cb): &(u8, u8, u8)| {
                let (dr, dg, db) = (i32::from(r) - i32::from(cr), i32::from(g) - i32::from(cg), i32::from(b) - i32::from(cb));
                dr * dr + dg * dg + db * db
            };
            map[i] = (0..16).min_by_key(|&j| distance(&colors[j])).unwrap_or(0) as u8;
        }
        for y in clip.y..clip.y + clip.h {
            let sy = usize::from(y - dest.y) * image.height as usize / dest.h as usize;
            for x in clip.x..clip.x + clip.w {
                let sx = usize::from(x - dest.x) * image.width as usize / dest.w as usize;
                let byte = image.pixels[sy * (image.width as usize).div_ceil(2) + sx / 2];
                let index = if sx & 1 == 0 { byte >> 4 } else { byte & 15 };
                self.pixel_byte(usize::from(y) * STRIDE + usize::from(x) / 8, 0x80 >> (x % 8), map[index as usize]);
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
        if self.minimal { return; }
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
    pub fn frame(&mut self, client: Rect, bytes: &[u8], sx: u16, sy: u16) {
        let old = self.clip;
        let Some(clip) = old.intersection(client) else {
            return;
        };
        self.clip = clip;
        self.fill(client, FACE);
        let view = Rect::new(sx, sy, client.w, client.h);
        let translate = |r: Rect| Rect::new(client.x + (r.x - sx), client.y + (r.y - sy), r.w, r.h);
        let mut p = 2;
        while p < bytes.len() {
            let word = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
            match bytes[p] {
                1 if p + 10 <= bytes.len() => {
                    let x = word(p + 1);
                    let y = word(p + 3);
                    let w = word(p + 5);
                    let h = word(p + 7);
                    if let Some(r) = view.intersection(Rect::new(x, y, w, h)) {
                        self.fill(translate(r), bytes[p + 9]);
                    }
                    p += 10;
                }
                2 if p + 7 <= bytes.len() => {
                    let x = word(p + 1);
                    let y = word(p + 3);
                    let n = bytes[p + 6] as usize;
                    if p + 7 + n > bytes.len() {
                        break;
                    }
                    for (col, &b) in bytes[p + 7..p + 7 + n].iter().enumerate() {
                        let gx = x.saturating_add(col as u16 * 8);
                        let Some(glyph) = view.intersection(Rect::new(gx, y, 8, 16)) else { continue; };
                        let mut rows = [0; 16];
                        let shift = glyph.x - gx;
                        let mask = 0xffu8 << (8 - glyph.w);
                        for row in 0..glyph.h as usize {
                            rows[row] = (FONT[b as usize * 16 + (glyph.y - y) as usize + row] << shift) & mask;
                        }
                        let at = translate(glyph);
                        self.mask(at.x, at.y, bytes[p + 5], &rows);
                    }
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
