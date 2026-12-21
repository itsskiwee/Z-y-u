//! VGA planar device primitives. Window policy and fonts live in userspace.
use crate::{inb, outb};
use aunivra_tiny_abi::{Draw, Result, call, error::*};
use core::{mem::size_of, ptr};

const WIDTH: usize = 640;
const HEIGHT: usize = 480;
const MEMORY: *mut u8 = 0xa0000 as *mut u8;

fn gc(index: u8, value: u8) {
    unsafe {
        outb(0x3ce, index);
        outb(0x3cf, value);
    }
}

pub fn initialize() {
    unsafe {
        outb(0x3c4, 2);
        outb(0x3c5, 0x0f);
        // Map the sixteen attribute colors directly to DAC entries.
        for i in 0..16 {
            inb(0x3da);
            outb(0x3c0, i);
            outb(0x3c0, i);
        }
        inb(0x3da);
        outb(0x3c0, 0x20);
    }
    gc(3, 0);     // replace
    gc(5, 3);     // write mode 3 expands set/reset through the CPU mask
    gc(8, 0xff);
}

fn color(c: u8) {
    gc(0, c & 15);
}

#[inline]
fn mask(offset: usize, bits: u8) {
    if bits == 0 || offset >= WIDTH / 8 * HEIGHT {
        return;
    }
    unsafe {
        let p = MEMORY.add(offset);
        if bits != 0xff {
            // Load the VGA latches before a masked write.
            ptr::read_volatile(p);
        }
        ptr::write_volatile(p, bits);
    }
}

fn fill(d: &Draw) {
    let x = usize::from(d.x);
    let y = usize::from(d.y);
    let right = (x + usize::from(d.w)).min(WIDTH);
    let bottom = (y + usize::from(d.h)).min(HEIGHT);
    if x >= right || y >= bottom {
        return;
    }
    color(d.color);
    let first = x / 8;
    let last = (right - 1) / 8;
    for row in y..bottom {
        let base = row * (WIDTH / 8);
        if first == last {
            mask(base + first, (0xffu8 >> (x % 8)) & (0xffu8 << (7 - (right - 1) % 8)));
            continue;
        }
        if x % 8 != 0 {
            mask(base + first, 0xff >> (x % 8));
        }
        let start = x.div_ceil(8);
        let count = right / 8 - start;
        if count != 0 {
            // Full-byte writes let the VGA expand set/reset into all four planes.
            // Use explicit device writes so the compiler cannot elide them.
            unsafe {
                core::arch::asm!("cld", "rep stosb",
                    inout("edi") MEMORY.add(base + start) => _,
                    inout("ecx") count => _, in("al") 0xffu8, options(nostack));
            }
        }
        if right % 8 != 0 {
            mask(base + last, 0xff << (8 - right % 8));
        }
    }
}

fn bitmap(d: &Draw) {
    let x = usize::from(d.x);
    let y = usize::from(d.y);
    if x >= WIDTH || y >= HEIGHT {
        return;
    }
    color(d.color);
    let shift = x % 8;
    for (row, &bits) in d.mask.iter().enumerate() {
        if y + row >= HEIGHT {
            break;
        }
        let offset = (y + row) * (WIDTH / 8) + x / 8;
        mask(offset, bits >> shift);
        if shift != 0 && x / 8 + 1 < WIDTH / 8 {
            mask(offset + 1, bits << (8 - shift));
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
            let count = f.edx as usize;
            if count > 64 {
                return Err(TOO_BIG);
            }
            let bytes = space.input(f.ecx as usize, count * size_of::<Draw>())?;
            for chunk in bytes.chunks_exact(size_of::<Draw>()) {
                let d = unsafe { ptr::read_unaligned(chunk.as_ptr().cast::<Draw>()) };
                match d.kind {
                    0 => fill(&d),
                    1 => bitmap(&d),
                    _ => return Err(INVALID),
                }
            }
            Ok(count)
        }
        _ => Err(UNKNOWN),
    }
}
