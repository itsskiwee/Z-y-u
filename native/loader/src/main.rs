#![no_std]
#![no_main]

#[path = "../../boot_protocol.rs"]
mod protocol;

use core::{arch::asm, mem, panic::PanicInfo, ptr};
use protocol::{BootInfo, MAGIC, VERSION};

const KERNEL: &[u8] = include_bytes!(env!("ZI_NATIVE_KERNEL"));
const PAGE: usize = 4096;
const ERROR: usize = 1 << 63;
const MAP_BYTES: usize = 64 * 1024;
const MAX_IMAGE: usize = 64 * 1024 * 1024;

#[repr(C)]
struct Header {
    signature: u64,
    revision: u32,
    size: u32,
    crc: u32,
    reserved: u32,
}
#[repr(C)]
struct SystemTable {
    header: Header,
    vendor: usize,
    revision: u32,
    input_handle: usize,
    input: usize,
    output_handle: usize,
    output: usize,
    error_handle: usize,
    error: usize,
    runtime: usize,
    boot: *const BootServices,
}
#[repr(C)]
struct BootServices {
    header: Header,
    functions: [usize; 27],
}
type Allocate = unsafe extern "efiapi" fn(u32, u32, usize, *mut u64) -> usize;
type GetMap =
    unsafe extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> usize;
type Exit = unsafe extern "efiapi" fn(usize, usize) -> usize;

fn out(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}
fn serial(message: &[u8]) {
    out(0x3fb, 0x80);
    out(0x3f8, 1);
    out(0x3f9, 0);
    out(0x3fb, 3);
    out(0x3fa, 7);
    out(0x3fc, 3);
    for &byte in message {
        out(0x3f8, byte);
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        data.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}
fn usize_at(data: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u64_at(data, at)?).ok()
}

struct Segment {
    kind: u32,
    flags: u32,
    offset: usize,
    address: usize,
    file: usize,
    memory: usize,
}
struct Elf {
    entry: usize,
    size: usize,
    segments: [Segment; 16],
    count: usize,
}

// Accept only a bounded, little-endian x86-64 position-independent kernel.
fn inspect(data: &[u8]) -> Option<Elf> {
    if data.get(..6)? != b"\x7fELF\x02\x01"
        || u16_at(data, 16)? != 3
        || u16_at(data, 18)? != 62
        || u16_at(data, 54)? != 56
    {
        return None;
    }
    let entry = usize_at(data, 24)?;
    let start = usize_at(data, 32)?;
    let count = usize::from(u16_at(data, 56)?);
    if count == 0 || count > 16 {
        return None;
    }
    let mut elf = Elf {
        entry,
        size: 0,
        count,
        segments: core::array::from_fn(|_| Segment {
            kind: 0,
            flags: 0,
            offset: 0,
            address: 0,
            file: 0,
            memory: 0,
        }),
    };
    let mut entry_ok = false;
    for i in 0..count {
        let p = start.checked_add(i.checked_mul(56)?)?;
        let segment = Segment {
            kind: u32_at(data, p)?,
            flags: u32_at(data, p + 4)?,
            offset: usize_at(data, p + 8)?,
            address: usize_at(data, p + 16)?,
            file: usize_at(data, p + 32)?,
            memory: usize_at(data, p + 40)?,
        };
        if segment.kind == 3 {
            return None;
        } // no interpreter
        if segment.kind == 1 {
            let end = segment.address.checked_add(segment.memory)?;
            if segment.file > segment.memory
                || segment.offset.checked_add(segment.file)? > data.len()
                || segment.address < PAGE
                || end > MAX_IMAGE
                || segment.flags & 3 == 3
            {
                return None;
            }
            for previous in &elf.segments[..i] {
                if previous.kind == 1
                    && segment.address < previous.address + previous.memory
                    && previous.address < end
                {
                    return None;
                }
            }
            if segment.flags & 1 != 0 && (segment.address..end).contains(&entry) {
                entry_ok = true;
            }
            elf.size = elf.size.max(end);
        }
        elf.segments[i] = segment;
    }
    if !entry_ok || elf.size == 0 {
        return None;
    }
    elf.size = elf.size.checked_add(PAGE - 1)? & !(PAGE - 1);
    Some(elf)
}

