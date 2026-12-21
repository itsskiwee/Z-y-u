#![no_std]
#![no_main]

use core::{arch::{asm, global_asm}, mem, panic::PanicInfo, ptr};

// UEFI x64 tables, as defined by the UEFI specification.
#[repr(C)]
struct Header { signature: u64, revision: u32, size: u32, crc: u32, reserved: u32 }
#[repr(C)]
struct SystemTable {
    header: Header, vendor: usize, revision: u32,
    input_handle: usize, input: usize, output_handle: usize, output: usize,
    error_handle: usize, error: usize, runtime: usize, boot: *const BootServices,
}
#[repr(C)]
struct BootServices { header: Header, functions: [usize; 27] }
#[repr(C)]
#[derive(Clone, Copy)]
struct Descriptor { kind: u32, pad: u32, physical: u64, virtual_: u64, pages: u64, flags: u64 }

type GetMap = unsafe extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> usize;
type Exit = unsafe extern "efiapi" fn(usize, usize) -> usize;
type Allocate = unsafe extern "efiapi" fn(u32, u32, usize, *mut u64) -> usize;
const ERROR: usize = 1 << 63;
const KERNEL: &[u8; 54 * 512] = include_bytes!(concat!(env!("OUT_DIR"), "/kernel.bin"));
const ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/boot.tar"));
static mut MAP: [u64; 16384] = [0; 16384];

unsafe fn out(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags)) };
}
unsafe fn out_word(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags)) };
}
fn serial(bytes: &[u8]) {
    unsafe {
        out(0x3fb, 0x80); out(0x3f8, 1); out(0x3f9, 0);
        out(0x3fb, 3); out(0x3fa, 7); out(0x3fc, 3);
        for &b in bytes { out(0x3f8, b); }
    }
}
fn hex(n: u64) {
    let mut text = [b'0'; 16];
    for (i, b) in text.iter_mut().enumerate() {
        *b = b"0123456789abcdef"[((n >> ((15 - i) * 4)) & 15) as usize];
    }
    serial(&text);
}
fn reclaimable(d: Descriptor) -> bool {
    matches!(d.kind, 1..=4 | 7) && d.flags & 0x8000_0000_0000_0000 == 0
}
fn covered(map: *const u8, len: usize, stride: usize, start: u64, end: u64) -> u64 {
    let mut pos = start;
    while pos < end {
        let mut next = pos;
        for offset in (0..len).step_by(stride) {
            let d = unsafe { ptr::read_unaligned(map.add(offset).cast::<Descriptor>()) };
            let limit = d.physical.saturating_add(d.pages.saturating_mul(4096));
            if reclaimable(d) && d.physical <= pos && limit > next { next = limit; }
        }
        if next == pos { break; }
        pos = next.min(end);
    }
    pos
}

global_asm!(include_str!("handoff.S"));
unsafe extern "efiapi" { fn zi_uefi_handoff(end: u32) -> !; }

