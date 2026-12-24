#![no_std]
#![no_main]

#[path = "../../boot_protocol.rs"]
mod protocol;

use core::{arch::asm, mem, panic::PanicInfo, ptr};
use protocol::{BootInfo, MAGIC, VERSION};

const KERNEL: &[u8] = include_bytes!(env!("ZI_NATIVE_KERNEL"));
const BOOT_KEY: &[u8; 32] = include_bytes!(concat!(env!("OUT_DIR"), "/boot-key.bin"));
const MANIFEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/boot-manifest.bin"));
const REQUIRE_SECURE_BOOT: bool = matches!(env!("ZI_BOOT_REQUIRE_SECURE").as_bytes(), b"1");
fn minimum_version() -> u64 { env!("ZI_BOOT_MIN_VERSION").parse().unwrap_or(u64::MAX) }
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
    table_count: usize,
    tables: *const ConfigurationTable,
}
#[repr(C)]
struct BootServices {
    header: Header,
    functions: [usize; 38],
}

const RNG_GUID: Guid = Guid { a: 0x3152bca5, b: 0xeade, c: 0x433d,
    d: [0x86, 0x2e, 0xc0, 0x1c, 0xdc, 0x29, 0x1f, 0x44] };
const GOP_GUID: Guid = Guid { a: 0x9042a9de, b: 0x23dc, c: 0x4a38,
    d: [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a] };
#[repr(C)]
struct GraphicsOutput { query: usize, set: usize, blt: usize, mode: *const GraphicsMode }
#[repr(C)]
struct GraphicsMode {
    max_mode: u32, mode: u32, info: *const GraphicsInfo, info_bytes: usize,
    framebuffer: u64, framebuffer_bytes: usize,
}
#[repr(C)]
struct GraphicsInfo { version: u32, width: u32, height: u32 }
#[repr(C)]
struct RngProtocol { get_info: usize, get_rng: usize }
type LocateProtocol = unsafe extern "efiapi" fn(*const Guid, *mut (), *mut *mut ()) -> usize;
type GetRng = unsafe extern "efiapi" fn(*mut RngProtocol, *const Guid, usize, *mut u8) -> usize;

/// Read the firmware's current graphics mode before boot services end.
unsafe fn display_size(boot: *const BootServices) -> (u32, u32) {
    unsafe {
        if (*boot).header.size < (mem::size_of::<Header>() + 38 * mem::size_of::<usize>()) as u32 {
            return (0, 0);
        }
        let address = (*boot).functions[37];
        if address == 0 { return (0, 0); }
        let locate: LocateProtocol = mem::transmute(address);
        let mut protocol: *mut () = ptr::null_mut();
        if locate(&GOP_GUID, ptr::null_mut(), &mut protocol) != 0 || protocol.is_null() {
            return (0, 0);
        }
        let mode = (*protocol.cast::<GraphicsOutput>()).mode;
        if mode.is_null() || (*mode).mode >= (*mode).max_mode
            || (*mode).info.is_null() || (*mode).info_bytes < mem::size_of::<GraphicsInfo>()
        { return (0, 0); }
        let info = &*(*mode).info;
        if (1..=16384).contains(&info.width) && (1..=16384).contains(&info.height) {
            (info.width, info.height)
        } else { (0, 0) }
    }
}