// The kernel link uses RELA relative relocations only. Reject anything else.
unsafe fn load(elf: &Elf, base: usize) -> Option<()> {
    unsafe {
        ptr::write_bytes(base as *mut u8, 0, elf.size);
    }
    for s in &elf.segments[..elf.count] {
        if s.kind == 1 {
            unsafe {
                ptr::copy_nonoverlapping(
                    KERNEL.as_ptr().add(s.offset),
                    (base + s.address) as *mut u8,
                    s.file,
                );
            }
        }
    }
    let Some(dynamic) = elf.segments[..elf.count].iter().find(|s| s.kind == 2) else {
        return Some(());
    };
    if dynamic.address.checked_add(dynamic.memory)? > elf.size || dynamic.memory % 16 != 0 {
        return None;
    }
    let (mut rela, mut size, mut stride) = (0usize, 0usize, 24usize);
    let mut terminated = false;
    for off in (0..dynamic.memory).step_by(16) {
        let at = base.checked_add(dynamic.address + off)?;
        let tag = unsafe { ptr::read_unaligned(at as *const u64) };
        let value = unsafe { ptr::read_unaligned((at + 8) as *const u64) } as usize;
        match tag {
            0 => {
                terminated = true;
                break;
            }
            7 => rela = value,
            8 => size = value,
            9 => stride = value,
            17 | 18 | 23 if value != 0 => return None,
            _ => {}
        }
    }
    if !terminated || stride != 24 || size % stride != 0 || rela.checked_add(size)? > elf.size {
        return None;
    }
    for off in (0..size).step_by(stride) {
        let at = base + rela + off;
        let target = unsafe { ptr::read_unaligned(at as *const u64) } as usize;
        let info = unsafe { ptr::read_unaligned((at + 8) as *const u64) };
        let addend = unsafe { ptr::read_unaligned((at + 16) as *const i64) };
        if info != 8 || target.checked_add(8)? > elf.size {
            return None;
        }
        let value = (base as u64).checked_add_signed(addend)?;
        unsafe {
            ptr::write_unaligned((base + target) as *mut u64, value);
        }
    }
    Some(())
}

unsafe fn allocate(alloc: Allocate, pages: usize) -> Option<usize> {
    let mut address = 0xffff_ffffu64;
    // AllocateMaxAddress, EfiLoaderData. The kernel initially maps the first 4 GiB.
    if unsafe { alloc(1, 2, pages, &mut address) } != 0 {
        None
    } else {
        Some(address as usize)
    }
}

unsafe fn enter(entry: usize, stack_top: usize, info: usize) -> ! {
    unsafe {
        asm!("cli", "mov rsp, rcx", "xor rbp, rbp", "call rax", "2: hlt", "jmp 2b",
        in("rcx") stack_top, in("rdi") info, in("rax") entry, options(noreturn));
    }
}

#[unsafe(no_mangle)]
unsafe extern "efiapi" fn efi_main(image: usize, system: *const SystemTable) -> usize {
    serial(b"ZIYOU native loader: starting\n");
    if system.is_null() || unsafe { (*system).header.signature } != 0x5453_5953_2049_4249 {
        return ERROR | 2;
    }
    let boot = unsafe { (*system).boot };
    if boot.is_null() || unsafe { (*boot).header.signature } != 0x5652_4553_544f_4f42 {
        return ERROR | 2;
    }
    let (alloc, get_map, exit): (Allocate, GetMap, Exit) = unsafe {
        (
            mem::transmute((*boot).functions[2]),
            mem::transmute((*boot).functions[4]),
            mem::transmute((*boot).functions[26]),
        )
    };
    let Some(elf) = inspect(KERNEL) else {
        serial(b"invalid native ELF\n");
        return ERROR | 2;
    };
    let Some(base) = (unsafe { allocate(alloc, elf.size / PAGE) }) else {
        return ERROR | 9;
    };
    let Some(map) = (unsafe { allocate(alloc, MAP_BYTES / PAGE) }) else {
        return ERROR | 9;
    };
    let Some(info) = (unsafe { allocate(alloc, 1) }) else {
        return ERROR | 9;
    };
    let Some(stack) = (unsafe { allocate(alloc, 9) }) else {
        return ERROR | 9;
    };
    if unsafe { load(&elf, base) }.is_none() {
        serial(b"native ELF relocation failed\n");
        return ERROR | 2;
    }
    for _ in 0..4 {
        let (mut bytes, mut key, mut stride, mut version) = (MAP_BYTES, 0, 0, 0);
        let status = unsafe {
            get_map(
                &mut bytes,
                map as *mut u8,
                &mut key,
                &mut stride,
                &mut version,
            )
        };
        if status != 0
            || stride < mem::size_of::<protocol::MemoryDescriptor>()
            || bytes > MAP_BYTES
            || bytes % stride != 0
        {
            serial(b"native memory map failed\n");
            return ERROR | 9;
        }
        unsafe {
            (info as *mut BootInfo).write(BootInfo {
                magic: MAGIC,
                version: VERSION,
                memory_map: map as u64,
                map_bytes: bytes as u64,
                descriptor_bytes: stride as u64,
                kernel_base: base as u64,
                kernel_bytes: elf.size as u64,
                stack_guard: stack as u64,
                stack_bytes: (9 * PAGE) as u64,
            });
        }
        if unsafe { exit(image, key) } == 0 {
            unsafe {
                enter(base + elf.entry, stack + 9 * PAGE, info);
            }
        }
    }
    serial(b"native ExitBootServices failed\n");
    ERROR | 2
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    serial(b"native loader panic\n");
    loop {
        unsafe {
            asm!("cli; hlt", options(nomem, nostack));
        }
    }
}