#[unsafe(no_mangle)]
unsafe extern "efiapi" fn efi_main(image: usize, system: *const SystemTable) -> usize {
    serial(b"ZIYOU UEFI: starting\n");
    if system.is_null() || unsafe { (*system).header.signature } != 0x5453_5953_2049_4249 {
        return ERROR | 2;
    }
    let boot = unsafe { (*system).boot };
    if boot.is_null() || unsafe { (*boot).header.signature } != 0x5652_4553_544f_4f42 {
        return ERROR | 2;
    }
    if zi_uefi_handoff as *const () as usize > u32::MAX as usize {
        serial(b"ZIYOU UEFI: loader above 4 GiB\n");
        return ERROR | 3;
    }
    let get_map: GetMap = unsafe { mem::transmute((*boot).functions[4]) };
    let exit: Exit = unsafe { mem::transmute((*boot).functions[26]) };
    let allocate: Allocate = unsafe { mem::transmute((*boot).functions[2]) };
    let mut archive = 0x7fff_ffffu64;
    if unsafe { allocate(1, 2, ARCHIVE.len().div_ceil(4096), &mut archive) } != 0 || archive < 0x100000 {
        serial(b"ZIYOU UEFI: archive allocation failed\n");
        return ERROR | 9;
    }
    unsafe { ptr::copy_nonoverlapping(ARCHIVE.as_ptr(), archive as *mut u8, ARCHIVE.len()); }
    let map = (&raw mut MAP).cast::<u8>();
    for _ in 0..4 {
        let (mut size, mut key, mut stride, mut version) = (size_of_map(), 0, 0, 0);
        let status = unsafe { get_map(&mut size, map, &mut key, &mut stride, &mut version) };
        if status != 0 || stride < mem::size_of::<Descriptor>() || size % stride != 0 {
            serial(b"ZIYOU UEFI: memory map failed\n");
            return ERROR | 9;
        }
        let low = covered(map, size, stride, 0x1000, 0x10000);
        // Keep the allocated boot archive outside the kernel's physical pool.
        let end = covered(map, size, stride, 0x100000, 0x8000_0000).min(archive);
        if low < 0x10000 || end < 0x500000 {
            serial(b"ZIYOU UEFI: unavailable low/high memory "); hex(low); serial(b" "); hex(end); serial(b"\n");
            return ERROR | 9;
        }
        if unsafe { exit(image, key) } != 0 { continue; }
        // Firmware-owned boot-services memory is now reclaimable. The fixed low
        // addresses and contiguous high pool were checked against the final map.
        unsafe { asm!("cli", options(nomem, nostack)); }
        unsafe { ptr::copy_nonoverlapping(KERNEL.as_ptr(), 0x1000 as *mut u8, KERNEL.len()); }
        unsafe {
            (0x8000 as *mut u32).write_volatile(archive as u32);
            (0x8004 as *mut u32).write_volatile(ARCHIVE.len() as u32);
        }
        vga_mode_12();
        serial(b"ZIYOU UEFI: entering kernel\n");
        unsafe { zi_uefi_handoff(end as u32) }
    }
    serial(b"ZIYOU UEFI: ExitBootServices failed\n");
    ERROR | 2
}
const fn size_of_map() -> usize { 16384 * 8 }

// The desktop currently targets VGA-compatible adapters. Establish mode 12h
// explicitly because UEFI GOP does not promise the legacy VGA register state.
fn vga_mode_12() {
    unsafe {
        // Disable the Bochs/QEMU VBE linear framebuffer before using VGA.
        out_word(0x1ce, 4); out_word(0x1cf, 0);
        out(0x3c2, 0xe3);
        for (i, v) in [0x03, 0x01, 0x0f, 0x00, 0x06].into_iter().enumerate() {
            out(0x3c4, i as u8); out(0x3c5, v);
        }
        out(0x3d4, 0x11); out(0x3d5, 0x0e);
        let crtc = [0x5f,0x4f,0x50,0x82,0x54,0x80,0x0b,0x3e,0x00,0x40,0x00,0x00,0x00,0x00,0x00,0x00,0xea,0x8c,0xdf,0x28,0x00,0xe7,0x04,0xe3,0xff];
        for (i, v) in crtc.into_iter().enumerate() { out(0x3d4, i as u8); out(0x3d5, v); }
        for (i, v) in [0,0,0,0,0,0,5,0x0f,0xff].into_iter().enumerate() {
            out(0x3ce, i as u8); out(0x3cf, v);
        }
        for i in 0..21u8 {
            let _: u8;
            asm!("in al, dx", in("dx") 0x3dau16, out("al") _, options(nomem, nostack));
            out(0x3c0, i);
            out(0x3c0, match i { 0..=15 => i, 16 => 1, 18 => 0x0f, _ => 0 });
        }
        asm!("in al, dx", in("dx") 0x3dau16, out("al") _, options(nomem, nostack));
        out(0x3c0, 0x20);
    }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! { loop { unsafe { asm!("cli; hlt", options(nomem, nostack)) }; } }
