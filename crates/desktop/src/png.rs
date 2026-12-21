//! Indexed PNGs for screenshots and the lightweight image viewer.
use alloc::{vec, vec::Vec};
use crate::workspace::Rect;
pub use crate::capture::Image;

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
pub type Colors = [(u8, u8, u8); 16];

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 { crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1)); }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

struct Bits { out: Vec<u8>, word: u32, count: u8 }
impl Bits {
    fn put(&mut self, value: u32, n: u8) {
        self.word |= value << self.count;
        self.count += n;
        while self.count >= 8 {
            self.out.push(self.word as u8); self.word >>= 8; self.count -= 8;
        }
    }
    fn code(&mut self, code: u32, bits: u8) { self.put(code.reverse_bits() >> (32 - bits), bits); }
    fn symbol(&mut self, s: u32) {
        match s {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xc0 + s - 280, 8),
        }
    }
}

const LENGTH: [usize; 29] = [3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
const DISTANCE: [usize; 30] = [1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577];

// Fixed Huffman codes keep compression memory bounded on the small guest stack.
fn deflate(input: &[u8]) -> Vec<u8> {
    let mut bits = Bits { out: vec![0x78, 0x01], word: 0, count: 0 };
    bits.put(3, 3);
    let mut head = vec![usize::MAX; 16384];
    let mut previous = vec![usize::MAX; input.len()];
    let hash = |i: usize| ((usize::from(input[i]) * 251 + usize::from(input[i+1])) * 251 + usize::from(input[i+2])) & 16383;
    let mut pos = 0;
    while pos < input.len() {
        let mut best = 0;
        let mut distance = 0;
        if pos + 2 < input.len() {
            let mut candidate = head[hash(pos)];
            for _ in 0..64 {
                if candidate == usize::MAX || pos - candidate > 32768 { break; }
                let limit = (input.len() - pos).min(258);
                let mut n = 0;
                while n < limit && input[candidate + n] == input[pos + n] { n += 1; }
                if n >= 3 && n > best { best = n; distance = pos - candidate; }
                if best == limit { break; }
                candidate = previous[candidate];
            }
        }
        let consumed = if best >= 3 {
            let l = LENGTH.iter().rposition(|&base| base <= best).unwrap();
            bits.symbol(257 + l as u32);
            let extra = if l < 8 || l == 28 { 0 } else { (l / 4 - 1) as u8 };
            bits.put((best - LENGTH[l]) as u32, extra);
            let d = DISTANCE.iter().rposition(|&base| base <= distance).unwrap();
            bits.code(d as u32, 5);
            let extra = if d < 4 { 0 } else { (d / 2 - 1) as u8 };
            bits.put((distance - DISTANCE[d]) as u32, extra);
            best
        } else { bits.symbol(u32::from(input[pos])); 1 };
        for i in pos..pos + consumed {
            if i + 2 < input.len() {
                let h = hash(i); previous[i] = head[h]; head[h] = i;
            }
        }
        pos += consumed;
    }
    bits.symbol(256);
    if bits.count != 0 { bits.out.push(bits.word as u8); }
    let (mut a, mut b) = (1u32, 0u32);
    for &v in input { a = (a + u32::from(v)) % 65521; b = (b + a) % 65521; }
    bits.out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    bits.out
}

pub fn screenshot(planes: &[u8], area: Rect, palette: Colors) -> Option<Vec<u8>> {
    const PLANE: usize = 80 * 480;
    if planes.len() < 4 * PLANE || area.w == 0 || area.h == 0
        || u32::from(area.x) + u32::from(area.w) > 640 || u32::from(area.y) + u32::from(area.h) > 480 { return None; }
    let mut raw = Vec::with_capacity((usize::from(area.w).div_ceil(2) + 1) * usize::from(area.h));
    if area == Rect::new(0, 0, 640, 480) {
        let image = Image::from_planes(&planes[..4 * PLANE], palette)?;
        for row in image.pixels.chunks_exact(320) { raw.push(0); raw.extend_from_slice(row); }
    } else { for y in area.y..area.y + area.h {
        raw.push(0); // PNG filter None
        let pixel = |x: u16| {
            let at = usize::from(y) * 80 + usize::from(x) / 8;
            let mask = 0x80 >> (x % 8);
            (0..4).fold(0u8, |c, p| c | (u8::from(planes[p * PLANE + at] & mask != 0) << p))
        };
        for dx in (0..area.w).step_by(2) {
            let high = pixel(area.x + dx);
            let low = if dx + 1 < area.w { pixel(area.x + dx + 1) } else { 0 };
            raw.push((high << 4) | low);
        }
    } }
    let mut out = Vec::new();
    out.extend_from_slice(SIGNATURE);
    let mut header = [0u8; 13];
    header[..4].copy_from_slice(&u32::from(area.w).to_be_bytes());
    header[4..8].copy_from_slice(&u32::from(area.h).to_be_bytes());
    header[8] = 4; header[9] = 3;
    chunk(&mut out, b"IHDR", &header);
    let mut colors = [0; 48];
    for (dst, (r,g,b)) in colors.chunks_exact_mut(3).zip(palette) { dst.copy_from_slice(&[r,g,b]); }
    chunk(&mut out, b"PLTE", &colors);
    chunk(&mut out, b"IDAT", &deflate(&raw));
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

pub fn decode(bytes: &[u8]) -> Option<Image> {
    if !bytes.starts_with(SIGNATURE) { return None; }
    let mut pos = 8usize;
    let mut dimensions = None;
    let mut palette = None;
    let mut data = Vec::new();
    let mut ended = false;
    while pos + 12 <= bytes.len() {
        let n = u32::from_be_bytes(bytes[pos..pos+4].try_into().ok()?) as usize;
        let end = pos.checked_add(12)?.checked_add(n)?;
        if end > bytes.len() { return None; }
        let kind = &bytes[pos+4..pos+8];
        let body = &bytes[pos+8..end-4];
        if crc32(&bytes[pos+4..end-4]) != u32::from_be_bytes(bytes[end-4..end].try_into().ok()?) { return None; }
        match kind {
            b"IHDR" if body.len() == 13 && body[8..] == [4,3,0,0,0] => {
                let w = u32::from_be_bytes(body[..4].try_into().ok()?);
                let h = u32::from_be_bytes(body[4..8].try_into().ok()?);
                if w == 0 || w > 640 || h == 0 || h > 480 { return None; }
                dimensions = Some((w as u16, h as u16));
            }
            b"PLTE" if body.len() == 48 => {
                let mut p = [(0,0,0); 16];
                for (c, rgb) in p.iter_mut().zip(body.chunks_exact(3)) { *c = (rgb[0],rgb[1],rgb[2]); }
                palette = Some(p);
            }
            b"IDAT" => data.extend_from_slice(body),
            b"IEND" if body.is_empty() => { ended = true; break; }
            _ => return None,
        }
        pos = end;
    }
    if !ended { return None; }
    let (width, height) = dimensions?;
    let stride = usize::from(width).div_ceil(2);
    let size = (stride + 1) * usize::from(height);
    let mut raw = vec![0; size];
    let n = miniz_oxide::inflate::decompress_slice_iter_to_slice(&mut raw, core::iter::once(data.as_slice()), true, false).ok()?;
    if n != size || raw.chunks_exact(stride + 1).any(|r| r[0] != 0) { return None; }
    let mut pixels = Vec::with_capacity(stride * usize::from(height));
    for row in raw.chunks_exact(stride + 1) { pixels.extend_from_slice(&row[1..]); }
    Some(Image { width, height, palette: palette?, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn png_round_trip_and_crc() {
        let mut planes = vec![0; 4 * 80 * 480];
        for (i, b) in planes.iter_mut().enumerate() { *b = (i.wrapping_mul(37) >> 3) as u8; }
        let colors = [(1,2,3); 16];
        let mut png = screenshot(&planes, Rect::new(3, 7, 127, 53), colors).unwrap();
        let image = decode(&png).unwrap();
        assert_eq!((image.width, image.height, image.palette), (127, 53, colors));
        assert_eq!(image.pixels.len(), 64 * 53);
        png[40] ^= 1;
        assert!(decode(&png).is_none());
    }
    #[test]
    fn deflate_matches_zlib() {
        let input: Vec<u8> = (0..150000).map(|i| ((i * 17) ^ (i >> 6)) as u8).collect();
        let compressed = deflate(&input);
        let mut decoded = vec![0; input.len()];
        let n = miniz_oxide::inflate::decompress_slice_iter_to_slice(&mut decoded, core::iter::once(compressed.as_slice()), true, false).unwrap();
        assert_eq!(n, input.len());
        assert_eq!(decoded, input);
    }
}
