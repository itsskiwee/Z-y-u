//! Polled AHCI SATA driver using one command slot and a DMA bounce page.
use super::storage_io::Error;
use super::{FRAMES, paging, pci};
use core::{
    ptr,
    sync::atomic::{Ordering, fence},
};

const CMD: usize = 0x18;
const TFD: usize = 0x20;
const IS: usize = 0x10;
const SERR: usize = 0x30;
const CI: usize = 0x38;

fn read(base: usize, offset: usize) -> u32 {
    unsafe { ptr::read_volatile((base + offset) as *const u32) }
}
fn write(base: usize, offset: usize, value: u32) {
    unsafe {
        ptr::write_volatile((base + offset) as *mut u32, value);
    }
}
fn wait_clear(base: usize, offset: usize, mask: u32) -> Result<(), Error> {
    for _ in 0..10_000_000 {
        if read(base, offset) & mask == 0 {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err(Error::Timeout)
}

pub struct Ahci {
    port: usize,
    dma: u64,
    blocks: u64,
}
impl Ahci {
    /// Claim the first active SATA disk on the first AHCI controller.
    pub unsafe fn discover() -> Result<Self, Error> {
        let device = pci::find(1, 6, 1).ok_or(Error::Unsupported)?;
        let bar = device.memory_bar(5).ok_or(Error::Unsupported)?;
        let hba = unsafe { paging::map_mmio(bar, 0x1100) }.ok_or(Error::Unsupported)?;
        device.enable_mmio_dma();
        if read(hba, 0x24) & 1 != 0 {
            write(hba, 0x28, read(hba, 0x28) | 2);
            wait_clear(hba, 0x28, 0x11)?;
        }
        write(hba, 4, read(hba, 4) | 1 << 31);
        let ports = read(hba, 0x0c);
        let mut port = None;
        for i in 0..32 {
            if ports & (1 << i) == 0 {
                continue;
            }
            let p = hba + 0x100 + i * 0x80;
            let status = read(p, 0x28);
            if status & 15 == 3 && (status >> 8) & 15 == 1 && read(p, 0x24) == 0x0000_0101 {
                port = Some(p);
                break;
            }
        }
        let port = port.ok_or(Error::Unsupported)?;
        write(port, CMD, read(port, CMD) & !1);
        wait_clear(port, CMD, 1 << 15)?;
        write(port, CMD, read(port, CMD) & !(1 << 4));
        wait_clear(port, CMD, 1 << 14)?;
        let dma = unsafe { (&mut *(&raw mut FRAMES)).allocate(2, 1) }.ok_or(Error::Range)?;
        unsafe {
            ptr::write_bytes(dma as *mut u8, 0, 8192);
        }
        write(port, 0, dma as u32);
        write(port, 4, (dma >> 32) as u32);
        write(port, 8, (dma + 1024) as u32);
        write(port, 12, ((dma + 1024) >> 32) as u32);
        write(port, IS, u32::MAX);
        write(port, SERR, u32::MAX);
        write(port, CMD, read(port, CMD) | (1 << 4));
        write(port, CMD, read(port, CMD) | 1);
        let mut disk = Self {
            port,
            dma,
            blocks: 0,
        };
        if disk.command(0xec, 0, false, true).is_err() {
            return Err(Error::Device);
        }
        let words = unsafe { core::slice::from_raw_parts((dma + 4096) as *const u16, 256) };
        if words[83] & (1 << 10) == 0 {
            return Err(Error::Unsupported);
        }
        if words[106] & 0xc000 == 0x4000
            && words[106] & (1 << 12) != 0
            && (u32::from(words[117]) | u32::from(words[118]) << 16) != 256
        {
            return Err(Error::Unsupported);
        }
        disk.blocks = u64::from(words[100])
            | u64::from(words[101]) << 16
            | u64::from(words[102]) << 32
            | u64::from(words[103]) << 48;
        if disk.blocks == 0 || disk.blocks > (1 << 48) {
            return Err(Error::Unsupported);
        }
        Ok(disk)
    }

    fn command(&mut self, op: u8, lba: u64, writing: bool, data: bool) -> Result<(), Error> {
        if lba >= 1 << 48 {
            return Err(Error::Range);
        }
        wait_clear(self.port, TFD, 0x88)?;
        wait_clear(self.port, CI, 1)?;
        let list = self.dma as *mut u8;
        let table = (self.dma + 1280) as *mut u8;
        unsafe {
            ptr::write_bytes(list, 0, 32);
            ptr::write_bytes(table, 0, 144);
            ptr::write_unaligned(list.cast::<u16>(), 5 | if writing { 1 << 6 } else { 0 });
            ptr::write_unaligned(list.add(2).cast::<u16>(), u16::from(data));
            ptr::write_unaligned(list.add(8).cast::<u64>(), self.dma + 1280);
            *table = 0x27;
            *table.add(1) = 0x80;
            *table.add(2) = op;
            *table.add(4) = lba as u8;
            *table.add(5) = (lba >> 8) as u8;
            *table.add(6) = (lba >> 16) as u8;
            *table.add(7) = 0x40;
            *table.add(8) = (lba >> 24) as u8;
            *table.add(9) = (lba >> 32) as u8;
            *table.add(10) = (lba >> 40) as u8;
            if data {
                *table.add(12) = 1;
                ptr::write_unaligned(table.add(128).cast::<u64>(), self.dma + 4096);
                ptr::write_unaligned(table.add(140).cast::<u32>(), 511);
            }
        }
        write(self.port, IS, u32::MAX);
        fence(Ordering::SeqCst);
        write(self.port, CI, 1);
        wait_clear(self.port, CI, 1)?;
        fence(Ordering::SeqCst);
        if read(self.port, IS) & (1 << 30) != 0 || read(self.port, TFD) & 1 != 0 {
            return Err(Error::Device);
        }
        Ok(())
    }
    pub fn blocks(&self) -> u64 {
        self.blocks
    }
    pub fn read_sector(&mut self, lba: u64, out: &mut [u8]) -> Result<(), Error> {
        if lba >= self.blocks || out.len() != 512 {
            return Err(Error::Range);
        }
        self.command(0x25, lba, false, true)?;
        unsafe {
            ptr::copy_nonoverlapping((self.dma + 4096) as *const u8, out.as_mut_ptr(), 512);
        }
        Ok(())
    }
    pub fn write_sector(&mut self, lba: u64, data: &[u8]) -> Result<(), Error> {
        if lba >= self.blocks || data.len() != 512 {
            return Err(Error::Range);
        }
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), (self.dma + 4096) as *mut u8, 512);
        }
        self.command(0x35, lba, true, true)
    }
    pub fn flush(&mut self) -> Result<(), Error> {
        self.command(0xea, 0, false, false)
    }
}

impl Drop for Ahci {
    fn drop(&mut self) {
        // Never return DMA memory while the controller can still access it.
        write(self.port, CMD, read(self.port, CMD) & !1);
        if wait_clear(self.port, CMD, 1 << 15).is_err() {
            return;
        }
        write(self.port, CMD, read(self.port, CMD) & !(1 << 4));
        if wait_clear(self.port, CMD, 1 << 14).is_err() {
            return;
        }
        unsafe {
            (&mut *(&raw mut FRAMES)).release(self.dma, 2);
        }
    }
}
