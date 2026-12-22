//! Read-only FAT32 volumes with short (8.3) names on a 512-byte sector device.
pub type Sector = [u8; 512];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error { Io, Invalid, Missing, NotDirectory, IsDirectory, TooBig }
type Result<T> = core::result::Result<T, Error>;

fn u16_at(b: &[u8], p: usize) -> u16 { u16::from_le_bytes([b[p], b[p+1]]) }
fn u32_at(b: &[u8], p: usize) -> u32 { u32::from_le_bytes([b[p], b[p+1], b[p+2], b[p+3]]) }
fn read(io: &mut impl FnMut(u32, &mut Sector) -> bool, lba: u32, b: &mut Sector) -> Result<()> {
    if io(lba, b) { Ok(()) } else { Err(Error::Io) }
}

#[derive(Clone, Copy)]
pub struct Entry {
    name: [u8; 12], len: usize, cluster: u32, pub size: u32, pub directory: bool,
}
impl Entry { pub fn name(&self) -> &[u8] { &self.name[..self.len] } }

#[derive(Clone, Copy)]
pub struct Volume { fat: u32, data: u32, spc: u32, clusters: u32, root: u32 }

impl Volume {
    /// Find a FAT32 superfloppy or a FAT32/EFI partition in the MBR.
    pub fn mount(io: &mut impl FnMut(u32, &mut Sector) -> bool) -> Result<Self> {
        let mut b = [0; 512];
        read(io, 0, &mut b)?;
        if b[510..] != [0x55, 0xaa] { return Err(Error::Invalid); }
        if let Ok(v) = Self::parse(&b, 0, u32::MAX) { return Ok(v); }
        let mbr = b;
        for p in (446..510).step_by(16) {
            if !matches!(mbr[p+4], 0x0b | 0x0c | 0xef) { continue; }
            let start = u32_at(&mbr, p+8); let size = u32_at(&mbr, p+12);
            if start == 0 || size == 0 || start.checked_add(size).is_none() { continue; }
            read(io, start, &mut b)?;
            if let Ok(v) = Self::parse(&b, start, size) { return Ok(v); }
        }
        Err(Error::Invalid)
    }
    fn parse(b: &Sector, start: u32, partition: u32) -> Result<Self> {
        let spc = u32::from(b[13]); let reserved = u32::from(u16_at(b, 14));
        let fats = u32::from(b[16]); let total = u32_at(b, 32); let fat_size = u32_at(b, 36);
        let flags = u16_at(b, 40);
        let active = if flags & 0x80 != 0 { u32::from(flags & 15) } else { 0 };
        if b[510..] != [0x55,0xaa] || u16_at(b,11) != 512 || !spc.is_power_of_two()
            || spc > 128 || reserved == 0 || !(1..=2).contains(&fats) || u16_at(b,17) != 0
            || u16_at(b,19) != 0 || u16_at(b,22) != 0 || u16_at(b,42) != 0
            || active >= fats || fat_size == 0 || total > partition
        { return Err(Error::Invalid); }
        let overhead = reserved.checked_add(fats.checked_mul(fat_size).ok_or(Error::Invalid)?)
            .ok_or(Error::Invalid)?;
        let clusters = total.checked_sub(overhead).ok_or(Error::Invalid)? / spc;
        let root = u32_at(b,44) & 0x0fff_ffff;
        if clusters < 65525 || clusters > 0x0fff_ffed || root < 2 || root > clusters + 1
            || u64::from(fat_size) * 128 < u64::from(clusters) + 2 || start.checked_add(total).is_none()
        { return Err(Error::Invalid); }
        Ok(Self { fat: start + reserved + active * fat_size, data: start + overhead, spc, clusters, root })
    }
    fn cluster_lba(&self, cluster: u32) -> Result<u32> {
        if cluster < 2 || cluster > self.clusters + 1 { return Err(Error::Invalid); }
        Ok(self.data + (cluster - 2) * self.spc)
    }
    fn next(&self, io: &mut impl FnMut(u32, &mut Sector) -> bool, cluster: u32) -> Result<Option<u32>> {
        let mut b = [0; 512];
        read(io, self.fat + cluster / 128, &mut b)?;
        let next = u32_at(&b, (cluster as usize % 128) * 4) & 0x0fff_ffff;
        if next >= 0x0fff_fff8 { return Ok(None); }
        self.cluster_lba(next)?;
        Ok(Some(next))
    }
    fn walk(&self, io: &mut impl FnMut(u32, &mut Sector) -> bool, mut cluster: u32,
            emit: &mut impl FnMut(Entry) -> bool) -> Result<()> {
        let mut b = [0; 512];
        // Bound corrupted or cyclic directory chains.
        for _ in 0..self.clusters.min(4096) {
            let lba = self.cluster_lba(cluster)?;
            for sector in 0..self.spc {
                read(io, lba + sector, &mut b)?;
                for raw in b.chunks_exact(32) {
                    if raw[0] == 0 { return Ok(()); }
                    if raw[0] == 0xe5 || raw[11] & 0x0f == 0x0f || raw[11] & 8 != 0 || raw[0] == b'.' { continue; }
                    let mut name = [0; 12]; let mut n = 0;
                    for &c in &raw[..8] { if c == b' ' { break; } name[n] = c; n += 1; }
                    if raw[8] != b' ' {
                        name[n] = b'.'; n += 1;
                        for &c in &raw[8..11] { if c == b' ' { break; } name[n] = c; n += 1; }
                    }
                    let entry = Entry { name, len: n, cluster: (((u32::from(u16_at(raw,20)) << 16)
                        | u32::from(u16_at(raw,26))) & 0x0fff_ffff), size: u32_at(raw,28), directory: raw[11] & 0x10 != 0 };
                    if !emit(entry) { return Ok(()); }
                }
            }
            match self.next(io, cluster)? { Some(next) => cluster = next, None => return Ok(()) }
        }
        Err(Error::Invalid)
    }
    fn locate(&self, io: &mut impl FnMut(u32, &mut Sector) -> bool, path: &[u8]) -> Result<Entry> {
        let mut entry = Entry { name: [0; 12], len: 0, cluster: self.root, size: 0, directory: true };
        if path.is_empty() { return Ok(entry); }
        for part in path.split(|&b| b == b'/') {
            if part.is_empty() || part.len() > 12 || !entry.directory { return Err(Error::NotDirectory); }
            let mut found = None;
            self.walk(io, entry.cluster, &mut |e| {
                if e.name().eq_ignore_ascii_case(part) { found = Some(e); false } else { true }
            })?;
            entry = found.ok_or(Error::Missing)?;
        }
        Ok(entry)
    }
    pub fn list(&self, io: &mut impl FnMut(u32, &mut Sector) -> bool, path: &[u8],
                emit: &mut impl FnMut(Entry) -> bool) -> Result<()> {
        let dir = self.locate(io, path)?;
        if !dir.directory { return Err(Error::NotDirectory); }
        self.walk(io, dir.cluster, emit)
    }
    pub fn read_file(&self, io: &mut impl FnMut(u32, &mut Sector) -> bool, path: &[u8], out: &mut [u8]) -> Result<usize> {
        let file = self.locate(io, path)?;
        if file.directory { return Err(Error::IsDirectory); }
        let size = file.size as usize;
        if size > out.len() { return Err(Error::TooBig); }
        let mut b = [0; 512]; let mut cluster = file.cluster; let mut pos = 0;
        while pos < size {
            let lba = self.cluster_lba(cluster)?;
            for sector in 0..self.spc {
                if pos == size { break; }
                read(io, lba + sector, &mut b)?;
                let n = (size - pos).min(512); out[pos..pos+n].copy_from_slice(&b[..n]); pos += n;
            }
            if pos < size { cluster = self.next(io, cluster)?.ok_or(Error::Invalid)?; }
        }
        Ok(size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(lba: u32, b: &mut Sector) -> bool {
        b.fill(0);
        match lba {
            0 => {
                b[11..13].copy_from_slice(&512u16.to_le_bytes()); b[13] = 1;
                b[14..16].copy_from_slice(&32u16.to_le_bytes()); b[16] = 1;
                b[32..36].copy_from_slice(&66069u32.to_le_bytes());
                b[36..40].copy_from_slice(&512u32.to_le_bytes()); b[44] = 2;
                b[510..].copy_from_slice(&[0x55,0xaa]);
            }
            32 => {
                for (cluster, next) in [(2,0x0fff_ffffu32),(3,0x0fff_ffff),(4,7),(7,0x0fff_ffff)] {
                    b[cluster*4..cluster*4+4].copy_from_slice(&next.to_le_bytes());
                }
            }
            544 => {
                b[..11].copy_from_slice(b"DIR        "); b[11] = 0x10; b[26] = 3;
                b[32..43].copy_from_slice(b"HELLO   TXT"); b[43] = 0x20; b[58] = 4;
                b[60..64].copy_from_slice(&600u32.to_le_bytes());
            }
            545 => {
                b[..11].copy_from_slice(b"CHILD   TXT"); b[11] = 0x20;
            }
            546 => b.fill(b'a'),
            549 => b.fill(b'b'),
            _ => return false,
        }
        true
    }

    #[test]
    fn mounts_lists_and_reads_fragmented_files() {
        let mut io = fixture;
        let volume = Volume::mount(&mut io).unwrap();
        let mut names = [[0;12]; 2]; let mut count = 0;
        volume.list(&mut io, b"", &mut |e| {
            names[count][..e.name().len()].copy_from_slice(e.name()); count += 1; true
        }).unwrap();
        assert_eq!(&names[0][..3], b"DIR"); assert_eq!(&names[1][..9], b"HELLO.TXT");
        volume.list(&mut io, b"dir", &mut |e| { assert_eq!(e.name(), b"CHILD.TXT"); true }).unwrap();
        let mut data = [0;600];
        assert_eq!(volume.read_file(&mut io, b"hello.txt", &mut data), Ok(600));
        assert!(data[..512].iter().all(|&b| b == b'a')); assert!(data[512..].iter().all(|&b| b == b'b'));
        assert_eq!(volume.read_file(&mut io, b"hello.txt", &mut [0;10]), Err(Error::TooBig));
        assert_eq!(volume.read_file(&mut io, b"dir", &mut data), Err(Error::IsDirectory));
    }

    #[test]
    fn selects_the_active_fat() {
        let mut b = [0;512]; assert!(fixture(0, &mut b));
        b[16] = 2; b[40] = 0x81; b[32..36].copy_from_slice(&66581u32.to_le_bytes());
        assert_eq!(Volume::parse(&b, 0, u32::MAX).unwrap().fat, 544);
        b[40] = 0x82;
        assert!(Volume::parse(&b, 0, u32::MAX).is_err());
    }

    #[test]
    fn mutated_boot_sectors_are_bounded() {
        let mut original = [0; 512];
        assert!(fixture(0, &mut original));
        let mut random = 0x1234_5678u32;
        for _ in 0..10_000 {
            let mut bytes = original;
            for _ in 0..4 {
                random ^= random << 13; random ^= random >> 17; random ^= random << 5;
                bytes[random as usize % 90] ^= (random >> 16) as u8;
            }
            let _ = Volume::parse(&bytes, 0, u32::MAX);
        }
    }
}
