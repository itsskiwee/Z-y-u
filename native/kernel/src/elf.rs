//! Validation for native ELF64 executables and restricted static PIEs.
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
    pub pie: bool,
    relocations: &'a [u8],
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
    /// Accept page-aligned, non-overlapping PT_LOAD segments and relative-only PIEs.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.get(..7)? != b"\x7fELF\x02\x01\x01"
            || !matches!(u16_at(bytes, 16)?, 2 | 3)
            || u16_at(bytes, 18)? != 62
            || u32_at(bytes, 20)? != 1
            || u16_at(bytes, 52)? != 64
            || u16_at(bytes, 54)? != 56
        {
            return None;
        }
        let entry = u64_at(bytes, 24)?;
        let pie = u16_at(bytes, 16)? == 3;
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
            pie,
            relocations: &[],
        };
        let mut entry_valid = false;
        let mut dynamic = None;
        for i in 0..phnum {
            let p = phoff.checked_add(i.checked_mul(56)?)?;
            let kind = u32_at(bytes, p)?;
            if kind == 3 {
                return None;
            } // No interpreter.
            if kind == 2 {
                if !pie || dynamic.is_some() {
                    return None;
                }
                let offset = usize::try_from(u64_at(bytes, p + 8)?).ok()?;
                let address = u64_at(bytes, p + 16)?;
                let size = usize::try_from(u64_at(bytes, p + 32)?).ok()?;
                if size == 0 || size > 4096 || size % 16 != 0 {
                    return None;
                }
                dynamic = Some((offset, address, size));
                continue;
            }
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
        if pie {
            let (offset, address, size) = dynamic?;
            if image.file_offset(address, size)? != offset {
                return None;
            }
            let entries = bytes.get(offset..offset.checked_add(size)?)?;
            let (mut rela, mut relasz, mut relaent) = (None, None, None);
            let mut terminated = false;
            for entry in entries.chunks_exact(16) {
                let tag = u64_at(entry, 0)?;
                let value = u64_at(entry, 8)?;
                match tag {
                    0 => {
                        terminated = true;
                        break;
                    }
                    7 => {
                        if rela.replace(value).is_some() {
                            return None;
                        }
                    }
                    8 => {
                        if relasz.replace(value).is_some() {
                            return None;
                        }
                    }
                    9 => {
                        if relaent.replace(value).is_some() {
                            return None;
                        }
                    }
                    // Metadata emitted by the static linker. No external linking is performed.
                    4 | 5 | 6 | 10 | 11 | 21 | 30 | 0x6fff_fef5 | 0x6fff_fff9 | 0x6fff_fffb => {}
                    _ => return None,
                }
            }
            if !terminated {
                return None;
            }
            match (rela, relasz, relaent) {
                (None, None, None) => {}
                (Some(address), Some(size), Some(24)) if size % 24 == 0 && size <= 8192 * 24 => {
                    let size = usize::try_from(size).ok()?;
                    let offset = image.file_offset(address, size)?;
                    let relocations = bytes.get(offset..offset.checked_add(size)?)?;
                    let mut previous = None;
                    for relocation in relocations.chunks_exact(24) {
                        let target = u64_at(relocation, 0)?;
                        let info = u64_at(relocation, 8)?;
                        let addend = u64_at(relocation, 16)?;
                        if info != 8
                            || target % 8 != 0
                            || previous.is_some_and(|p| target <= p)
                            || !(USER_BASE..IMAGE_LIMIT).contains(&addend)
                            || !image.segments[..image.count].iter().any(|s| {
                                !s.executable
                                    && target >= s.address
                                    && target
                                        .checked_add(8)
                                        .is_some_and(|end| end <= s.address + s.memory_bytes)
                            })
                        {
                            return None;
                        }
                        previous = Some(target);
                    }
                    image.relocations = relocations;
                }
                _ => return None,
            }
        } else if dynamic.is_some() {
            return None;
        }
        Some(image)
    }

    fn file_offset(&self, address: u64, size: usize) -> Option<usize> {
        for s in &self.segments[..self.count] {
            let offset = address.checked_sub(s.address);
            if let Some(offset) = offset {
                if offset.checked_add(size as u64)? <= s.file_bytes as u64 {
                    return s.offset.checked_add(usize::try_from(offset).ok()?);
                }
            }
        }
        None
    }

    /// Maximum page-aligned slide within the reserved image window.
    pub fn slide_limit(&self) -> u64 {
        let end = self.segments[..self.count]
            .iter()
            .map(|s| (s.address + s.memory_bytes + PAGE - 1) & !(PAGE - 1))
            .max()
            .unwrap_or(IMAGE_LIMIT);
        IMAGE_LIMIT - end
    }

    /// Apply validated relative relocations to a private page before mapping it.
    pub fn relocate_page(&self, address: u64, slide: u64, page: &mut [u8]) {
        for relocation in self.relocations.chunks_exact(24) {
            let target = u64_at(relocation, 0).unwrap();
            if let Some(offset) = target.checked_sub(address).filter(|&n| n < PAGE) {
                let offset = offset as usize;
                let value = u64_at(relocation, 16).unwrap() + slide;
                page[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
            }
        }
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

    fn pie_fixture() -> [u8; 512] {
        let mut b = fixture();
        b[16..18].copy_from_slice(&3u16.to_le_bytes());
        b[56..58].copy_from_slice(&3u16.to_le_bytes());
        // A writable segment holding the dynamic table and one relocation.
        b[120..124].copy_from_slice(&1u32.to_le_bytes());
        b[124..128].copy_from_slice(&6u32.to_le_bytes());
        b[128..136].copy_from_slice(&256u64.to_le_bytes());
        b[136..144].copy_from_slice(&(USER_BASE + PAGE).to_le_bytes());
        b[152..160].copy_from_slice(&104u64.to_le_bytes());
        b[160..168].copy_from_slice(&PAGE.to_le_bytes());
        b[176..180].copy_from_slice(&2u32.to_le_bytes());
        b[184..192].copy_from_slice(&256u64.to_le_bytes());
        b[192..200].copy_from_slice(&(USER_BASE + PAGE).to_le_bytes());
        b[208..216].copy_from_slice(&64u64.to_le_bytes());
        for (i, (tag, value)) in [(7u64, USER_BASE + PAGE + 64), (8, 24), (9, 24), (0, 0)]
            .into_iter()
            .enumerate()
        {
            let at = 256 + i * 16;
            b[at..at + 8].copy_from_slice(&tag.to_le_bytes());
            b[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
        }
        b[320..328].copy_from_slice(&(USER_BASE + PAGE + 96).to_le_bytes());
        b[328..336].copy_from_slice(&8u64.to_le_bytes());
        b[336..344].copy_from_slice(&(USER_BASE + 8).to_le_bytes());
        b
    }

    #[test]
    fn validates_and_applies_only_relative_non_executable_relocations() {
        let good = pie_fixture();
        let image = Image::parse(&good).unwrap();
        assert!(image.pie);
        let mut page = [0u8; PAGE as usize];
        image.relocate_page(USER_BASE + PAGE, PAGE, &mut page);
        assert_eq!(u64_at(&page, 96), Some(USER_BASE + PAGE + 8));
        for (offset, value) in [(256, 1u64), (320, USER_BASE), (328, 9), (336, u64::MAX)] {
            let mut bad = good;
            bad[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
            assert!(Image::parse(&bad).is_none());
        }
        let mut bad = good;
        bad[304..312].copy_from_slice(&1u64.to_le_bytes()); // Missing terminator.
        assert!(Image::parse(&bad).is_none());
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
