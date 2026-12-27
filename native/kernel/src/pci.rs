//! PCI configuration mechanism 1. Access is serialized by the kernel gate.
use core::arch::asm;

fn out32(port: u16, value: u32) {
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack));
    }
}
fn in32(port: u16) -> u32 {
    let value: u32;
    unsafe {
        asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack));
    }
    value
}
fn out16(port: u16, value: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack));
    }
}

#[derive(Clone, Copy)]
pub struct Device {
    address: u32,
}
impl Device {
    pub fn read(self, offset: u8) -> u32 {
        out32(0xcf8, self.address | u32::from(offset & 0xfc));
        in32(0xcfc)
    }
    pub fn enable_mmio_dma(self) {
        let command = self.read(4) as u16 | 6;
        out32(0xcf8, self.address | 4);
        out16(0xcfc, command);
    }
    #[cfg(feature = "usb-uhci")]
    pub fn enable_io_without_dma(self) {
        let command = (self.read(4) as u16 | 1) & !4;
        out32(0xcf8, self.address | 4);
        out16(0xcfc, command);
    }
    #[cfg(feature = "usb-uhci")]
    pub fn enable_io_dma(self) {
        let command = self.read(4) as u16 | 5;
        out32(0xcf8, self.address | 4);
        out16(0xcfc, command);
    }
    #[cfg(feature = "usb-uhci")]
    pub fn io_bar(self, index: u8) -> Option<u16> {
        if index >= 6 { return None; }
        let value = self.read(0x10 + index * 4);
        let address = value & !3;
        (value & 1 != 0 && address != 0 && address <= u16::MAX as u32 - 32)
            .then_some(address as u16)
    }
    /// Return the physical address of a 32-bit or 64-bit memory BAR.
    pub fn memory_bar(self, index: u8) -> Option<u64> {
        if index >= 6 {
            return None;
        }
        let low = self.read(0x10 + index * 4);
        if low & 1 != 0 {
            return None;
        }
        let high = match (low >> 1) & 3 {
            0 => 0,
            2 if index < 5 => self.read(0x14 + index * 4),
            _ => return None,
        };
        let address = u64::from(low & !15) | (u64::from(high) << 32);
        (address != 0).then_some(address)
    }
}

/// Stop firmware-enabled endpoint DMA before the kernel claims devices. Drivers
/// explicitly re-enable bus mastering when needed. Bridges must keep forwarding
/// transactions for devices behind them. This cannot constrain a malicious
/// device without an IOMMU.
pub fn quarantine_bus_masters() -> Option<usize> {
    let mut disabled = 0;
    let mut last_bus = 0u16;
    let mut bus = 0u16;
    while bus <= last_bus {
        for slot in 0..32u32 {
            let mut functions = 1;
            let mut function = 0;
            while function < functions {
                let device = Device { address: 0x8000_0000 | (u32::from(bus) << 16)
                    | (slot << 11) | (function << 8) };
                if device.read(0) as u16 != 0xffff {
                    if function == 0 && device.read(0x0c) & 0x0080_0000 != 0 { functions = 8; }
                    let class = device.read(8);
                    if class >> 16 == 0x0604 {
                        last_bus = last_bus.max(((device.read(0x18) >> 16) & 255) as u16);
                    } else if class >> 24 != 0x06 {
                        let command = device.read(4) as u16;
                        if command & 4 != 0 {
                            out32(0xcf8, device.address | 4);
                            out16(0xcfc, command & !4);
                            if device.read(4) & 4 != 0 { return None; }
                            disabled += 1;
                        }
                    }
                }
                function += 1;
            }
        }
        bus += 1;
    }
    Some(disabled)
}

pub fn find(class: u8, subclass: u8, interface: u8) -> Option<Device> {
    let mut last_bus = 0u16;
    let mut bus = 0u16;
    while bus <= last_bus {
        for slot in 0..32u32 {
            let mut functions = 1;
            let mut function = 0;
            while function < functions {
                let address = 0x8000_0000 | (u32::from(bus) << 16) | (slot << 11) | (function << 8);
                let device = Device { address };
                if device.read(0) as u16 != 0xffff {
                    if function == 0 && device.read(0x0c) & 0x0080_0000 != 0 {
                        functions = 8;
                    }
                    let kind = device.read(8);
                    if (kind >> 24) as u8 == class
                        && (kind >> 16) as u8 == subclass
                        && (kind >> 8) as u8 == interface
                    {
                        return Some(device);
                    }
                    if (kind >> 16) as u16 == 0x0604 {
                        last_bus = last_bus.max(((device.read(0x18) >> 16) & 255) as u16);
                    }
                }
                function += 1;
            }
        }
        bus += 1;
    }
    None
}
