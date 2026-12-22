//! Bounded views of FAT32 volumes on bare, MBR and GPT disks.
use hardroxide_fat::{BLOCK_SIZE, BlockDevice};

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    Io(E),
    Invalid,
    Range,
}

pub struct Partition<D> {
    disk: D,
    start: u64,
    blocks: u64,
}

fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], p: usize) -> u64 {
    u64::from_le_bytes(b[p..p + 8].try_into().unwrap())
}

pub fn crc32(mut crc: u32, bytes: &[u8]) -> u32 {
    crc = !crc;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

impl<D: BlockDevice> Partition<D> {
    /// Validate FAT32 geometry against the partition before handing it to the driver.
    pub fn validate_fat32(&mut self) -> Result<(), Error<D::Error>> {
        let mut boot = [0; BLOCK_SIZE];
        self.read_blocks(0, &mut boot)?;
        let u16_at = |at: usize| u16::from_le_bytes(boot[at..at + 2].try_into().unwrap());
        let spc = u64::from(boot[13]);
        let reserved = u64::from(u16_at(14));
        let fats = u64::from(boot[16]);
        let total = u64::from(u32_at(&boot, 32));
        let fat_size = u64::from(u32_at(&boot, 36));
        let root = u64::from(u32_at(&boot, 44));
        let fsinfo = u64::from(u16_at(48));
        if boot[510..] != [0x55, 0xaa] || u16_at(11) != 512
            || spc == 0 || !spc.is_power_of_two() || spc > 128
            || reserved == 0 || !(1..=2).contains(&fats) || fat_size == 0
            || u16_at(17) != 0 || u16_at(19) != 0 || u16_at(22) != 0
            || total == 0 || total > self.blocks
            || (fsinfo != 0 && fsinfo != 0xffff && fsinfo >= reserved)
        { return Err(Error::Invalid); }
        // Values originated in at most 32-bit fields and are computed in u64.
        let data_start = reserved + fats * fat_size;
        let clusters = total.checked_sub(data_start).ok_or(Error::Invalid)? / spc;
        if !(65_525..0x0fff_ffee).contains(&clusters)
            || !(2..clusters + 2).contains(&root)
            || fat_size * (BLOCK_SIZE as u64 / 4) < clusters + 2
        { return Err(Error::Invalid); }
        Ok(())
    }

    pub fn discover(mut disk: D) -> Result<Self, Error<D::Error>> {
        let mut sector = [0; BLOCK_SIZE];
        disk.read_blocks(0, &mut sector).map_err(Error::Io)?;
        if sector[510..] != [0x55, 0xaa] {
            return Err(Error::Invalid);
        }
        let capacity = disk.block_count();
        if sector[11..13] == 512u16.to_le_bytes() && sector[16] != 0 {
            return Ok(Self {
                disk,
                start: 0,
                blocks: capacity,
            });
        }
        let protective = (446..510).step_by(16).any(|p| sector[p + 4] == 0xee);
        let (start, blocks) = if protective {
            Self::gpt(&mut disk, capacity)?
        } else {
            (446..510)
                .step_by(16)
                .find_map(|p| {
                    if !matches!(sector[p + 4], 0x0b | 0x0c | 0xef) {
                        return None;
                    }
                    let start = u64::from(u32_at(&sector, p + 8));
                    let size = u64::from(u32_at(&sector, p + 12));
                    (start > 0 && size > 0 && start.checked_add(size)? <= capacity)
                        .then_some((start, size))
                })
                .ok_or(Error::Invalid)?
        };
        Ok(Self {
            disk,
            start,
            blocks,
        })
    }

    fn gpt(disk: &mut D, capacity: u64) -> Result<(u64, u64), Error<D::Error>> {
        let mut header = [0; BLOCK_SIZE];
        disk.read_blocks(1, &mut header).map_err(Error::Io)?;
        let size = u32_at(&header, 12) as usize;
        if &header[..8] != b"EFI PART"
            || !(92..=BLOCK_SIZE).contains(&size)
            || u32_at(&header, 8) != 0x0001_0000
            || u64_at(&header, 24) != 1
        {
            return Err(Error::Invalid);
        }
        let expected = u32_at(&header, 16);
        header[16..20].fill(0);
        if crc32(0, &header[..size]) != expected {
            return Err(Error::Invalid);
        }
        let first = u64_at(&header, 40);
        let last = u64_at(&header, 48);
        let table = u64_at(&header, 72);
        let count = u32_at(&header, 80);
        let stride = u32_at(&header, 84) as usize;
        let table_crc = u32_at(&header, 88);
        if first < 2
            || first > last
            || last >= capacity
            || table < 2
            || count == 0
            || count > 4096
            || !matches!(stride, 128 | 256 | 512)
        {
            return Err(Error::Invalid);
        }
        let bytes = (count as usize).checked_mul(stride).ok_or(Error::Invalid)?;
        let sectors = bytes.div_ceil(BLOCK_SIZE);
        if table
            .checked_add(sectors as u64)
            .is_none_or(|end| end > first)
        {
            return Err(Error::Invalid);
        }
        // GPT GUIDs use the mixed-endian on-disk representation.
        const ESP: [u8; 16] = [
            0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e,
            0xc9, 0x3b,
        ];
        const BASIC: [u8; 16] = [
            0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26,
            0x99, 0xc7,
        ];
        let mut sector = [0; BLOCK_SIZE];
        let mut crc = 0;
        let mut found = None;
        for i in 0..sectors {
            disk.read_blocks(table + i as u64, &mut sector)
                .map_err(Error::Io)?;
            let used = (bytes - i * BLOCK_SIZE).min(BLOCK_SIZE);
            crc = crc32(crc, &sector[..used]);
            for entry in sector[..used].chunks_exact(stride) {
                if found.is_some() || (entry[..16] != ESP && entry[..16] != BASIC) {
                    continue;
                }
                let start = u64_at(entry, 32);
                let end = u64_at(entry, 40);
                if start < first || end > last || start > end {
                    return Err(Error::Invalid);
                }
                found = Some((start, end - start + 1));
            }
        }
        if crc != table_crc {
            return Err(Error::Invalid);
        }
        found.ok_or(Error::Invalid)
    }

    fn translate(&self, lba: u64, len: usize) -> Result<u64, Error<D::Error>> {
        if len % BLOCK_SIZE != 0
            || lba
                .checked_add((len / BLOCK_SIZE) as u64)
                .is_none_or(|end| end > self.blocks)
        {
            return Err(Error::Range);
        }
        self.start.checked_add(lba).ok_or(Error::Range)
    }
}

impl<D: BlockDevice> BlockDevice for Partition<D> {
    type Error = Error<D::Error>;
    fn block_count(&self) -> u64 {
        self.blocks
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Self::Error> {
        let at = self.translate(lba, buf.len())?;
        self.disk.read_blocks(at, buf).map_err(Error::Io)
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), Self::Error> {
        let at = self.translate(lba, buf.len())?;
        self.disk.write_blocks(at, buf).map_err(Error::Io)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.disk.flush().map_err(Error::Io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hardroxide_fat::BlockDevice;
    use std::vec;

    struct Disk(std::vec::Vec<u8>);
    impl BlockDevice for Disk {
        type Error = ();
        fn block_count(&self) -> u64 {
            (self.0.len() / BLOCK_SIZE) as u64
        }
        fn read_blocks(&mut self, lba: u64, b: &mut [u8]) -> Result<(), ()> {
            let at = (lba as usize).checked_mul(BLOCK_SIZE).ok_or(())?;
            b.copy_from_slice(
                self.0
                    .get(at..at.checked_add(b.len()).ok_or(())?)
                    .ok_or(())?,
            );
            Ok(())
        }
        fn write_blocks(&mut self, lba: u64, b: &[u8]) -> Result<(), ()> {
            let at = (lba as usize).checked_mul(BLOCK_SIZE).ok_or(())?;
            self.0
                .get_mut(at..at.checked_add(b.len()).ok_or(())?)
                .ok_or(())?
                .copy_from_slice(b);
            Ok(())
        }
    }

    struct SparseDisk { boot: [u8; BLOCK_SIZE] }
    impl BlockDevice for SparseDisk {
        type Error = ();
        fn block_count(&self) -> u64 { 70_000 }
        fn read_blocks(&mut self, lba: u64, bytes: &mut [u8]) -> Result<(), ()> {
            if bytes.len() % BLOCK_SIZE != 0 || lba.checked_add((bytes.len() / BLOCK_SIZE) as u64)
                .is_none_or(|end| end > self.block_count()) { return Err(()); }
            bytes.fill(0);
            if lba == 0 && bytes.len() >= BLOCK_SIZE { bytes[..BLOCK_SIZE].copy_from_slice(&self.boot); }
            Ok(())
        }
        fn write_blocks(&mut self, _: u64, _: &[u8]) -> Result<(), ()> { Err(()) }
    }
    fn fat32_boot() -> [u8; BLOCK_SIZE] {
        let mut boot = [0; BLOCK_SIZE];
        boot[11..13].copy_from_slice(&512u16.to_le_bytes());
        boot[13] = 1;
        boot[14..16].copy_from_slice(&32u16.to_le_bytes());
        boot[16] = 2;
        boot[32..36].copy_from_slice(&70_000u32.to_le_bytes());
        boot[36..40].copy_from_slice(&550u32.to_le_bytes());
        boot[44..48].copy_from_slice(&2u32.to_le_bytes());
        boot[48..50].copy_from_slice(&1u16.to_le_bytes());
        boot[510..].copy_from_slice(&[0x55, 0xaa]);
        boot
    }

    #[test]
    fn fat_geometry_is_bounded_before_mount() {
        let good = fat32_boot();
        let mut partition = Partition::discover(SparseDisk { boot: good }).unwrap();
        assert!(partition.validate_fat32().is_ok());
        assert!(hardroxide_fat::Volume::mount(partition).is_ok());
        for (offset, value) in [(13, 0), (16, 255), (36, 1), (44, 1), (48, 32)] {
            let mut boot = good;
            boot[offset] = value;
            let valid = Partition::discover(SparseDisk { boot }).is_ok_and(|mut p| p.validate_fat32().is_ok());
            assert!(!valid, "accepted corrupt field at {offset}");
        }
        let mut boot = good;
        boot[32..36].copy_from_slice(&70_001u32.to_le_bytes());
        let mut partition = Partition::discover(SparseDisk { boot }).unwrap();
        assert!(partition.validate_fat32().is_err());
    }

    #[test]
    fn mutated_fat_boot_sectors_do_not_panic() {
        let mut random = 0x7654_3210u32;
        for _ in 0..10_000 {
            let mut boot = fat32_boot();
            for _ in 0..4 {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                let offset = (random as usize) % BLOCK_SIZE;
                boot[offset] ^= (random >> 16) as u8;
            }
            if let Ok(mut partition) = Partition::discover(SparseDisk { boot }) {
                if partition.validate_fat32().is_ok() {
                    let _ = hardroxide_fat::Volume::mount(partition);
                }
            }
        }
    }

    #[test]
    fn mbr_bounds_and_translation() {
        let mut disk = Disk(vec![0; 64 * BLOCK_SIZE]);
        disk.0[510..512].copy_from_slice(&[0x55, 0xaa]);
        disk.0[450] = 0x0c;
        disk.0[454..458].copy_from_slice(&8u32.to_le_bytes());
        disk.0[458..462].copy_from_slice(&16u32.to_le_bytes());
        let mut p = Partition::discover(disk).unwrap();
        assert_eq!(p.block_count(), 16);
        p.write_blocks(15, &[42; BLOCK_SIZE]).unwrap();
        assert!(p.write_blocks(16, &[1; BLOCK_SIZE]).is_err());
        assert!(p.read_blocks(0, &mut [0; 1]).is_err());
        assert_eq!(p.disk.0[23 * BLOCK_SIZE], 42);
    }

    #[test]
    fn gpt_crc_and_bounds() {
        let mut disk = Disk(vec![0; 128 * BLOCK_SIZE]);
        let b = &mut disk.0;
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        b[450] = 0xee;
        let table = 2 * BLOCK_SIZE;
        b[table..table + 4].copy_from_slice(&[0x28, 0x73, 0x2a, 0xc1]);
        b[table + 4..table + 16].copy_from_slice(&[
            0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
        ]);
        b[table + 32..table + 40].copy_from_slice(&8u64.to_le_bytes());
        b[table + 40..table + 48].copy_from_slice(&100u64.to_le_bytes());
        let table_crc = crc32(0, &b[table..table + BLOCK_SIZE]);
        let h = &mut b[BLOCK_SIZE..2 * BLOCK_SIZE];
        h[..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x10000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&1u64.to_le_bytes());
        h[40..48].copy_from_slice(&3u64.to_le_bytes());
        h[48..56].copy_from_slice(&120u64.to_le_bytes());
        h[72..80].copy_from_slice(&2u64.to_le_bytes());
        h[80..84].copy_from_slice(&4u32.to_le_bytes());
        h[84..88].copy_from_slice(&128u32.to_le_bytes());
        h[88..92].copy_from_slice(&table_crc.to_le_bytes());
        let crc = crc32(0, &h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(Partition::discover(disk).unwrap().block_count(), 93);
    }
}
