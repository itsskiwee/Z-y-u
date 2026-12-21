//! VGA frame presentation. The desktop composes frames in its own memory.
use crate::{inb, outb};
use aunivra_tiny_abi::{Result, call, error::*};

const STRIDE: usize = 80;
const PLANE: usize = STRIDE * 480;
const MEMORY: *mut u8 = 0xa0000 as *mut u8;

fn gc(index: u8, value: u8) {
    unsafe {
        outb(0x3ce, index);
        outb(0x3cf, value);
    }
}

pub fn initialize() {
    unsafe {
        for i in 0..16 {
            inb(0x3da);
            outb(0x3c0, i);
            outb(0x3c0, i);
        }
        inb(0x3da);
        outb(0x3c0, 0x20);
    }
    gc(1, 0);    // Disable set/reset.
    gc(3, 0);    // Replace.
    gc(5, 0);    // Write mode 0.
    gc(8, 0xff); // All bits writable.
}

fn present(frame: &[u8], bounds: (usize, usize, usize, usize)) {
    let (left, top, right, bottom) = bounds;
    let first = left / 8;
    let end = right.div_ceil(8);
    // Start copying at the next vertical retrace when the adapter provides it.
    // Bound both waits so a missing or emulated retrace signal cannot hang UI.
    for _ in 0..65536 {
        if unsafe { inb(0x3da) } & 8 == 0 { break; }
    }
    for _ in 0..65536 {
        if unsafe { inb(0x3da) } & 8 != 0 { break; }
    }
    for plane in 0..4 {
        unsafe {
            outb(0x3c4, 2);
            outb(0x3c5, 1 << plane);
        }
        for row in top..bottom {
            let offset = row * STRIDE + first;
            // VGA plane writes must remain volatile device accesses.
            unsafe {
                core::arch::asm!("push esi", "mov esi, eax", "cld", "rep movsb", "pop esi",
                    in("eax") frame.as_ptr().add(plane * PLANE + offset),
                    inout("edi") MEMORY.add(offset) => _,
                    inout("ecx") (end - first) => _);
            }
        }
    }
}

pub fn syscall(f: &crate::task::Frame, space: &crate::task::Space) -> Result<usize> {
    match f.eax {
        call::PALETTE => {
            if f.ecx >= 16 || f.edx > 255 || f.edi > 255 || f.ebx > 255 {
                return Err(INVALID);
            }
            unsafe {
                outb(0x3c8, f.ecx as u8);
                outb(0x3c9, (f.edx >> 2) as u8);
                outb(0x3c9, (f.edi >> 2) as u8);
                outb(0x3c9, (f.ebx >> 2) as u8);
            }
            Ok(0)
        }
        call::VIDEO => {
            let left = (f.edx & 0xffff) as usize;
            let top = (f.edx >> 16) as usize;
            let right = (f.edi & 0xffff) as usize;
            let bottom = (f.edi >> 16) as usize;
            if left >= right || right > 640 || top >= bottom || bottom > 480 {
                return Err(INVALID);
            }
            let frame = space.input(f.ecx as usize, 4 * PLANE)?;
            present(frame, (left, top, right, bottom));
            Ok(0)
        }
        _ => Err(UNKNOWN),
    }
}
