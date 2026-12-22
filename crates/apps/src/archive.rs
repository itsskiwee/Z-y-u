//! Bounded ZIP creation and extraction for the writable volume.
use crate::file_store::Name;

const MAX_FILES: usize = 12;
const LENGTH: [usize; 29] = [3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258];
const DIST: [usize; 30] = [1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577];

fn crc32(input: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in input {
        crc ^= u32::from(b);
        for _ in 0..8 { crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1)); }
    }
    !crc
}
fn u16_at(b: &[u8], p: usize) -> Option<u16> { Some(u16::from_le_bytes(b.get(p..p.checked_add(2)?)?.try_into().ok()?)) }
fn u32_at(b: &[u8], p: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(p..p.checked_add(4)?)?.try_into().ok()?)) }
fn put16(b: &mut [u8], p: usize, n: usize) { b[p..p+2].copy_from_slice(&(n as u16).to_le_bytes()); }
fn put32(b: &mut [u8], p: usize, n: u32) { b[p..p+4].copy_from_slice(&n.to_le_bytes()); }

struct Bits<'a> { out: &'a mut [u8], pos: usize, word: u32, count: u8 }
impl Bits<'_> {
    fn put(&mut self, value: u32, n: u8) -> Option<()> {
        self.word |= value << self.count; self.count += n;
        while self.count >= 8 {
            *self.out.get_mut(self.pos)? = self.word as u8;
            self.pos += 1; self.word >>= 8; self.count -= 8;
        }
        Some(())
    }
    fn code(&mut self, code: u32, bits: u8) -> Option<()> { self.put(code.reverse_bits() >> (32 - bits), bits) }
    fn symbol(&mut self, s: u32) -> Option<()> {
        match s {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xc0 + s - 280, 8),
        }
    }
}
// A small fixed-Huffman encoder with bounded match search.
fn deflate(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut bits = Bits { out, pos: 0, word: 0, count: 0 };
    bits.put(3, 3)?;
    let mut p = 0;
    while p < input.len() {
        let (mut best, mut distance) = (0, 0);
        if p + 2 < input.len() {
            let mut matches = 0;
            for q in (p.saturating_sub(1024)..p).rev() {
                if input[q..q+3] != input[p..p+3] { continue; }
                let limit = (input.len() - p).min(258);
                let mut n = 3;
                while n < limit && input[q+n] == input[p+n] { n += 1; }
                if n > best { best = n; distance = p - q; }
                matches += 1;
                if best == limit || matches == 64 { break; }
            }
        }
        if best >= 3 {
            let l = LENGTH.iter().rposition(|&n| n <= best)?;
            bits.symbol(257 + l as u32)?;
            bits.put((best - LENGTH[l]) as u32, if l < 8 || l == 28 { 0 } else { (l / 4 - 1) as u8 })?;
            let d = DIST.iter().rposition(|&n| n <= distance)?;
            bits.code(d as u32, 5)?;
            bits.put((distance - DIST[d]) as u32, if d < 4 { 0 } else { (d / 2 - 1) as u8 })?;
            p += best;
        } else { bits.symbol(u32::from(input[p]))?; p += 1; }
    }
    bits.symbol(256)?;
    if bits.count != 0 { *bits.out.get_mut(bits.pos)? = bits.word as u8; bits.pos += 1; }
    Some(bits.pos)
}

