//! Validation for static native ELF64 executables. All arithmetic is checked.
pub const USER_BASE: u64 = 0x80_0000_0000;
pub const IMAGE_LIMIT: u64 = USER_BASE + 0x10_0000;
const PAGE: u64 = 4096;

#[derive(Clone, Copy, Debug, Default)]
pub struct Segment {
    pub address: u64,
    pub offset: usize,
    pub file_bytes: usize,
    pub memory_bytes: u64,
    pub writable: bool,
    pub executable: bool,
}

pub struct Image<'a> {
    pub entry: u64,
    pub segments: [Segment; 8],
    pub count: usize,
    bytes: &'a [u8],
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        data.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

impl<'a> Image<'a> {
    /// Accept only fixed-address, non-overlapping, page-aligned PT_LOAD segments.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.get(..7)? != b"\x7fELF\x02\x01\x01"
            || u16_at(bytes, 16)? != 2
            || u16_at(bytes, 18)? != 62
            || u32_at(bytes, 20)? != 1
            || u16_at(bytes, 52)? != 64
            || u16_at(bytes, 54)? != 56
        {
            return None;
        }
        let entry = u64_at(bytes, 24)?;
        let phoff = usize::try_from(u64_at(bytes, 32)?).ok()?;
        let phnum = usize::from(u16_at(bytes, 56)?);
        if phoff < 64 || phnum == 0 || phnum > 16 {
            return None;
        }
        let mut image = Self {
            entry,
            segments: [Segment::default(); 8],
            count: 0,
            bytes,
        };
        let mut entry_valid = false;
        for i in 0..phnum {
            let p = phoff.checked_add(i.checked_mul(56)?)?;
            let kind = u32_at(bytes, p)?;
            if kind == 2 || kind == 3 {
                return None;
            } // dynamic linker and interpreter unsupported
            if kind != 1 {
                continue;
            }
            let flags = u32_at(bytes, p + 4)?;
            let offset = usize::try_from(u64_at(bytes, p + 8)?).ok()?;
            let address = u64_at(bytes, p + 16)?;
            let file_bytes = usize::try_from(u64_at(bytes, p + 32)?).ok()?;
            let memory_bytes = u64_at(bytes, p + 40)?;
            let alignment = u64_at(bytes, p + 48)?;
            if memory_bytes == 0 && file_bytes == 0 {
                continue;
            }
            let end = address.checked_add(memory_bytes)?;
            let rounded = end.checked_add(PAGE - 1)? & !(PAGE - 1);
            if image.count == image.segments.len()
                || flags & !7 != 0
                || flags & 3 == 3
                || flags & 4 == 0
                || (alignment > 1
                    && (!alignment.is_power_of_two()
                        || address % alignment != offset as u64 % alignment))
                || address < USER_BASE
                || address % PAGE != 0
                || rounded > IMAGE_LIMIT
                || file_bytes as u64 > memory_bytes
                || offset.checked_add(file_bytes)? > bytes.len()
            {
                return None;
            }
            for previous in &image.segments[..image.count] {
                let previous_end =
                    (previous.address + previous.memory_bytes + PAGE - 1) & !(PAGE - 1);
                if address < previous_end && previous.address < rounded {
                    return None;
                }
            }
            if flags & 1 != 0 && (address..end).contains(&entry) {
                entry_valid = true;
            }
            image.segments[image.count] = Segment {
                address,
                offset,
                file_bytes,
                memory_bytes,
                writable: flags & 2 != 0,
                executable: flags & 1 != 0,
            };
            image.count += 1;
        }
        if !entry_valid {
            return None;
        }
        Some(image)
    }

    pub fn contents(&self, segment: &Segment) -> &'a [u8] {
        &self.bytes[segment.offset..segment.offset + segment.file_bytes]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> [u8; 512] {
        let mut b = [0; 512];
        b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        b[16..18].copy_from_slice(&2u16.to_le_bytes());
        b[18..20].copy_from_slice(&62u16.to_le_bytes());
        b[20..24].copy_from_slice(&1u32.to_le_bytes());
        b[52..54].copy_from_slice(&64u16.to_le_bytes());
        b[24..32].copy_from_slice(&USER_BASE.to_le_bytes());
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[54..56].copy_from_slice(&56u16.to_le_bytes());
        b[56..58].copy_from_slice(&1u16.to_le_bytes());
        b[64..68].copy_from_slice(&1u32.to_le_bytes());
        b[68..72].copy_from_slice(&5u32.to_le_bytes());
        b[80..88].copy_from_slice(&USER_BASE.to_le_bytes());
        b[96..104].copy_from_slice(&16u64.to_le_bytes());
        b[104..112].copy_from_slice(&4096u64.to_le_bytes());
        b
    }
    #[test]
    fn validates_entry_and_permissions() {
        let good = fixture();
        assert_eq!(Image::parse(&good).unwrap().count, 1);
        let mut bad = good;
        bad[68] = 7;
        assert!(Image::parse(&bad).is_none());
        let mut bad = good;
        bad[24..32].copy_from_slice(&0u64.to_le_bytes());
        assert!(Image::parse(&bad).is_none());
        let mut bad = good;
        bad[64] = 3;
        assert!(Image::parse(&bad).is_none());
        let mut bad = good;
        bad[104..112].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(Image::parse(&bad).is_none());
        assert!(Image::parse(&good[..70]).is_none());
    }

    #[test]
    fn malformed_images_do_not_panic() {
        let good = fixture();
        for length in 0..=good.len() {
            if let Some(image) = Image::parse(&good[..length]) {
                for segment in &image.segments[..image.count] {
                    let _ = image.contents(segment);
                }
            }
        }
        // Deterministic mutations cover header fields and program-header arithmetic.
        let mut random = 0x1324_5678u32;
        for _ in 0..20_000 {
            let mut bytes = good;
            for _ in 0..4 {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                let index = (random as usize) % 128;
                bytes[index] ^= (random >> 16) as u8;
            }
            if let Some(image) = Image::parse(&bytes) {
                for segment in &image.segments[..image.count] {
                    let _ = image.contents(segment);
                }
            }
        }
    }
}
