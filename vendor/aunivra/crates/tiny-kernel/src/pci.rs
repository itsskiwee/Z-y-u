//! Read-only PCI configuration mechanism 1 enumeration.
use aunivra_tiny_abi::{Result, error::INVALID};
use core::arch::asm;

fn read(bdf: usize, register: u32) -> u32 {
    let address = 0x8000_0000 | ((bdf as u32) << 8) | register;
    let value: u32;
    unsafe {
        asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") address, options(nomem, nostack));
        asm!("in eax, dx", in("dx") 0xcfcu16, out("eax") value, options(nomem, nostack));
    }
    value
}

pub fn info(bdf: usize, destination: usize, space: &mut crate::task::Space) -> Result<usize> {
    if bdf > 0xffff { return Err(INVALID); }
    let id = read(bdf, 0);
    if id as u16 == 0xffff { return Ok(0); }
    let words = [id, read(bdf, 8), read(bdf, 12)];
    let out = space.output(destination, 12)?;
    for (chunk, word) in out.chunks_exact_mut(4).zip(words) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    Ok(1)
}
