//! Hardware information available to the legacy desktop.
#[cfg(target_arch = "x86")]
use aunivra_tiny_abi::user;

#[derive(Clone, Copy)]
pub struct Device {
    pub bdf: u8,
    pub vendor: u16,
    pub device: u16,
    pub class: u16,
}
pub const EMPTY: Device = Device {
    bdf: 0,
    vendor: 0,
    device: 0,
    class: 0,
};

/// Enumerate functions on PCI bus zero. Return the count and whether it was truncated.
pub fn devices(out: &mut [Device]) -> (usize, bool) {
    #[cfg(not(target_arch = "x86"))]
    {
        let _ = out;
        return (0, false);
    }
    #[cfg(target_arch = "x86")]
    {
        let mut count = 0;
        let mut truncated = false;
        for bdf in 0..256u16 {
            let mut words = [0; 3];
            if user::pci_info(bdf, &mut words) != Ok(true) {
                continue;
            }
            if count == out.len() {
                truncated = true;
                continue;
            }
            out[count] = Device {
                bdf: bdf as u8,
                vendor: words[0] as u16,
                device: (words[0] >> 16) as u16,
                class: (words[1] >> 16) as u16,
            };
            count += 1;
        }
        (count, truncated)
    }
}

pub fn cpu_name() -> [u8; 48] {
    #[cfg(target_arch = "x86")]
    {
        use core::arch::x86::__cpuid;
        let mut name = [b' '; 48];
        if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
            for i in 0..3 {
                let r = __cpuid(0x8000_0002 + i as u32);
                for (j, word) in [r.eax, r.ebx, r.ecx, r.edx].into_iter().enumerate() {
                    name[i * 16 + j * 4..i * 16 + j * 4 + 4].copy_from_slice(&word.to_le_bytes());
                }
            }
            for byte in &mut name {
                if !byte.is_ascii_graphic() {
                    *byte = b' ';
                }
            }
        } else {
            name[..7].copy_from_slice(b"Unknown");
        }
        name
    }
    #[cfg(not(target_arch = "x86"))]
    {
        [b' '; 48]
    }
}

pub fn hex16(value: u16) -> [u8; 4] {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    [
        HEX[(value >> 12) as usize],
        HEX[((value >> 8) & 15) as usize],
        HEX[((value >> 4) & 15) as usize],
        HEX[(value & 15) as usize],
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_pci_ids() {
        assert_eq!(&super::hex16(0x1af4), b"1AF4");
    }
}
