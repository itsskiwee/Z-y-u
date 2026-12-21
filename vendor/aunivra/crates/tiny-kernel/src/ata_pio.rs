//! Polled primary IDE, 512-byte sectors. The boot master is always read-only.
use crate::{inb, outb, timer};
use aunivra_tiny_abi::{Result, error::*};
use core::arch::asm;

pub type Sector = [u8; 512];
pub const DATA_SECTORS: u32 = 256;
const STATUS: u16 = 0x1f7;

// UEFI supplies a read-only archive when booting from optical or disk media.
static mut BOOT_RAM: (usize, usize) = (0, 0);

/// Called only by the UEFI entry path after validating and reserving the archive.
pub unsafe fn initialize_boot_ram() {
    let base = unsafe { (0x8000 as *const u32).read_volatile() } as usize;
    let size = unsafe { (0x8004 as *const u32).read_volatile() } as usize;
    if base >= 0x100000 && size != 0 && size % 512 == 0 && base.checked_add(size).is_some() {
        unsafe { BOOT_RAM = (base, size); }
    }
}

fn boot_ram() -> (usize, usize) {
    unsafe { *core::ptr::addr_of!(BOOT_RAM) }
}

#[derive(Clone, Copy)]
pub enum Disk {
    Boot = 0,
    Data = 0x10,
}

fn delay() {
    for _ in 0..4 {
        unsafe {
            inb(0x3f6);
        }
    }
}

// Wait for DRQ before transferring and for its deassertion after the transfer.
fn wait(data: bool) -> Result<()> {
    delay();
    // A fast CPU can finish a fixed poll budget before a slow write completes.
    // Poll briefly for normal PIO, then yield until the next timer IRQ.
    let start = timer::ticks();
    loop {
        for _ in 0..2048 {
            let status = unsafe { inb(STATUS) };
            if status == 0 || status == 0xff {
                return Err(NO_DEVICE);
            }
            if status & 0x80 != 0 {
                continue;
            }
            if status & 0x21 != 0 {
                return Err(IO);
            }
            if (status & 8 != 0) == data {
                return Ok(());
            }
        }
        if timer::ticks().wrapping_sub(start) >= 30 * timer::TICKS_PER_SECOND {
            return Err(TIMEOUT);
        }
        // Disk requests only run in the foreground with IRQ0 enabled.
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}

impl Disk {
    /// Read the physical primary master even when the boot archive is in RAM.
    pub fn read_physical(lba: u32, sector: &mut Sector) -> Result<()> {
        Self::Boot.command(lba, 0x20)?;
        receive(sector)
    }

    fn command(self, lba: u32, op: u8) -> Result<()> {
        if lba >= 1 << 28 {
            return Err(INVALID);
        }
        // Do not issue a new command over a timed-out transfer.
        let status = unsafe { inb(STATUS) };
        if status != 0xff && status & 0x88 != 0 {
            return Err(IO);
        }
        let identify = op == 0xec;
        let mode = if identify { 0xa0 } else { 0xe0 };
        unsafe {
            outb(0x1f6, mode | self as u8 | (lba >> 24) as u8);
            delay();
            outb(0x1f2, u8::from(!identify));
            outb(0x1f3, lba as u8);
            outb(0x1f4, (lba >> 8) as u8);
            outb(0x1f5, (lba >> 16) as u8);
            outb(STATUS, op);
        }
        wait(true)
    }

    pub fn identify(self, sector: &mut Sector) -> Result<u32> {
        let (base, size) = boot_ram();
        if matches!(self, Self::Boot) && base != 0 {
            return Ok((55 + size / 512) as u32);
        }
        self.command(0, 0xec)?;
        receive(sector)?;
        let word = |i: usize| u16::from_le_bytes([sector[2 * i], sector[2 * i + 1]]);
        // LBA support and no extended logical sector size.
        if word(49) & 0x200 == 0 || word(106) & 0xd000 == 0x5000 {
            return Err(IO);
        }
        Ok(((u32::from(word(61)) << 16) | u32::from(word(60))).min(1 << 28))
    }

    pub fn read(self, lba: u32, sector: &mut Sector) -> Result<()> {
        let (base, size) = boot_ram();
        if matches!(self, Self::Boot) && base != 0 {
            let offset = lba.checked_sub(55).ok_or(INVALID)? as usize * 512;
            if offset >= size { return Err(INVALID); }
            unsafe { core::ptr::copy_nonoverlapping((base + offset) as *const u8, sector.as_mut_ptr(), 512); }
            return Ok(());
        }
        self.command(lba, 0x20)?;
        receive(sector)
    }
}

fn receive(sector: &mut Sector) -> Result<()> {
    // Exactly 256 words. DS and ES are flat and the kernel keeps DF clear.
    unsafe {
        asm!("rep insw", in("dx") 0x1f0u16, inout("ecx") 256u32 => _,
            inout("edi") sector.as_mut_ptr() => _, options(nostack, preserves_flags));
    }
    wait(false)
}

/// The caller mounts a checksummed data disk before any write. No master
/// address or arbitrary port is accepted by this API.
pub fn write_data(lba: u32, sector: &Sector) -> Result<()> {
    if lba >= DATA_SECTORS {
        return Err(INVALID);
    }
    Disk::Data.command(lba, 0x30)?;
    unsafe {
        // LLVM reserves ESI in some i686 functions. Preserve it locally.
        asm!("push esi", "mov esi, {source}", "rep outsw", "pop esi",
            source = in(reg) sector.as_ptr(), in("dx") 0x1f0u16, inout("ecx") 256u32 => _,
            options(preserves_flags));
    }
    wait(false)
}

pub fn flush_data() -> Result<()> {
    // Only called immediately after successful data-slave writes.
    unsafe {
        outb(STATUS, 0xe7);
    }
    wait(false)
}
