//! ACPI table discovery for the conventional system-I/O S5 power-off path.
//! Unsupported register layouts and AML expressions are rejected.

const HEADER: usize = 36;
const MAX_TABLE: usize = 1024 * 1024;

/// Reads a firmware table only from validated, accessible physical memory.
pub trait TableMemory {
    fn read(&self, address: u64, output: &mut [u8]) -> Option<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerControl {
    pub port_a: u16,
    pub port_b: Option<u16>,
    pub sleep_type_a: u8,
    pub sleep_type_b: u8,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn checksum(memory: &impl TableMemory, address: u64, length: usize) -> Option<()> {
    let mut chunk = [0; 256];
    let mut sum = 0u8;
    for offset in (0..length).step_by(chunk.len()) {
        let count = (length - offset).min(chunk.len());
        memory.read(address.checked_add(offset as u64)?, &mut chunk[..count])?;
        for &byte in &chunk[..count] {
            sum = sum.wrapping_add(byte);
        }
    }
    (sum == 0).then_some(())
}

fn table(memory: &impl TableMemory, address: u64, signature: &[u8; 4]) -> Option<usize> {
    if address == 0 {
        return None;
    }
    let mut header = [0; HEADER];
    memory.read(address, &mut header)?;
    let length = usize::try_from(u32_at(&header, 4)?).ok()?;
    if &header[..4] != signature || !(HEADER..=MAX_TABLE).contains(&length) {
        return None;
    }
    checksum(memory, address, length)?;
    Some(length)
}

fn port(fadt: &[u8], extended: usize, legacy: usize) -> Option<Option<u16>> {
    if let Some(address) = u64_at(fadt, extended + 4) {
        if address != 0 {
            if fadt[extended] != 1
                || fadt[extended + 1] != 16
                || fadt[extended + 2] != 0
                || !matches!(fadt[extended + 3], 0 | 2)
                || address > 0xfffe
            {
                return None;
            }
            return Some(Some(address as u16));
        }
    }
    let address = u32_at(fadt, legacy)?;
    if address == 0 {
        Some(None)
    } else if address <= 0xfffe {
        Some(Some(address as u16))
    } else {
        None
    }
}

fn aml_integer(bytes: &[u8], offset: &mut usize) -> Option<u8> {
    let opcode = *bytes.get(*offset)?;
    *offset += 1;
    let width = match opcode {
        0 => return Some(0),
        1 => return Some(1),
        0x0a => 1,
        0x0b => 2,
        0x0c => 4,
        0x0e => 8,
        _ => return None,
    };
    let value = bytes.get(*offset..offset.checked_add(width)?)?;
    *offset += width;
    if value[1..].iter().any(|&b| b != 0) || value[0] > 7 {
        return None;
    }
    Some(value[0])
}

fn sleep_package(bytes: &[u8]) -> Option<(u8, u8)> {
    let first = *bytes.first()?;
    let following = usize::from(first >> 6);
    let mut length = usize::from(first & if following == 0 { 63 } else { 15 });
    for i in 0..following {
        length |= usize::from(*bytes.get(i + 1)?) << (4 + 8 * i);
    }
    let package = bytes.get(..length)?;
    let mut offset = following + 1;
    if *package.get(offset)? < 2 {
        return None;
    }
    offset += 1;
    let a = aml_integer(package, &mut offset)?;
    let b = aml_integer(package, &mut offset)?;
    Some((a, b))
}

fn sleep_types(memory: &impl TableMemory, dsdt: u64, length: usize) -> Option<(u8, u8)> {
    let mut found = None;
    let mut window = [0u8; 263];
    for start in (HEADER..length).step_by(256) {
        let count = (length - start).min(window.len());
        memory.read(dsdt.checked_add(start as u64)?, &mut window[..count])?;
        for i in 0..count.min(256) {
            let tail = &window[i..count];
            let prefix = if tail.starts_with(b"\x08\\_S5_\x12") {
                7
            } else if tail.starts_with(b"\x08_S5_\x12") {
                6
            } else {
                continue;
            };
            let at = start.checked_add(i)?.checked_add(prefix)?;
            let size = (length - at).min(64);
            let mut package = [0u8; 64];
            memory.read(dsdt.checked_add(at as u64)?, &mut package[..size])?;
            let result = sleep_package(&package[..size])?;
            if found.replace(result).is_some() {
                return None;
            }
        }
    }
    found
}

/// Discover a supported S5 control using checksummed ACPI tables.
pub fn discover(memory: &impl TableMemory, rsdp: u64) -> Option<PowerControl> {
    if rsdp == 0 {
        return None;
    }
    let mut root = [0u8; 36];
    memory.read(rsdp, &mut root[..20])?;
    if &root[..8] != b"RSD PTR " {
        return None;
    }
    checksum(memory, rsdp, 20)?;
    let (address, signature, width) = if root[15] >= 2 {
        memory.read(rsdp, &mut root)?;
        let length = usize::try_from(u32_at(&root, 20)?).ok()?;
        if !(36..=4096).contains(&length) {
            return None;
        }
        checksum(memory, rsdp, length)?;
        let xsdt = u64_at(&root, 24)?;
        if xsdt != 0 {
            (xsdt, b"XSDT", 8)
        } else {
            (u64::from(u32_at(&root, 16)?), b"RSDT", 4)
        }
    } else {
        (u64::from(u32_at(&root, 16)?), b"RSDT", 4)
    };
    let length = table(memory, address, signature)?;
    if (length - HEADER) % width != 0 || length > 65536 {
        return None;
    }
    let mut fadt_address = None;
    for offset in (HEADER..length).step_by(width) {
        let mut entry = [0; 8];
        memory.read(address.checked_add(offset as u64)?, &mut entry[..width])?;
        let candidate = if width == 8 {
            u64::from_le_bytes(entry)
        } else {
            u64::from(u32::from_le_bytes(entry[..4].try_into().ok()?))
        };
        let mut sig = [0; 4];
        if candidate == 0 || memory.read(candidate, &mut sig).is_none() {
            return None;
        }
        if &sig == b"FACP" && fadt_address.replace(candidate).is_some() {
            return None;
        }
    }
    let fadt_address = fadt_address?;
    let length = table(memory, fadt_address, b"FACP")?;
    if length < 116 {
        return None;
    }
    let mut fadt = [0; 196];
    let count = length.min(fadt.len());
    memory.read(fadt_address, &mut fadt[..count])?;
    if u32_at(&fadt, 112)? & (1 << 20) != 0 || fadt[89] != 2 {
        return None;
    }
    let port_a = port(&fadt[..count], 172, 64)??;
    let port_b = port(&fadt[..count], 184, 68)?;
    if port_b == Some(port_a) {
        return None;
    }
    let extended_dsdt = u64_at(&fadt[..count], 140).unwrap_or(0);
    let dsdt = if extended_dsdt != 0 {
        extended_dsdt
    } else {
        u64::from(u32_at(&fadt, 40)?)
    };
    let dsdt_length = table(memory, dsdt, b"DSDT")?;
    let (sleep_type_a, sleep_type_b) = sleep_types(memory, dsdt, dsdt_length)?;
    Some(PowerControl {
        port_a,
        port_b,
        sleep_type_a,
        sleep_type_b,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    struct Memory(std::vec::Vec<u8>);
    impl TableMemory for Memory {
        fn read(&self, address: u64, output: &mut [u8]) -> Option<()> {
            let start = usize::try_from(address).ok()?;
            output.copy_from_slice(self.0.get(start..start.checked_add(output.len())?)?);
            Some(())
        }
    }
    fn seal(bytes: &mut [u8], checksum_at: usize) {
        bytes[checksum_at] = 0;
        bytes[checksum_at] = 0u8.wrapping_sub(bytes.iter().fold(0u8, |s, &b| s.wrapping_add(b)));
    }
    fn header(memory: &mut [u8], at: usize, signature: &[u8; 4], length: usize) {
        memory[at..at + 4].copy_from_slice(signature);
        memory[at + 4..at + 8].copy_from_slice(&(length as u32).to_le_bytes());
        memory[at + 8] = 2;
    }
    fn fixture() -> Memory {
        let mut m = vec![0; 4096];
        m[0x100..0x108].copy_from_slice(b"RSD PTR ");
        m[0x10f] = 2;
        m[0x114..0x118].copy_from_slice(&36u32.to_le_bytes());
        m[0x118..0x120].copy_from_slice(&0x200u64.to_le_bytes());
        seal(&mut m[0x100..0x114], 8);
        seal(&mut m[0x100..0x124], 32);
        header(&mut m, 0x200, b"XSDT", 44);
        m[0x224..0x22c].copy_from_slice(&0x300u64.to_le_bytes());
        seal(&mut m[0x200..0x22c], 9);
        header(&mut m, 0x300, b"FACP", 196);
        m[0x328..0x330].copy_from_slice(&0x500u64.to_le_bytes());
        m[0x359] = 2;
        m[0x3ac..0x3b0].copy_from_slice(&[1, 16, 0, 2]);
        m[0x3b0..0x3b8].copy_from_slice(&0x604u64.to_le_bytes());
        seal(&mut m[0x300..0x3c4], 9);
        let aml = b"\x08_S5_\x12\x06\x02\x0a\x05\x0a\x05";
        header(&mut m, 0x500, b"DSDT", HEADER + aml.len());
        m[0x500 + HEADER..0x500 + HEADER + aml.len()].copy_from_slice(aml);
        seal(&mut m[0x500..0x500 + HEADER + aml.len()], 9);
        Memory(m)
    }
    #[test]
    fn discovers_conventional_s5() {
        assert_eq!(
            discover(&fixture(), 0x100),
            Some(PowerControl {
                port_a: 0x604,
                port_b: None,
                sleep_type_a: 5,
                sleep_type_b: 5,
            })
        );
    }
    #[test]
    fn rejects_bad_checksums_and_inaccessible_tables() {
        let mut m = fixture();
        m.0[0x510] ^= 1;
        assert_eq!(discover(&m, 0x100), None);
        assert_eq!(discover(&fixture(), u64::MAX), None);
        let mut m = fixture();
        m.0[0x3ac] = 0; // memory-mapped registers are unsupported
        seal(&mut m.0[0x300..0x3c4], 9);
        assert_eq!(discover(&m, 0x100), None);
    }
    #[test]
    fn handles_package_length_and_integer_bounds() {
        assert_eq!(sleep_package(&[6, 2, 0x0a, 5, 0x0a, 6]), Some((5, 6)));
        assert_eq!(sleep_package(&[6, 2, 0x0a, 8, 0x0a, 6]), None);
        assert_eq!(sleep_package(&[0x40]), None);
    }
}
