//! Access to firmware ACPI tables and conventional system-I/O power controls.
use core::{arch::asm, ptr};
use zi_native_kernel::{
    acpi::{PowerControl, TableMemory},
    protocol::{BootInfo, MemoryDescriptor},
};

pub struct FirmwareTables {
    map: usize,
    bytes: usize,
    stride: usize,
}
impl FirmwareTables {
    pub fn new(info: &BootInfo) -> Option<Self> {
        let (map, bytes, stride) = (
            info.memory_map as usize,
            info.map_bytes as usize,
            info.descriptor_bytes as usize,
        );
        if map == 0
            || bytes > 65536
            || stride < size_of::<MemoryDescriptor>()
            || bytes % stride != 0
            || map.checked_add(bytes)? > 0x1_0000_0000
        {
            return None;
        }
        Some(Self { map, bytes, stride })
    }
}
impl TableMemory for FirmwareTables {
    fn read(&self, address: u64, output: &mut [u8]) -> Option<()> {
        let end = address.checked_add(output.len() as u64)?;
        if address == 0 || end > 0x1_0000_0000 {
            return None;
        }
        let mut accessible = false;
        for offset in (0..self.bytes).step_by(self.stride) {
            let descriptor =
                unsafe { ptr::read_unaligned((self.map + offset) as *const MemoryDescriptor) };
            // Exclude reserved and memory-mapped I/O regions.
            if !matches!(descriptor.kind, 2..=7 | 9 | 10) {
                continue;
            }
            let limit = descriptor
                .physical
                .checked_add(descriptor.pages.checked_mul(4096)?)?;
            if address >= descriptor.physical && end <= limit {
                accessible = true;
                break;
            }
        }
        if !accessible {
            return None;
        }
        unsafe {
            ptr::copy_nonoverlapping(address as *const u8, output.as_mut_ptr(), output.len());
        }
        Some(())
    }
}

fn input(port: u16) -> u16 {
    let value: u16;
    unsafe {
        asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack, preserves_flags));
    }
    value
}
fn output(port: u16, value: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
    }
}

/// Only issue S5 when the firmware has enabled the ACPI interface.
pub fn ready(control: PowerControl) -> bool {
    input(control.port_a) & 1 != 0
}

/// Program both sleep types before setting SLP_EN. May return if firmware refuses.
pub fn request(control: PowerControl) {
    let a = (input(control.port_a) & !0x3c00) | (u16::from(control.sleep_type_a) << 10);
    let b = control.port_b.map(|port| {
        (
            port,
            (input(port) & !0x3c00) | (u16::from(control.sleep_type_b) << 10),
        )
    });
    output(control.port_a, a);
    if let Some((port, value)) = b {
        output(port, value);
    }
    output(control.port_a, a | 0x2000);
    if let Some((port, value)) = b {
        output(port, value | 0x2000);
    }
}
