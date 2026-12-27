//! Polled NVMe controller with one admin queue and one I/O queue.
use super::{FRAMES, paging, pci, storage_io::Error};
use core::{
    ptr,
    sync::atomic::{Ordering, fence},
};

const DEPTH: u16 = 16;
const TIMEOUT: usize = 50_000_000;
fn r32(base: usize, offset: usize) -> u32 {
    unsafe { ptr::read_volatile((base + offset) as *const u32) }
}
fn r64(base: usize, offset: usize) -> u64 {
    unsafe { ptr::read_volatile((base + offset) as *const u64) }
}
fn w32(base: usize, offset: usize, v: u32) {
    unsafe {
        ptr::write_volatile((base + offset) as *mut u32, v);
    }
}
fn w64(base: usize, offset: usize, v: u64) {
    unsafe {
        ptr::write_volatile((base + offset) as *mut u64, v);
    }
}
fn ready(base: usize, value: bool) -> Result<(), Error> {
    for _ in 0..TIMEOUT {
        let status = r32(base, 0x1c);
        if status & 2 != 0 {
            return Err(Error::Device);
        }
        if (status & 1 != 0) == value {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err(Error::Timeout)
}

#[derive(Clone, Copy)]
struct Queue {
    sq: u64,
    cq: u64,
    tail: u16,
    head: u16,
    phase: bool,
    id: u16,
    command: u16,
    failed: bool,
}
impl Queue {
    fn new(sq: u64, cq: u64, id: u16) -> Self {
        Self {
            sq,
            cq,
            tail: 0,
            head: 0,
            phase: true,
            id,
            command: 0,
            failed: false,
        }
    }
    /// Run one command. The device may still complete a command that timed out,
    /// and may still write its data buffer, so the queue then refuses all work.
    fn submit(&mut self, base: usize, stride: usize, mut command: [u32; 16]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Timeout);
        }
        self.command = self.command.wrapping_add(1);
        command[0] = command[0] & 0xffff | u32::from(self.command) << 16;
        let entry = (self.sq + u64::from(self.tail) * 64) as *mut u32;
        unsafe {
            for (i, value) in command.into_iter().enumerate() {
                ptr::write_volatile(entry.add(i), value);
            }
        }
        self.tail = (self.tail + 1) % DEPTH;
        fence(Ordering::SeqCst);
        w32(
            base,
            0x1000 + usize::from(self.id) * 2 * stride,
            u32::from(self.tail),
        );
        let completion = (self.cq + u64::from(self.head) * 16) as *const u16;
        for _ in 0..TIMEOUT {
            let status = unsafe { ptr::read_volatile(completion.add(7)) };
            if (status & 1 != 0) == self.phase {
                fence(Ordering::SeqCst);
                let cid = unsafe { ptr::read_volatile(completion.add(6)) };
                self.head += 1;
                if self.head == DEPTH {
                    self.head = 0;
                    self.phase = !self.phase;
                }
                w32(
                    base,
                    0x1000 + (usize::from(self.id) * 2 + 1) * stride,
                    u32::from(self.head),
                );
                if cid != self.command {
                    self.failed = true; // the queue is out of step
                    return Err(Error::Device);
                }
                return if status >> 1 == 0 { Ok(()) } else { Err(Error::Device) };
            }
            core::hint::spin_loop();
        }
        self.failed = true;
        Err(Error::Timeout)
    }
}

