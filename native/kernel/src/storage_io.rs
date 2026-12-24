//! ATA PIO on the secondary slave, reserved for an optional data disk.
//! All operations run on the single CPU with interrupts disabled.
use core::arch::asm;
use hardroxide_fat::{BlockDevice, File, OpenMode, Volume};
use zi_native_kernel::storage::Partition;

const BASE: u16 = 0x170;
const ALT: u16 = 0x376;
const HANDLES: usize = 8;

#[derive(Debug, Clone, Copy)]
pub enum Error {
    Timeout,
    Device,
    Range,
    Unsupported,
}

fn out8(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack));
    }
}
fn in8(port: u16) -> u8 {
    let value: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack));
    }
    value
}
fn in16(port: u16) -> u16 {
    let value: u16;
    unsafe {
        asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack));
    }
    value
}
fn out16(port: u16, value: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack));
    }
}
fn settle() {
    for _ in 0..4 {
        let _ = in8(ALT);
    }
}
fn wait(drq: bool) -> Result<(), Error> {
    for _ in 0..1_000_000 {
        let status = in8(BASE + 7);
        if status == 0 || status == 0xff {
            return Err(Error::Device);
        }
        if status & 0x80 != 0 {
            continue;
        }
        if status & 0x21 != 0 {
            return Err(Error::Device);
        }
        if !drq || status & 8 != 0 {
            return Ok(());
        }
    }
    Err(Error::Timeout)
}

