//! Packed 4-bit indexed images used by the desktop renderer.
extern crate alloc;
use alloc::vec::Vec;

pub struct Image {
    pub width: u16,
    pub height: u16,
    pub palette: [(u8, u8, u8); 16],
    pub pixels: Vec<u8>,
}

impl Image {
    /// Capture a 640×480 VGA planar framebuffer as packed palette indices.
    pub fn from_planes(frame: &[u8], palette: [(u8, u8, u8); 16]) -> Option<Self> {
        const PLANE: usize = 80 * 480;
        if frame.len() != 4 * PLANE { return None; }
        let mut pixels = Vec::with_capacity(640 * 480 / 2);
        for offset in 0..PLANE {
            for bit in (0..8).step_by(2) {
                let mut pair = 0;
                for plane in 0..4 {
                    let byte = frame[plane * PLANE + offset];
                    pair |= ((byte >> (7 - bit)) & 1) << (plane + 4);
                    pair |= ((byte >> (6 - bit)) & 1) << plane;
                }
                pixels.push(pair);
            }
        }
        Some(Self { width: 640, height: 480, palette, pixels })
    }
}
