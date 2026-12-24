//! Native desktop drawing and path helpers.
#![no_std]

use ziy_native_sdk::{VIDEO_BAND_BYTES, VIDEO_BAND_HEIGHT, VIDEO_BYTES, VIDEO_HEIGHT, VIDEO_STRIDE, VIDEO_WIDTH};

const FONT: &[u8; 4096] = include_bytes!("../../../crates/desktop/src/font8x16.bin");
#[cfg(test)]
const PLANE: usize = VIDEO_STRIDE * VIDEO_HEIGHT;

/// A four-plane VGA frame. The caller owns its storage.
pub struct Frame<'a> {
    bytes: &'a mut [u8],
    top: usize,
    height: usize,
}

impl<'a> Frame<'a> {
    pub fn new(bytes: &'a mut [u8; VIDEO_BYTES]) -> Self {
        Self { bytes, top: 0, height: VIDEO_HEIGHT }
    }
    /// Draw into a fixed-height band using screen coordinates.
    pub fn band(bytes: &'a mut [u8; VIDEO_BAND_BYTES], top: usize) -> Option<Self> {
        if top >= VIDEO_HEIGHT || top % VIDEO_BAND_HEIGHT != 0 { return None; }
        Some(Self { bytes, top, height: VIDEO_BAND_HEIGHT })
    }
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }
    pub fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: u8) {
        let right = x.saturating_add(w).min(VIDEO_WIDTH);
        let bottom = y.saturating_add(h).min(self.top + self.height);
        let y = y.max(self.top);
        if x >= right || y >= bottom {
            return;
        }
        for row in y..bottom {
            for col in x / 8..right.div_ceil(8) {
                let lo = x.saturating_sub(col * 8).min(8);
                let hi = right.saturating_sub(col * 8).min(8);
                let mask = (0xffu16 >> lo) as u8 & (0xffu16 << (8 - hi)) as u8;
                let at = (row - self.top) * VIDEO_STRIDE + col;
                for plane in 0..4 {
                    let byte = &mut self.bytes[plane * VIDEO_STRIDE * self.height + at];
                    if color & (1 << plane) != 0 {
                        *byte |= mask;
                    } else {
                        *byte &= !mask;
                    }
                }
            }
        }
    }
    pub fn text(&mut self, x: usize, y: usize, color: u8, text: &[u8]) {
        for (i, &ch) in text.iter().enumerate() {
            let px = x.saturating_add(i.saturating_mul(8));
            if px >= VIDEO_WIDTH {
                break;
            }
            for row in 0..16 {
                let bits = FONT[usize::from(ch) * 16 + row];
                for col in 0..8 {
                    if bits & (0x80 >> col) != 0 {
                        self.fill(px + col, y + row, 1, 1, color);
                    }
                }
            }
        }
    }
    pub fn bevel(&mut self, x: usize, y: usize, w: usize, h: usize, pressed: bool) {
        if w < 4 || h < 4 {
            return;
        }
        use zi_ui::{BLACK, FACE, SHADOW, WHITE};
        self.fill(x, y, w, h, BLACK);
        self.fill(x + 1, y + 1, w - 2, h - 2, FACE);
        let (light, dark) = if pressed {
            (SHADOW, WHITE)
        } else {
            (WHITE, SHADOW)
        };
        self.fill(x + 1, y + 1, w - 2, 1, light);
        self.fill(x + 1, y + 1, 1, h - 2, light);
        self.fill(x + 2, y + h - 2, w - 3, 1, dark);
        self.fill(x + w - 2, y + 2, 1, h - 3, dark);
    }
    pub fn button(&mut self, x: usize, y: usize, w: usize, label: &[u8]) {
        self.bevel(x, y, w, 26, false);
        self.text(
            x + w.saturating_sub(label.len() * 8) / 2,
            y + 5,
            zi_ui::BLACK,
            label,
        );
    }
}