pub struct Ata {
    blocks: u64,
}
impl Ata {
    fn identify() -> Result<Self, Error> {
        out8(BASE + 6, 0xb0);
        settle();
        for reg in 2..=5 {
            out8(BASE + reg, 0);
        }
        out8(BASE + 7, 0xec);
        settle();
        wait(true)?;
        if in8(BASE + 4) != 0 || in8(BASE + 5) != 0 {
            return Err(Error::Unsupported);
        }
        let mut words = [0u16; 256];
        for word in &mut words {
            *word = in16(BASE);
        }
        if words[49] & (1 << 9) == 0 {
            return Err(Error::Unsupported);
        }
        let blocks = (u32::from(words[60]) | (u32::from(words[61]) << 16)).min(0x0fff_ffff);
        if blocks == 0 {
            return Err(Error::Unsupported);
        }
        Ok(Self {
            blocks: u64::from(blocks),
        })
    }
    fn command(&self, lba: u64, op: u8) -> Result<(), Error> {
        if lba >= self.blocks || lba > 0x0fff_ffff {
            return Err(Error::Range);
        }
        wait(false)?;
        out8(BASE + 6, 0xf0 | ((lba >> 24) as u8 & 15));
        settle();
        out8(BASE + 2, 1);
        out8(BASE + 3, lba as u8);
        out8(BASE + 4, (lba >> 8) as u8);
        out8(BASE + 5, (lba >> 16) as u8);
        out8(BASE + 7, op);
        settle();
        wait(true)
    }
    fn range(&self, lba: u64, len: usize) -> Result<(), Error> {
        if len % 512 != 0
            || lba
                .checked_add((len / 512) as u64)
                .is_none_or(|end| end > self.blocks)
        {
            Err(Error::Range)
        } else {
            Ok(())
        }
    }
}
impl BlockDevice for Ata {
    type Error = Error;
    fn block_count(&self) -> u64 {
        self.blocks
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        self.range(lba, buf.len())?;
        for (i, sector) in buf.chunks_exact_mut(512).enumerate() {
            self.command(lba + i as u64, 0x20)?;
            for pair in sector.chunks_exact_mut(2) {
                pair.copy_from_slice(&in16(BASE).to_le_bytes());
            }
            settle();
        }
        Ok(())
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        self.range(lba, buf.len())?;
        for (i, sector) in buf.chunks_exact(512).enumerate() {
            self.command(lba + i as u64, 0x30)?;
            for pair in sector.chunks_exact(2) {
                out16(BASE, u16::from_le_bytes([pair[0], pair[1]]));
            }
            settle();
            wait(false)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        wait(false)?;
        out8(BASE + 7, 0xe7);
        settle();
        wait(false)
    }
}

pub enum Disk {
    Ata(Ata),
    Ahci(super::ahci::Ahci),
    Nvme(super::nvme::Nvme),
    #[cfg(feature = "usb-uhci")]
    Usb(super::uhci::UsbDisk),
}
impl Disk {
    fn blocks(&self) -> u64 {
        match self {
            Self::Ata(d) => d.blocks,
            Self::Ahci(d) => d.blocks(),
            Self::Nvme(d) => d.blocks(),
            #[cfg(feature = "usb-uhci")]
            Self::Usb(d) => d.blocks(),
        }
    }
}
impl BlockDevice for Disk {
    type Error = Error;
    fn block_count(&self) -> u64 {
        self.blocks()
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        match self {
            Self::Ata(d) => d.read_blocks(lba, buf),
            Self::Ahci(d) => {
                if buf.len() % 512 != 0
                    || lba
                        .checked_add((buf.len() / 512) as u64)
                        .is_none_or(|e| e > d.blocks())
                {
                    return Err(Error::Range);
                }
                for (i, sector) in buf.chunks_exact_mut(512).enumerate() {
                    d.read_sector(lba + i as u64, sector)?;
                }
                Ok(())
            }
            Self::Nvme(d) => {
                if buf.len() % 512 != 0
                    || lba
                        .checked_add((buf.len() / 512) as u64)
                        .is_none_or(|e| e > d.blocks())
                {
                    return Err(Error::Range);
                }
                for (i, sector) in buf.chunks_exact_mut(512).enumerate() {
                    d.read_sector(lba + i as u64, sector)?;
                }
                Ok(())
            }
            #[cfg(feature = "usb-uhci")]
            Self::Usb(d) => {
                if buf.len() % 512 != 0 || lba.checked_add((buf.len() / 512) as u64).is_none_or(|e| e > d.blocks()) {
                    return Err(Error::Range);
                }
                for (i, sector) in buf.chunks_exact_mut(512).enumerate() { d.read_sector(lba + i as u64, sector)?; }
                Ok(())
            }
        }
    }
    fn write_blocks(&mut self, lba: u64, buf: &[u8]) -> Result<(), Error> {
        match self {
            Self::Ata(d) => d.write_blocks(lba, buf),
            Self::Ahci(d) => {
                if buf.len() % 512 != 0
                    || lba
                        .checked_add((buf.len() / 512) as u64)
                        .is_none_or(|e| e > d.blocks())
                {
                    return Err(Error::Range);
                }
                for (i, sector) in buf.chunks_exact(512).enumerate() {
                    d.write_sector(lba + i as u64, sector)?;
                }
                Ok(())
            }
            Self::Nvme(d) => {
                if buf.len() % 512 != 0
                    || lba
                        .checked_add((buf.len() / 512) as u64)
                        .is_none_or(|e| e > d.blocks())
                {
                    return Err(Error::Range);
                }
                for (i, sector) in buf.chunks_exact(512).enumerate() {
                    d.write_sector(lba + i as u64, sector)?;
                }
                Ok(())
            }
            #[cfg(feature = "usb-uhci")]
            Self::Usb(d) => {
                if buf.len() % 512 != 0 || lba.checked_add((buf.len() / 512) as u64).is_none_or(|e| e > d.blocks()) {
                    return Err(Error::Range);
                }
                for (i, sector) in buf.chunks_exact(512).enumerate() { d.write_sector(lba + i as u64, sector)?; }
                Ok(())
            }
        }
    }
    fn flush(&mut self) -> Result<(), Error> {
        match self {
            Self::Ata(d) => d.flush(),
            Self::Ahci(d) => d.flush(),
            Self::Nvme(d) => d.flush(),
            #[cfg(feature = "usb-uhci")]
            Self::Usb(d) => d.flush(),
        }
    }
}

type Mounted = Volume<Partition<Disk>>;
static mut VOLUME: Option<Mounted> = None;
static mut PROBED: bool = false;
static mut FILES: [[Option<*mut File>; HANDLES]; 2] = [const { [const { None }; HANDLES] }; 2];
// FAT metadata is shared. A writer owns the volume until its handle closes.
static mut WRITER: Option<usize> = None;

/// Mount an existing data volume. Probing never formats or writes.
unsafe fn mount_disk(disk: Disk, name: &[u8]) -> bool {
    let Some(mut partition) = Partition::discover(disk).ok() else {
        return false;
    };
    if partition.validate_fat32().is_err() { return false; }
    let Some(volume) = Volume::mount(partition).ok() else {
        return false;
    };
    unsafe {
        (&raw mut VOLUME).write(Some(volume));
    }
    super::serial(b"ZIYOU native: FAT32 data volume mounted on ");
    super::serial(name);
    super::serial(b"\n");
    true
}

/// Probe on first use. A failed probe is cached until the next boot.
unsafe fn mount() -> bool {
    unsafe {
        if (&raw const PROBED).read() {
            return (&*(&raw const VOLUME)).is_some();
        }
        (&raw mut PROBED).write(true);
        if let Ok(disk) = Ata::identify() {
            if mount_disk(Disk::Ata(disk), b"ATA") {
                return true;
            }
        }
        if let Ok(disk) = super::ahci::Ahci::discover() {
            if mount_disk(Disk::Ahci(disk), b"AHCI") {
                return true;
            }
        }
        if let Ok(disk) = super::nvme::Nvme::discover() {
            if mount_disk(Disk::Nvme(disk), b"NVMe") {
                return true;
            }
        }
        #[cfg(feature = "usb-uhci")]
        if let Ok(disk) = super::uhci::UsbDisk::discover() {
            if mount_disk(Disk::Usb(disk), b"USB") { return true; }
        }
        false
    }
}

// The caller must hold the single-CPU, interrupts-disabled kernel gate.
unsafe fn volume() -> Option<&'static mut Mounted> {
    unsafe { (&mut *(&raw mut VOLUME)).as_mut() }
}
unsafe fn handles(process: usize) -> &'static mut [Option<*mut File>; HANDLES] {
    unsafe { &mut (*(&raw mut FILES))[process] }
}
unsafe fn file(process: usize, handle: u64) -> Option<&'static mut File> {
    let slot = usize::try_from(handle).ok()?.checked_sub(1)?;
    unsafe { Some(&mut *handles(process).get(slot)?.as_ref().copied()?) }
}
unsafe fn any_open() -> bool {
    unsafe { (*(&raw const FILES)).iter().flatten().any(Option::is_some) }
}
fn path(bytes: &[u8]) -> Option<&str> {
    let p = core::str::from_utf8(bytes).ok()?;
    if p.is_empty()
        || p.len() > 255
        || p.contains('\\')
        || p.contains('\0')
        || p.trim_start_matches('/')
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == "..")
    {
        None
    } else {
        Some(p)
    }
}