#[derive(Clone, Copy)]
struct Record { name: Name, crc: u32, size: usize, packed: usize, offset: usize, method: usize }
impl Record {
    const EMPTY: Self = Self { name: Name::EMPTY, crc: 0, size: 0, packed: 0, offset: 0, method: 0 };
}
pub struct Writer<'a> { out: &'a mut [u8], records: [Record; MAX_FILES], count: usize, pos: usize }
impl<'a> Writer<'a> {
    pub fn new(out: &'a mut [u8]) -> Self { Self { out, records: [Record::EMPTY; MAX_FILES], count: 0, pos: 0 } }
    pub fn add(&mut self, name: Name, input: &[u8]) -> Option<()> {
        if self.count == MAX_FILES || name.empty() || name.bytes().contains(&b'/') || input.len() > 4096 { return None; }
        if self.records[..self.count].iter().any(|r| r.name.bytes().eq_ignore_ascii_case(name.bytes())) { return None; }
        let central = 22 + 46 + name.bytes().len() + self.records[..self.count].iter().map(|r| 46 + r.name.bytes().len()).sum::<usize>();
        let start = self.pos.checked_add(30 + name.bytes().len())?;
        let end = self.out.len().checked_sub(central)?;
        if start > end { return None; }
        let compressed = deflate(input, &mut self.out[start..end]).filter(|&n| n < input.len());
        let (method, packed) = if let Some(n) = compressed { (8, n) } else {
            if input.len() > end - start { return None; }
            self.out[start..start+input.len()].copy_from_slice(input); (0, input.len())
        };
        let r = Record { name, crc: crc32(input), size: input.len(), packed, offset: self.pos, method };
        let h = &mut self.out[self.pos..start]; h.fill(0);
        put32(h, 0, 0x04034b50); put16(h, 4, 20); put16(h, 8, method);
        put32(h, 14, r.crc); put32(h, 18, packed as u32); put32(h, 22, input.len() as u32);
        put16(h, 26, name.bytes().len()); h[30..].copy_from_slice(name.bytes());
        self.records[self.count] = r; self.count += 1; self.pos = start + packed;
        Some(())
    }
    pub fn finish(mut self) -> Option<usize> {
        if self.count == 0 { return None; }
        let start = self.pos;
        for r in &self.records[..self.count] {
            let name = r.name.bytes(); let h = self.out.get_mut(self.pos..self.pos+46+name.len())?;
            h.fill(0); put32(h, 0, 0x02014b50); put16(h, 4, 20); put16(h, 6, 20); put16(h, 10, r.method);
            put32(h, 16, r.crc); put32(h, 20, r.packed as u32); put32(h, 24, r.size as u32);
            put16(h, 28, name.len()); put32(h, 42, r.offset as u32); h[46..].copy_from_slice(name);
            self.pos += h.len();
        }
        let h = self.out.get_mut(self.pos..self.pos+22)?; h.fill(0);
        put32(h, 0, 0x06054b50); put16(h, 8, self.count); put16(h, 10, self.count);
        put32(h, 12, (self.pos-start) as u32); put32(h, 16, start as u32);
        Some(self.pos + 22)
    }
}

pub struct Entry<'a> { pub name: &'a [u8], pub size: usize, method: u16, crc: u32, packed: &'a [u8] }
impl Entry<'_> {
    pub fn extract(&self, out: &mut [u8]) -> Option<usize> {
        if self.size > out.len() { return None; }
        let n = match self.method {
            0 if self.packed.len() == self.size => { out[..self.size].copy_from_slice(self.packed); self.size }
            8 => miniz_oxide::inflate::decompress_slice_iter_to_slice(&mut out[..self.size], core::iter::once(self.packed), false, true).ok()?,
            _ => return None,
        };
        (n == self.size && crc32(&out[..n]) == self.crc).then_some(n)
    }
}
fn directory(bytes: &[u8]) -> Option<(usize, usize, usize)> {
    if bytes.len() < 22 { return None; }
    let p = (0..=bytes.len()-22).rev().find(|&i|
        bytes.get(i..i+4) == Some(b"PK\x05\x06") && u16_at(bytes, i+20).is_some_and(|n| i+22+usize::from(n) == bytes.len()))?;
    if u16_at(bytes, p+4)? != 0 || u16_at(bytes, p+6)? != 0 { return None; }
    let count = usize::from(u16_at(bytes, p+10)?);
    if count != usize::from(u16_at(bytes, p+8)?) { return None; }
    let start = u32_at(bytes, p+16)? as usize; let size = u32_at(bytes, p+12)? as usize;
    (start.checked_add(size)? == p && count <= size / 46).then_some((start, p, count))
}
pub fn count(bytes: &[u8]) -> Option<usize> { Some(directory(bytes)?.2) }
pub fn entry(bytes: &[u8], index: usize) -> Option<Entry<'_>> {
    let (mut p, end, count) = directory(bytes)?;
    if index >= count { return None; }
    for i in 0..=index {
        if bytes.get(p..p+4)? != b"PK\x01\x02" { return None; }
        let name_len = usize::from(u16_at(bytes, p+28)?);
        let extra = usize::from(u16_at(bytes, p+30)?); let comment = usize::from(u16_at(bytes, p+32)?);
        let next = p.checked_add(46 + name_len + extra + comment)?;
        if next > end { return None; }
        if i == index {
            let flags = u16_at(bytes, p+8)?;
            if flags & !0x080e != 0 || u16_at(bytes, p+34)? != 0 { return None; }
            let name = bytes.get(p+46..p+46+name_len)?;
            Name::from_path(name)?;
            let method = u16_at(bytes, p+10)?; let crc = u32_at(bytes, p+16)?;
            let packed = u32_at(bytes, p+20)? as usize; let size = u32_at(bytes, p+24)? as usize;
            let local = u32_at(bytes, p+42)? as usize;
            if bytes.get(local..local.checked_add(4)?)? != b"PK\x03\x04" || u16_at(bytes, local.checked_add(6)?)? != flags
                || u16_at(bytes, local.checked_add(8)?)? != method { return None; }
            let ln = usize::from(u16_at(bytes, local.checked_add(26)?)?); let le = usize::from(u16_at(bytes, local.checked_add(28)?)?);
            let local_name = local.checked_add(30)?;
            if bytes.get(local_name..local_name.checked_add(ln)?)? != name { return None; }
            let start = local.checked_add(30 + ln + le)?; let stop = start.checked_add(packed)?;
            if stop > p { return None; }
            return Some(Entry { name, size, method, crc, packed: bytes.get(start..stop)? });
        }
        p = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zip_round_trip_and_reject_corruption() {
        let input = [b'a'; 1000]; let mut zip = [0; 4096];
        let mut writer = Writer::new(&mut zip);
        writer.add(Name::new(b"a.txt").unwrap(), &input).unwrap();
        writer.add(Name::new(b"b.txt").unwrap(), b"hello").unwrap();
        let n = writer.finish().unwrap();
        assert_eq!(count(&zip[..n]), Some(2));
        let mut output = [0; 4096]; let e = entry(&zip[..n], 0).unwrap();
        assert_eq!(e.extract(&mut output), Some(1000)); assert_eq!(&output[..1000], &input);
        zip[35] ^= 0xff;
        assert!(entry(&zip[..n], 0).unwrap().extract(&mut output).is_none());
        assert!(Name::from_path(b"../escape").is_none());
    }

    #[test]
    fn mutated_zip_records_are_bounded() {
        let mut zip = [0; 512];
        let mut writer = Writer::new(&mut zip);
        writer.add(Name::new(b"test.txt").unwrap(), b"test data").unwrap();
        let length = writer.finish().unwrap();
        let mut random = 0x8432_171bu32;
        let mut output = [0; 4096];
        for _ in 0..10_000 {
            let mut bytes = zip;
            for _ in 0..4 {
                random ^= random << 13; random ^= random >> 17; random ^= random << 5;
                bytes[random as usize % length] ^= (random >> 16) as u8;
            }
            if let Some(entry) = entry(&bytes[..length], 0) { let _ = entry.extract(&mut output); }
        }
    }
}