/// An absolute FAT path with checked components.
#[derive(Clone, Copy)]
pub struct Path {
    bytes: [u8; 256],
    len: usize,
}
impl Path {
    pub const fn root() -> Self {
        let mut bytes = [0; 256];
        bytes[0] = b'/';
        Self { bytes, len: 1 }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.bytes()).unwrap()
    }
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let bytes = bytes.strip_prefix(b"/").unwrap_or(bytes);
        if bytes.is_empty() {
            return Some(Self::root());
        }
        bytes
            .split(|&b| b == b'/')
            .try_fold(Self::root(), |path, part| path.join(part))
    }
    pub fn join(self, name: &[u8]) -> Option<Self> {
        if name.is_empty()
            || name == b"."
            || name == b".."
            || core::str::from_utf8(name).is_err()
            || name.iter().any(|&b| b == 0 || b == b'/' || b == b'\\')
        {
            return None;
        }
        let mut out = self;
        let slash = usize::from(out.len != 1);
        let end = out.len.checked_add(slash)?.checked_add(name.len())?;
        if end > 255 {
            return None;
        }
        if slash != 0 {
            out.bytes[out.len] = b'/';
            out.len += 1;
        }
        out.bytes[out.len..end].copy_from_slice(name);
        out.len = end;
        Some(out)
    }
    pub fn parent(mut self) -> Self {
        self.len = self
            .bytes()
            .iter()
            .rposition(|&b| b == b'/')
            .unwrap_or(0)
            .max(1);
        self
    }
    pub fn is_root(&self) -> bool {
        self.len == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_are_bounded_and_cannot_escape_root() {
        let root = Path::root();
        assert!(root.join(b"..").is_none());
        assert!(root.join(b"a/b").is_none());
        assert!(root.join(&[b'a'; 255]).is_none());
        let dir = root.join(b"one").unwrap().join(b"two").unwrap();
        assert_eq!(dir.bytes(), b"/one/two");
        assert_eq!(dir.parent().bytes(), b"/one");
        assert!(dir.parent().parent().is_root());
        assert_eq!(Path::parse(b"/one/two").unwrap().bytes(), b"/one/two");
        assert!(Path::parse(b"/one/../two").is_none());
        assert!(Path::parse(b"/one//two").is_none());
    }
    #[test]
    fn fill_clips_and_preserves_neighboring_pixels() {
        let mut data = [0; VIDEO_BYTES];
        let mut frame = Frame::new(&mut data);
        frame.fill(7, 479, 3, 9, 5);
        assert_eq!(data[479 * VIDEO_STRIDE], 1);
        assert_eq!(data[479 * VIDEO_STRIDE + 1], 0xc0);
        assert_eq!(data[2 * PLANE + 479 * VIDEO_STRIDE], 1);
        assert_eq!(data[PLANE + 479 * VIDEO_STRIDE], 0);
    }

    #[test]
    fn bands_match_full_frame_across_boundaries() {
        fn draw(frame: &mut Frame<'_>) {
            frame.fill(0, 0, VIDEO_WIDTH, VIDEO_HEIGHT, 2);
            frame.bevel(13, 22, 180, 85, false);
            frame.text(20, 27, 7, b"Across bands");
            frame.fill(630, 475, 20, 20, 15);
        }
        let mut full = [0; VIDEO_BYTES];
        draw(&mut Frame::new(&mut full));
        let mut band = [0; VIDEO_BAND_BYTES];
        for top in (0..VIDEO_HEIGHT).step_by(VIDEO_BAND_HEIGHT) {
            let mut frame = Frame::band(&mut band, top).unwrap();
            draw(&mut frame);
            for plane in 0..4 {
                let src = plane * VIDEO_STRIDE * VIDEO_BAND_HEIGHT;
                let dst = plane * PLANE + top * VIDEO_STRIDE;
                let len = VIDEO_STRIDE * VIDEO_BAND_HEIGHT;
                assert_eq!(&band[src..src + len], &full[dst..dst + len]);
            }
        }
        assert!(Frame::band(&mut band, 1).is_none());
        assert!(Frame::band(&mut band, VIDEO_HEIGHT).is_none());
    }
}