pub unsafe fn open(process: usize, bytes: &[u8], mode: u64) -> Option<u64> {
    let path = path(bytes)?;
    let writing = mode != 0;
    unsafe {
        if !mount() {
            return None;
        }
        if (&raw const WRITER).read().is_some() || writing && any_open() {
            return None;
        }
    }
    let mode = match mode {
        0 => OpenMode::Read,
        1 => OpenMode::ReadWrite,
        2 => OpenMode::Write,
        3 => OpenMode::Append,
        4 => {
            // The kernel serializes filesystem calls on the active CPU.
            // Refuse every result except a confirmed missing destination.
            unsafe {
                if !matches!(volume()?.stat(path), Err(hardroxide_fat::Error::NotFound)) {
                    return None;
                }
            }
            OpenMode::Write
        }
        _ => return None,
    };
    unsafe {
        let slots = handles(process);
        let slot = slots.iter().position(Option::is_none)?;
        let ptr = super::allocate_slab::<File>()?;
        let Some(opened) = volume().and_then(|v| v.open(path, mode).ok()) else {
            super::release_slab(ptr);
            return None;
        };
        ptr.write(opened);
        slots[slot] = Some(ptr);
        if writing {
            (&raw mut WRITER).write(Some(process));
        }
        Some(slot as u64 + 1)
    }
}
pub unsafe fn read(process: usize, handle: u64, buf: &mut [u8]) -> Option<u64> {
    unsafe {
        file(process, handle)?
            .read(volume()?, buf)
            .ok()
            .map(|n| n as u64)
    }
}
/// Read a page without changing the file descriptor's current offset.
pub unsafe fn read_at(process: usize, handle: u64, offset: u32, buf: &mut [u8]) -> Option<usize> {
    unsafe {
        let file = file(process, handle)?;
        let volume = volume()?;
        let original = file.pos();
        file.seek(volume, offset).ok()?;
        let result = file.read(volume, buf).ok();
        file.seek(volume, original).ok()?;
        result
    }
}
pub unsafe fn write(process: usize, handle: u64, buf: &[u8]) -> Option<u64> {
    unsafe {
        file(process, handle)?
            .write(volume()?, buf)
            .ok()
            .map(|n| n as u64)
    }
}
pub unsafe fn seek(process: usize, handle: u64, offset: u64) -> Option<u64> {
    let offset = u32::try_from(offset).ok()?;
    unsafe {
        file(process, handle)?.seek(volume()?, offset).ok()?;
    }
    Some(0)
}
pub unsafe fn size(process: usize, handle: u64) -> Option<u64> {
    unsafe { Some(u64::from(file(process, handle)?.len())) }
}
pub unsafe fn mapping_size(process: usize, handle: u64) -> Option<u64> {
    unsafe {
        if (&raw const WRITER).read().is_some() {
            return None;
        }
        size(process, handle)
    }
}
pub unsafe fn close(process: usize, handle: u64) -> Option<u64> {
    let slot = usize::try_from(handle).ok()?.checked_sub(1)?;
    unsafe {
        let ptr = handles(process).get_mut(slot)?.take()?;
        let result = ptr.read().close(volume()?);
        super::release_slab(ptr);
        if (&raw const WRITER).read() == Some(process) {
            (&raw mut WRITER).write(None);
        }
        result.ok()?;
    }
    Some(0)
}
pub unsafe fn mkdir(bytes: &[u8]) -> Option<u64> {
    unsafe {
        if !mount() {
            return None;
        }
        if any_open() {
            return None;
        }
        let volume = volume()?;
        volume.mkdir(path(bytes)?).ok()?;
        volume.sync().ok()?;
    }
    Some(0)
}
pub unsafe fn remove(bytes: &[u8]) -> Option<u64> {
    unsafe {
        if !mount() {
            return None;
        }
        if any_open() {
            return None;
        }
        let volume = volume()?;
        volume.remove(path(bytes)?).ok()?;
        volume.sync().ok()?;
    }
    Some(0)
}
pub unsafe fn directory(
    bytes: &[u8],
    index: u64,
) -> Option<Option<zi_native_kernel::abi::DirectoryEntry>> {
    let path = if bytes == b"/" { "/" } else { path(bytes)? };
    let mut n = 0u64;
    let mut result = None;
    unsafe {
        if !mount() {
            return None;
        }
        volume()?
            .read_dir(path, |entry| {
                if n == index {
                    let mut out = zi_native_kernel::abi::DirectoryEntry::empty();
                    let name = entry.name.as_str().as_bytes();
                    if name.len() <= out.name.len() {
                        out.size = entry.size;
                        out.name_bytes = name.len() as u16;
                        out.flags = u16::from(entry.is_dir);
                        out.name[..name.len()].copy_from_slice(name);
                        result = Some(out);
                    }
                }
                n = n.saturating_add(1);
            })
            .ok()?;
    }
    Some(result)
}
pub unsafe fn close_all(process: usize) {
    unsafe {
        if let Some(volume) = volume() {
            for slot in handles(process) {
                if let Some(ptr) = slot.take() {
                    let _ = ptr.read().close(volume);
                    super::release_slab(ptr);
                }
            }
        }
        if (&raw const WRITER).read() == Some(process) {
            (&raw mut WRITER).write(None);
        }
    }
}

/// Refuse shutdown while any application still holds a file handle.
pub unsafe fn sync_for_shutdown() -> bool {
    unsafe {
        if any_open() { return false; }
        match volume() {
            Some(volume) => volume.sync().is_ok(),
            None => true,
        }
    }
}