pub struct Nvme {
    base: usize,
    stride: usize,
    dma: u64,
    admin: Queue,
    io: Queue,
    blocks: u64,
}
impl Nvme {
    pub unsafe fn discover() -> Result<Self, Error> {
        let device = pci::find(1, 8, 2).ok_or(Error::Unsupported)?;
        let bar = device.memory_bar(0).ok_or(Error::Unsupported)?;
        let base = unsafe { paging::map_mmio(bar, 0x2_0000) }.ok_or(Error::Unsupported)?;
        device.enable_mmio_dma();
        let cap = r64(base, 0);
        let stride = 4usize << ((cap >> 32) & 15);
        // 4 KiB pages, NVM command set, and at least sixteen queue entries.
        if cap & 0xffff < u64::from(DEPTH - 1)
            || (cap >> 48) & 15 != 0
            || cap & (1 << 37) == 0
            || 0x1000 + 3 * stride > 0x1_ffff
        {
            return Err(Error::Unsupported);
        }
        w32(base, 0x14, r32(base, 0x14) & !1);
        ready(base, false)?;
        let dma = unsafe { (&mut *(&raw mut FRAMES)).allocate(5, 1) }.ok_or(Error::Range)?;
        unsafe {
            ptr::write_bytes(dma as *mut u8, 0, 5 * 4096);
        }
        let mut disk = Self {
            base,
            stride,
            dma,
            blocks: 0,
            admin: Queue::new(dma, dma + 4096, 0),
            io: Queue::new(dma + 8192, dma + 12288, 1),
        };
        w32(
            base,
            0x24,
            u32::from(DEPTH - 1) | (u32::from(DEPTH - 1) << 16),
        );
        w64(base, 0x28, dma);
        w64(base, 0x30, dma + 4096);
        fence(Ordering::SeqCst);
        w32(base, 0x14, 1 | (6 << 16) | (4 << 20));
        ready(base, true)?;
        let mut cmd = [0u32; 16];
        cmd[0] = 6;
        cmd[6] = (dma + 16384) as u32;
        cmd[10] = 1;
        disk.admin.submit(base, stride, cmd)?;
        cmd[1] = 1;
        cmd[10] = 0; // namespace 1
        unsafe {
            ptr::write_bytes((dma + 16384) as *mut u8, 0, 4096);
        }
        disk.admin.submit(base, stride, cmd)?;
        let ns = unsafe { core::slice::from_raw_parts((dma + 16384) as *const u8, 4096) };
        let blocks = u64::from_le_bytes(ns[..8].try_into().unwrap());
        let format = usize::from(ns[26] & 15);
        let at = 128 + format * 4;
        if blocks == 0 || ns[at] != 0 || ns[at + 1] != 0 || ns[at + 2] != 9 {
            return Err(Error::Unsupported);
        }
        disk.blocks = blocks;
        let mut cmd = [0u32; 16];
        cmd[0] = 5;
        cmd[6] = (dma + 12288) as u32;
        cmd[10] = 1 | (u32::from(DEPTH - 1) << 16);
        cmd[11] = 1;
        disk.admin.submit(base, stride, cmd)?;
        let mut cmd = [0u32; 16];
        cmd[0] = 1;
        cmd[6] = (dma + 8192) as u32;
        cmd[10] = 1 | (u32::from(DEPTH - 1) << 16);
        cmd[11] = 1 | (1 << 16);
        disk.admin.submit(base, stride, cmd)?;
        Ok(disk)
    }
    pub fn blocks(&self) -> u64 {
        self.blocks
    }
    fn io(&mut self, op: u32, lba: u64, data: bool) -> Result<(), Error> {
        let mut cmd = [0u32; 16];
        cmd[0] = op;
        cmd[1] = 1;
        if data {
            cmd[6] = (self.dma + 16384) as u32;
        }
        cmd[10] = lba as u32;
        cmd[11] = (lba >> 32) as u32;
        self.io.submit(self.base, self.stride, cmd)
    }
    pub fn read_sector(&mut self, lba: u64, out: &mut [u8]) -> Result<(), Error> {
        if lba >= self.blocks || out.len() != 512 {
            return Err(Error::Range);
        }
        self.io(2, lba, true)?;
        unsafe {
            ptr::copy_nonoverlapping((self.dma + 16384) as *const u8, out.as_mut_ptr(), 512);
        }
        Ok(())
    }
    pub fn write_sector(&mut self, lba: u64, data: &[u8]) -> Result<(), Error> {
        if lba >= self.blocks || data.len() != 512 {
            return Err(Error::Range);
        }
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), (self.dma + 16384) as *mut u8, 512);
        }
        self.io(1, lba, true)
    }
    pub fn flush(&mut self) -> Result<(), Error> {
        self.io(0, 0, false)
    }
}

impl Drop for Nvme {
    fn drop(&mut self) {
        w32(self.base, 0x14, r32(self.base, 0x14) & !1);
        if ready(self.base, false).is_ok() {
            unsafe {
                (&mut *(&raw mut FRAMES)).release(self.dma, 5);
            }
        }
    }
}