unsafe fn entropy(boot: *const BootServices) -> Option<[u8; 40]> {
    let mut bytes = [0u8; 40];
    if unsafe { (*boot).header.size } >= (mem::size_of::<Header>() + 38 * mem::size_of::<usize>()) as u32 {
        let address = unsafe { (*boot).functions[37] };
        if address != 0 {
            let locate: LocateProtocol = unsafe { mem::transmute(address) };
            let mut protocol: *mut () = ptr::null_mut();
            if unsafe { locate(&RNG_GUID, ptr::null_mut(), &mut protocol) } == 0 && !protocol.is_null() {
                let rng = protocol.cast::<RngProtocol>();
                let address = unsafe { (*rng).get_rng };
                if address != 0 {
                    let get: GetRng = unsafe { mem::transmute(address) };
                    if unsafe { get(rng, ptr::null(), bytes.len(), bytes.as_mut_ptr()) } == 0
                        && bytes.iter().any(|&b| b != 0) { return Some(bytes); }
                }
            }
        }
    }
    if core::arch::x86_64::__cpuid(1).ecx & (1 << 30) == 0 { return None; }
    let mut previous = None;
    for chunk in bytes.chunks_exact_mut(8) {
        let mut word: u64 = 0;
        let mut ok = 0u8;
        for _ in 0..10 {
            unsafe { asm!("rdrand {word}", "setc {ok}", word=out(reg) word, ok=out(reg_byte) ok, options(nostack)); }
            if ok != 0 && previous != Some(word) { break; }
            ok = 0;
        }
        if ok == 0 { zi_native_security::accounts::clear_secret(&mut bytes); return None; }
        previous = Some(word);
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    Some(bytes)
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid { a: u32, b: u16, c: u16, d: [u8; 8] }
#[repr(C)]
struct ConfigurationTable { guid: Guid, address: usize }
const ACPI_20: Guid = Guid { a: 0x8868e871, b: 0xe4f1, c: 0x11d3,
    d: [0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81] };
const ACPI_10: Guid = Guid { a: 0xeb9d2d30, b: 0x2d88, c: 0x11d3,
    d: [0x9a, 0x16, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d] };

unsafe fn acpi_rsdp(system: *const SystemTable) -> u64 {
    let (count, tables) = unsafe { ((*system).table_count, (*system).tables) };
    if count > 256 || tables.is_null() { return 0; }
    let mut fallback = 0;
    for i in 0..count {
        let entry = unsafe { &*tables.add(i) };
        if entry.guid == ACPI_20 && entry.address != 0 { return entry.address as u64; }
        if entry.guid == ACPI_10 { fallback = entry.address as u64; }
    }
    fallback
}
const GLOBAL_VARIABLE: Guid = Guid {
    a: 0x8be4df61, b: 0x93ca, c: 0x11d2, d: [0xaa, 0x0d, 0x00, 0xe0, 0x98, 0x03, 0x2b, 0x8c],
};
type GetVariable = unsafe extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut usize, *mut u8) -> usize;

// Production images require firmware Secure Boot in user mode.
unsafe fn secure_boot_enabled(system: *const SystemTable) -> bool {
    let runtime = unsafe { (*system).runtime };
    if runtime == 0 { return false; }
    let header = runtime as *const Header;
    if unsafe { (*header).signature } != 0x5652_4553_544e_5552
        || unsafe { (*header).size } < (mem::size_of::<Header>() + 7 * mem::size_of::<usize>()) as u32 {
        return false;
    }
    let address = unsafe { (runtime as *const u8).add(mem::size_of::<Header>() + 6 * mem::size_of::<usize>()).cast::<usize>().read() };
    if address == 0 { return false; }
    let get: GetVariable = unsafe { mem::transmute(address) };
    let secure = [83u16, 101, 99, 117, 114, 101, 66, 111, 111, 116, 0];
    let setup = [83u16, 101, 116, 117, 112, 77, 111, 100, 101, 0];
    for (name, expected) in [(secure.as_ptr(), 1u8), (setup.as_ptr(), 0u8)] {
        let (mut size, mut value, mut attributes) = (1usize, 0u8, 0u32);
        let status = unsafe { get(name, &GLOBAL_VARIABLE, &mut attributes, &mut size, &mut value) };
        if status != 0 || size != 1 || value != expected { return false; }
    }
    true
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

/// Select a 2 MiB aligned kernel location from conventional memory below 4 GiB.
unsafe fn randomized_base(alloc: Allocate, get_map: GetMap, map: usize, pages: usize, random: u64) -> Option<usize> {
    const ALIGN: u64 = 2 * 1024 * 1024;
    let (mut bytes, mut key, mut stride, mut version) = (MAP_BYTES, 0, 0, 0);
    if unsafe { get_map(&mut bytes, map as *mut u8, &mut key, &mut stride, &mut version) } != 0
        || bytes > MAP_BYTES || stride < mem::size_of::<protocol::MemoryDescriptor>() || bytes % stride != 0 {
        return None;
    }
    let size = (pages as u64).checked_mul(PAGE as u64)?;
    let slots = |d: protocol::MemoryDescriptor| -> Option<(u64, u64)> {
        if d.kind != 7 || d.attributes & (1 << 63) != 0 { return None; }
        let first = d.physical.max(0x100_0000).checked_add(ALIGN - 1)? & !(ALIGN - 1);
        let end = d.physical.checked_add(d.pages.checked_mul(PAGE as u64)?)?.min(0x1_0000_0000);
        let last = end.checked_sub(size)?;
        if first > last { return None; }
        Some((first, (last - first) / ALIGN + 1))
    };
    let descriptor = |offset: usize| unsafe {
        ptr::read_unaligned((map as *const u8).add(offset).cast::<protocol::MemoryDescriptor>())
    };
    let mut total = 0u64;
    for off in (0..bytes).step_by(stride) {
        if let Some((_, n)) = slots(descriptor(off)) { total = total.checked_add(n)?; }
    }
    if total == 0 { return None; }
    let mut index = random % total;
    for off in (0..bytes).step_by(stride) {
        if let Some((first, n)) = slots(descriptor(off)) {
            if index < n {
                let mut address = first + index * ALIGN;
                // AllocateAddress, EfiLoaderData.
                return (unsafe { alloc(2, 2, pages, &mut address) } == 0).then_some(address as usize);
            }
            index -= n;
        }
    }
    None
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
    // Read the embedded trust data at runtime. LTO can otherwise substitute
    // constants into verification code and leave an unused manifest in the PE.
    let mut manifest = [0u8; zi_native_security::MANIFEST_BYTES];
    let mut key = [0u8; 32];
    for (i, byte) in manifest.iter_mut().enumerate() {
        *byte = unsafe { ptr::read_volatile(MANIFEST.as_ptr().add(i)) };
    }
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = unsafe { ptr::read_volatile(BOOT_KEY.as_ptr().add(i)) };
    }
    if !zi_native_security::verify_artifact(KERNEL, &manifest, &key,
        zi_native_security::KERNEL, minimum_version()) {
        serial(b"ZIYOU native loader: kernel authentication failed\n");
        return ERROR | 26;
    }
    serial(b"ZIYOU native loader: kernel signature verified\n");
    if system.is_null() || unsafe { (*system).header.signature } != 0x5453_5953_2049_4249 {
        return ERROR | 2;
    }
    if REQUIRE_SECURE_BOOT && !unsafe { secure_boot_enabled(system) } {
        serial(b"ZIYOU native loader: firmware Secure Boot required\n");
        return ERROR | 26;
    }
    let boot = unsafe { (*system).boot };
    if boot.is_null() || unsafe { (*boot).header.signature } != 0x5652_4553_544f_4f42 {
        return ERROR | 2;
    }
    let acpi_rsdp = unsafe { acpi_rsdp(system) };
    let (display_width, display_height) = unsafe { display_size(boot) };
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
    let Some(map) = (unsafe { allocate(alloc, MAP_BYTES / PAGE) }) else {
        return ERROR | 9;
    };
    let material = unsafe { entropy(boot) };
    let has_entropy = material.is_some();
    let mut material = material.unwrap_or([0; 40]);
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&material[..32]);
    let choice = u64::from_le_bytes(material[32..].try_into().unwrap());
    zi_native_security::accounts::clear_secret(&mut material);
    let random_base = if has_entropy { unsafe { randomized_base(alloc, get_map, map, elf.size / PAGE, choice) } } else { None };
    if REQUIRE_SECURE_BOOT && (!has_entropy || random_base.is_none()) {
        zi_native_security::accounts::clear_secret(&mut seed);
        serial(b"ZIYOU native loader: trusted entropy and randomized kernel required\n");
        return ERROR | 26;
    }
    let Some(base) = random_base.or_else(|| unsafe { allocate(alloc, elf.size / PAGE) }) else {
        return ERROR | 9;
    };
    serial(if random_base.is_some() { b"ZIYOU native loader: kernel randomized\n" }
        else { b"ZIYOU native loader: development fixed kernel placement\n" });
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
                flags: if has_entropy { protocol::HAS_ENTROPY } else { 0 }
                    | if random_base.is_some() { protocol::RANDOMIZED_KERNEL } else { 0 },
                entropy: seed,
                acpi_rsdp,
                display_width,
                display_height,
            });
        }
        if unsafe { exit(image, key) } == 0 {
            zi_native_security::accounts::clear_secret(&mut seed);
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
