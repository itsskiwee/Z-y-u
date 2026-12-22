#![no_std]
#![no_main]

const _: &str = include_str!("../linker.ld");

mod ahci;
mod clock;
mod fpu;
mod interrupts;
mod nvme;
mod paging;
mod pci;
mod storage_io;

use core::{
    arch::{
        asm, global_asm,
        x86_64::{__cpuid, __cpuid_count, _rdtsc},
    },
    panic::PanicInfo,
    ptr,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use zi_native_kernel::{
    abi,
    elf::Image,
    frames::Frames,
    protocol::{BootInfo, MAGIC, MemoryDescriptor, VERSION},
    slab::Slab,
};

const INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/init.elf"));
const APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.elf"));

global_asm!(include_str!("interrupts.S"));

// The initial address space maps 4 GiB. Only firmware conventional memory is
// handed to this allocator, which excludes the kernel, loader stack and map.
static mut FRAMES: Frames<16384> = Frames::new();
static mut SLAB: Slab<128> = Slab::new();
static TICKS: AtomicU64 = AtomicU64::new(0);
static DONE: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static WORK: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static USER_DONE: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static USER_STATUS: [AtomicU64; 2] = [AtomicU64::new(u64::MAX), AtomicU64::new(u64::MAX)];
static DEMAND_FAULTS: AtomicU64 = AtomicU64::new(0);
static COW_FAULTS: AtomicU64 = AtomicU64::new(0);
static ANONYMOUS_FAULTS: AtomicU64 = AtomicU64::new(0);
static IMAGE_COW_FAULTS: AtomicU64 = AtomicU64::new(0);

const STACK_BYTES: usize = 16 * 1024;
#[repr(C, align(4096))]
struct Stack {
    guard: [u8; 4096],
    data: [u8; STACK_BYTES],
}
impl Stack {
    const fn new() -> Self {
        Self {
            guard: [0; 4096],
            data: [0; STACK_BYTES],
        }
    }
}
static mut STACKS: [Stack; 2] = [Stack::new(), Stack::new()];
static mut USER_KERNEL_STACK: [Stack; 2] = [Stack::new(), Stack::new()];
static mut EMERGENCY_STACK: Stack = Stack::new();
// Each process owns at most 272 pages, including its image, stack and faults.
const PAGE_BUDGET: usize = 272;
struct Owned {
    pages: [u64; PAGE_BUDGET],
    count: usize,
    limit: usize,
    pressure: bool,
    events: u64,
}
const EMPTY_OWNED: Owned = Owned {
    pages: [0; PAGE_BUDGET],
    count: 0,
    limit: PAGE_BUDGET,
    pressure: false,
    events: 0,
};
static mut OWNED: [Owned; 2] = [EMPTY_OWNED; 2];
static mut RESERVED: [[bool; abi::MAX_ANONYMOUS_PAGES]; 2] = [[false; abi::MAX_ANONYMOUS_PAGES]; 2];
#[derive(Clone, Copy)]
struct FilePage {
    handle: u64,
    offset: u32,
}
const NO_FILE: FilePage = FilePage {
    handle: 0,
    offset: 0,
};
static mut FILE_PAGES: [[FilePage; abi::MAX_ANONYMOUS_PAGES]; 2] =
    [[NO_FILE; abi::MAX_ANONYMOUS_PAGES]; 2];
static mut MAILBOX: [Option<u64>; 2] = [None; 2];
static mut CONFORMANCE: bool = true;
static mut SHARED_THREAD: bool = false;
static mut THREAD_PAGES: Option<u64> = None;
#[derive(Clone, Copy)]
struct Thread {
    frame: usize,
}
static mut THREADS: [Thread; 5] = [Thread { frame: 0 }; 5];
static mut CURRENT: usize = 0;
static mut INTERVAL: u64 = 1;
#[derive(Clone, Copy)]
struct Probe {
    address: u64,
    resume: u64,
    error: u64,
}
static mut PROBE: Probe = Probe {
    address: 0,
    resume: 0,
    error: 0,
};
// Its first byte would return immediately if execution were permitted.
static mut NON_EXECUTABLE: u8 = 0xc3;

unsafe extern "C" {
    static __text_start: u8;
    static probe_write_resume: u8;
    static probe_read_resume: u8;
    static probe_execute_resume: u8;
    fn probe_write(address: u64) -> u64;
    fn probe_read(address: u64) -> u64;
    fn probe_execute(address: u64) -> u64;
}

// Interrupts are disabled while the probes run. Unexpected faults remain fatal.
unsafe fn protection_tests(guard: u64) -> bool {
    let tests = [
        (
            ptr::addr_of!(__text_start) as u64,
            ptr::addr_of!(probe_write_resume) as u64,
            3,
            probe_write as *const () as usize,
        ),
        (
            guard,
            ptr::addr_of!(probe_read_resume) as u64,
            0,
            probe_read as *const () as usize,
        ),
        (
            ptr::addr_of_mut!(NON_EXECUTABLE) as u64,
            ptr::addr_of!(probe_execute_resume) as u64,
            17,
            probe_execute as *const () as usize,
        ),
    ];
    for (address, resume, error, function) in tests {
        unsafe {
            (&raw mut PROBE).write_volatile(Probe {
                address,
                resume,
                error,
            });
        }
        let probe: unsafe extern "C" fn(u64) -> u64 = unsafe { core::mem::transmute(function) };
        if unsafe { probe(address) } != 1 {
            return false;
        }
    }
    true
}

#[unsafe(no_mangle)]
extern "C" fn native_page_fault(frame: *mut u64) -> usize {
    let address: u64;
    unsafe {
        asm!("mov {}, cr2", out(reg) address, options(nomem, nostack));
    }
    let probe = unsafe { (&raw const PROBE).read_volatile() };
    let error = unsafe { *frame.add(1) };
    let current = unsafe { *(&raw const CURRENT) };
    if error & 4 != 0 && (3..5).contains(&current) {
        let process = unsafe { space(current - 3) };
        let page = address & !4095;
        let conformance = unsafe { *(&raw const CONFORMANCE) };
        let file = file_page(process, page);
        if let Some(mapping) =
            file.filter(|_| error & 0x1f == 4 && paging::user_page(process, page).is_none())
        {
            if let Some(physical) = unsafe { allocate_user(process, 1) } {
                unsafe {
                    ptr::write_bytes(physical as *mut u8, 0, 4096);
                    let buffer = core::slice::from_raw_parts_mut(physical as *mut u8, 4096);
                    if storage_io::read_at(process, mapping.handle, mapping.offset, buffer)
                        .is_some()
                        && paging::file_page(process, page, physical)
                    {
                        return 0;
                    }
                }
            }
            return unsafe { abort_user(14, frame as usize) };
        }
        let anonymous = file.is_none()
            && anonymous_reserved(process, page)
            && matches!(error & 0x1f, 4 | 6)
            && paging::user_page(process, page).is_none();
        let demand = conformance
            && page == paging::USER_DEMAND
            && error & 0x1f == 6
            && paging::user_page(process, page).is_none();
        let cow = conformance
            && matches!(page, paging::USER_COW_A | paging::USER_COW_B)
            && error & 0x1f == 7;
        let image_cow = error & 0x1f == 7 && paging::image_cow(process, page);
        if anonymous || demand || cow || image_cow {
            if let Some(physical) = unsafe { allocate_user(process, 1) } {
                unsafe {
                    if anonymous || demand {
                        ptr::write_bytes(physical as *mut u8, 0, 4096);
                    } else if let Some(source) = paging::user_page(process, page) {
                        ptr::copy_nonoverlapping(source as *const u8, physical as *mut u8, 4096);
                    } else {
                        native_fault(frame);
                    }
                    let mapped = if image_cow {
                        paging::replace_image_cow(process, page, physical)
                    } else if anonymous {
                        paging::anonymous_page(process, page, Some(physical))
                    } else {
                        paging::replace_user_page(process, page, physical)
                    };
                    if mapped {
                        if image_cow {
                            IMAGE_COW_FAULTS.fetch_add(1, Ordering::Relaxed);
                        } else if anonymous {
                            ANONYMOUS_FAULTS.fetch_add(1, Ordering::Relaxed);
                        } else if demand {
                            DEMAND_FAULTS.fetch_add(1, Ordering::Relaxed);
                        } else {
                            COW_FAULTS.fetch_add(1, Ordering::Relaxed);
                        }
                        return 0;
                    }
                }
            }
        }
    }
    if probe.resume != 0 && address == probe.address && error & 0x1f == probe.error {
        unsafe {
            (&raw mut PROBE).write_volatile(Probe {
                address: 0,
                resume: 0,
                error: 0,
            });
            frame.add(2).write(probe.resume);
        }
        0
    } else if error & 4 != 0 && (3..5).contains(&current) {
        unsafe { abort_user(14, frame as usize) }
    } else {
        native_fault(frame);
    }
}

unsafe fn space(slot: usize) -> usize {
    if slot == 1 && unsafe { (&raw const SHARED_THREAD).read() } {
        0
    } else {
        slot
    }
}

unsafe fn stop_shared_thread(status: u64) {
    unsafe {
        if let Some(base) = (&raw const THREAD_PAGES).read() {
            (&raw mut THREAD_PAGES).write(None);
            if !paging::thread_stack(0, None) {
                fatal(b"thread stack unmap failed");
            }
            let owned = &mut (*(&raw mut OWNED))[0];
            for page in 0..4 {
                let address = base + page * 4096;
                let Some(i) = owned.pages[..owned.count]
                    .iter()
                    .position(|&p| p == address)
                else {
                    fatal(b"thread stack ownership mismatch");
                };
                owned.count -= 1;
                owned.pages[i] = owned.pages[owned.count];
            }
            if !(&mut *(&raw mut FRAMES)).release(base, 4) {
                fatal(b"thread stack release failed");
            }
            update_pressure(owned);
        }
        USER_STATUS[1].store(status, Ordering::Release);
        USER_DONE[1].store(true, Ordering::Release);
    }
}

unsafe fn finish_user(slot: usize, status: u64) {
    unsafe {
        let shared = (&raw const SHARED_THREAD).read();
        if shared && slot == 1 {
            stop_shared_thread(status);
            return;
        }
        if shared && slot == 0 {
            stop_shared_thread(0);
            (&raw mut SHARED_THREAD).write(false);
        }
        storage_io::close_all(slot);
        USER_STATUS[slot].store(status, Ordering::Release);
        USER_DONE[slot].store(true, Ordering::Release);
    }
}

unsafe fn create_thread(entry: u64, argument: u64) -> Option<u64> {
    unsafe {
        if (&raw const SHARED_THREAD).read()
            || !USER_DONE[1].load(Ordering::Acquire)
            || !paging::user_executable(0, entry)
        {
            return None;
        }
        let stack = allocate_user(0, 4)?;
        if !paging::thread_stack(0, Some(stack)) {
            fatal(b"thread stack map failed");
        }
        ptr::write_bytes(stack as *mut u8, 0, 4 * 4096);
        let top = paging::THREAD_STACK + 4 * 4096;
        let frame = (kernel_stack(1) as usize - 20 * 8) as *mut u64;
        ptr::write_bytes(frame, 0, 20);
        frame.add(8).write(argument);
        frame.add(15).write(entry);
        frame.add(16).write(0x23);
        frame.add(17).write(0x202);
        frame.add(18).write(top - 8);
        frame.add(19).write(0x1b);
        (&raw mut THREADS).cast::<Thread>().add(4).write(Thread {
            frame: frame as usize,
        });
        fpu::reset(4);
        (&raw mut THREAD_PAGES).write(Some(stack));
        (&raw mut SHARED_THREAD).write(true);
        USER_STATUS[1].store(u64::MAX, Ordering::Release);
        USER_DONE[1].store(false, Ordering::Release);
        Some(2)
    }
}

unsafe fn abort_user(vector: u64, frame: usize) -> usize {
    unsafe {
        let current = *(&raw const CURRENT);
        if !(3..5).contains(&current) {
            fatal(b"invalid user fault");
        }
        finish_user(current - 3, 0x100 + vector);
        schedule(frame)
    }
}

#[unsafe(no_mangle)]
extern "C" fn native_exception(frame: *const u64) -> usize {
    let (vector, cs) = unsafe { (*frame, *frame.add(3)) };
    if cs & 3 == 3 {
        unsafe { abort_user(vector, frame as usize) }
    } else {
        native_fault(frame)
    }
}

// All callers run before interrupts are enabled or inside an interrupt gate.
unsafe fn allocate_user(process: usize, pages: usize) -> Option<u64> {
    unsafe {
        let owned = (&raw mut OWNED).cast::<Owned>().add(process);
        if pages == 0 || pages > (*owned).limit - (*owned).count {
            (*owned).events |= abi::MEMORY_ALLOCATION_FAILED;
            return None;
        }
        let Some(base) = (&mut *(&raw mut FRAMES)).allocate(pages, 1) else {
            (*owned).events |= abi::MEMORY_ALLOCATION_FAILED;
            return None;
        };
        for page in 0..pages {
            (*owned).pages[(*owned).count] = base + page as u64 * 4096;
            (*owned).count += 1;
        }
        update_pressure(&mut *owned);
        if (&*(&raw const FRAMES)).free_pages() < 256 {
            (*owned).events |= abi::MEMORY_SYSTEM_LOW;
        }
        Some(base)
    }
}

fn update_pressure(owned: &mut Owned) {
    let active = owned.limit != 0 && owned.count >= owned.limit - owned.limit / 4;
    if active && !owned.pressure {
        owned.events |= abi::MEMORY_PRESSURE;
    }
    owned.pressure = active;
}

/// Allocate kernel objects from size classes. Call only with interrupts off.
unsafe fn allocate_slab<T>() -> Option<*mut T> {
    unsafe {
        let slab = &mut *(&raw mut SLAB);
        slab.allocate(
            core::mem::size_of::<T>(),
            core::mem::align_of::<T>(),
            || (&mut *(&raw mut FRAMES)).allocate(1, 1),
        )
        .map(|p| p as *mut T)
    }
}

/// Return an object after its value has been moved out or dropped.
unsafe fn release_slab<T>(ptr: *mut T) {
    unsafe {
        if !(&mut *(&raw mut SLAB)).release(ptr as u64, |p| (&mut *(&raw mut FRAMES)).release(p, 1))
        {
            fatal(b"invalid kernel slab release");
        }
    }
}

fn anonymous_reserved(process: usize, page: u64) -> bool {
    if !(paging::ANONYMOUS_START..paging::ANONYMOUS_END).contains(&page) {
        return false;
    }
    let slot = ((page - paging::ANONYMOUS_START) / 4096) as usize;
    unsafe { (*(&raw const RESERVED))[process][slot] }
}

fn file_page(process: usize, page: u64) -> Option<FilePage> {
    if !(paging::ANONYMOUS_START..paging::ANONYMOUS_END).contains(&page) {
        return None;
    }
    let slot = ((page - paging::ANONYMOUS_START) / 4096) as usize;
    let mapping = unsafe { (*(&raw const FILE_PAGES))[process][slot] };
    (mapping.handle != 0).then_some(mapping)
}

unsafe fn reserve_file(process: usize, handle: u64, pages: u64, offset: u64) -> Option<u64> {
    let size = unsafe { storage_io::mapping_size(process, handle)? };
    if offset & 4095 != 0 || offset >= size || pages == 0 || pages > (size - offset).div_ceil(4096)
    {
        return None;
    }
    let address = unsafe { reserve_anonymous(process, pages)? };
    let first = ((address - paging::ANONYMOUS_START) / 4096) as usize;
    unsafe {
        for i in 0..pages as usize {
            (*(&raw mut FILE_PAGES))[process][first + i] = FilePage {
                handle,
                offset: (offset + i as u64 * 4096) as u32,
            };
        }
    }
    Some(address)
}

fn file_is_mapped(process: usize, handle: u64) -> bool {
    handle != 0
        && unsafe {
            (*(&raw const FILE_PAGES))[process]
                .iter()
                .any(|p| p.handle == handle)
        }
}

// These operations run in an interrupt gate on the single active CPU.
unsafe fn reserve_anonymous(process: usize, pages: u64) -> Option<u64> {
    let pages = usize::try_from(pages).ok()?;
    if pages == 0 || pages > abi::MAX_ANONYMOUS_PAGES {
        return None;
    }
    unsafe {
        let slots = &mut (*(&raw mut RESERVED))[process];
        let first = slots
            .windows(pages)
            .position(|window| window.iter().all(|&used| !used))?;
        slots[first..first + pages].fill(true);
        Some(paging::ANONYMOUS_START + first as u64 * 4096)
    }
}

unsafe fn release_anonymous(process: usize, address: u64, pages: u64) -> bool {
    let Ok(pages) = usize::try_from(pages) else {
        return false;
    };
    if pages == 0
        || pages > abi::MAX_ANONYMOUS_PAGES
        || address & 4095 != 0
        || address < paging::ANONYMOUS_START
    {
        return false;
    }
    let first = ((address - paging::ANONYMOUS_START) / 4096) as usize;
    let Some(end) = first.checked_add(pages) else {
        return false;
    };
    if end > abi::MAX_ANONYMOUS_PAGES {
        return false;
    }
    unsafe {
        let slots = &mut (*(&raw mut RESERVED))[process];
        if !slots[first..end].iter().all(|&used| used) {
            return false;
        }
        let owned = &mut (*(&raw mut OWNED))[process];
        for slot in first..end {
            let page = paging::ANONYMOUS_START + slot as u64 * 4096;
            if let Some(physical) = paging::user_page(process, page) {
                let Some(i) = owned.pages[..owned.count]
                    .iter()
                    .position(|&p| p == physical)
                else {
                    fatal(b"anonymous page ownership mismatch");
                };
                if !paging::anonymous_page(process, page, None)
                    || !(&mut *(&raw mut FRAMES)).release(physical, 1)
                {
                    fatal(b"anonymous page release failed");
                }
                owned.count -= 1;
                owned.pages[i] = owned.pages[owned.count];
            }
            (*(&raw mut FILE_PAGES))[process][slot] = NO_FILE;
        }
        slots[first..end].fill(false);
        update_pressure(owned);
    }
    true
}

unsafe fn release_users() -> bool {
    unsafe {
        for process in 0..2 {
            paging::destroy_user(process);
            (*(&raw mut RESERVED))[process].fill(false);
            (*(&raw mut FILE_PAGES))[process].fill(NO_FILE);
            let owned = (&raw mut OWNED).cast::<Owned>().add(process);
            for page in 0..(*owned).count {
                if !(&mut *(&raw mut FRAMES)).release((*owned).pages[page], 1) {
                    return false;
                }
            }
            owned.write(Owned {
                pages: [0; PAGE_BUDGET],
                ..EMPTY_OWNED
            });
        }
    }
    true
}

unsafe fn kernel_stack(process: usize) -> u64 {
    unsafe {
        ptr::addr_of_mut!((*(&raw mut USER_KERNEL_STACK))[process].data) as u64 + STACK_BYTES as u64
    }
}

unsafe fn guards(loader: u64) -> [u64; 6] {
    unsafe {
        [
            loader,
            ptr::addr_of!((*(&raw const STACKS))[0].guard) as u64,
            ptr::addr_of!((*(&raw const STACKS))[1].guard) as u64,
            ptr::addr_of!((*(&raw const USER_KERNEL_STACK))[0].guard) as u64,
            ptr::addr_of!((*(&raw const USER_KERNEL_STACK))[1].guard) as u64,
            ptr::addr_of!((*(&raw const EMERGENCY_STACK)).guard) as u64,
        ]
    }
}

unsafe fn initialize_user(bytes: &[u8], count: usize, conformance: bool) -> bool {
    let Some(image) = Image::parse(bytes) else {
        return false;
    };
    if !(1..=2).contains(&count) {
        return false;
    }
    let shared = if conformance {
        unsafe { allocate_user(0, 1) }
    } else {
        Some(0)
    };
    let Some(shared) = shared else {
        return false;
    };
    let mut shared_image = [0u64; 256];
    if conformance {
        unsafe {
            ptr::write_bytes(shared as *mut u8, 0, 4096);
            (shared as *mut u64).write(0x1234);
        }
    }
    for process in 0..count {
        unsafe {
            fpu::reset(3 + process);
        }
        let Some(stack) = (unsafe { allocate_user(process, 4) }) else {
            return false;
        };
        unsafe {
            ptr::write_bytes(stack as *mut u8, 0, 4 * 4096);
            paging::install_user(process, stack, shared);
            for segment in &image.segments[..image.count] {
                let contents = image.contents(segment);
                for page in 0..segment.memory_bytes.div_ceil(4096) {
                    let offset = page as usize * 4096;
                    let address = segment.address + page * 4096;
                    let slot = ((address - paging::USER_BASE) / 4096) as usize;
                    let shared = !segment.writable || count > 1;
                    let physical = if process == 1 && shared {
                        shared_image[slot]
                    } else {
                        let Some(physical) = allocate_user(process, 1) else {
                            return false;
                        };
                        ptr::write_bytes(physical as *mut u8, 0, 4096);
                        if offset < contents.len() {
                            let count = (contents.len() - offset).min(4096);
                            ptr::copy_nonoverlapping(
                                contents.as_ptr().add(offset),
                                physical as *mut u8,
                                count,
                            );
                        }
                        if shared {
                            shared_image[slot] = physical;
                        }
                        physical
                    };
                    if physical == 0
                        || !paging::map_image_page(
                            process,
                            address,
                            physical,
                            segment.writable,
                            segment.executable,
                            segment.writable && count > 1,
                        )
                    {
                        return false;
                    }
                }
            }
            let frame = (kernel_stack(process) as usize - 20 * 8) as *mut u64;
            for n in 0..20 {
                frame.add(n).write(0);
            }
            frame.add(15).write(image.entry);
            frame.add(16).write(0x23);
            frame.add(17).write(0x202);
            frame.add(18).write(paging::USER_STACK_TOP - 8);
            frame.add(19).write(0x1b);
            (&raw mut THREADS)
                .cast::<Thread>()
                .add(3 + process)
                .write(Thread {
                    frame: frame as usize,
                });
        }
    }
    true
}

unsafe fn schedule(frame: usize) -> usize {
    unsafe {
        let current = *(&raw const CURRENT);
        (*(&raw mut THREADS).cast::<Thread>().add(current)).frame = frame;
        let mut next = current;
        for _ in 0..5 {
            next = (next + 1) % 5;
            let ready = match next {
                0 => true,
                1 | 2 => !DONE[next - 1].load(Ordering::Acquire),
                _ => !USER_DONE[next - 3].load(Ordering::Acquire),
            };
            if ready {
                break;
            }
        }
        *(&raw mut CURRENT) = next;
        if next != current {
            fpu::switch(current, next);
            if next >= 3 {
                interrupts::set_kernel_stack(kernel_stack(next - 3));
            }
            paging::activate(if next >= 3 {
                Some(space(next - 3))
            } else {
                None
            });
        }
        (*(&raw const THREADS).cast::<Thread>().add(next)).frame
    }
}

fn user_range(process: usize, address: u64, len: u64, writable: bool) -> bool {
    if len == 0 {
        return true;
    }
    address != 0
        && address.checked_add(len).is_some_and(|end| {
            (address & !4095..end).step_by(4096).all(|p| {
                if writable {
                    paging::user_writable(process, p)
                } else {
                    paging::user_page(process, p).is_some()
                }
            })
        })
}

// ABI v1 uses RAX for the call number and RDI/RSI for arguments.
// The saved-register frame is shared with the timer interrupt entry.
#[unsafe(no_mangle)]
extern "C" fn native_system_call(frame: *mut u64) -> usize {
    unsafe {
        let current = *(&raw const CURRENT);
        if !(3..5).contains(&current) || *frame.add(16) & 3 != 3 {
            fatal(b"invalid syscall frame");
        }
        let slot = current - 3;
        let process = space(slot);
        let (call, a, b) = (*frame.add(14), *frame.add(8), *frame.add(9));
        match call {
            abi::EXIT => {
                finish_user(slot, a);
                return schedule(frame as usize);
            }
            abi::TICKS => {
                frame.add(14).write(TICKS.load(Ordering::Relaxed));
            }
            abi::PROCESS_ID => {
                frame.add(14).write(process as u64 + 1);
            }
            abi::THREAD_CREATE => {
                let result = if slot == 0 { create_thread(a, b) } else { None };
                frame.add(14).write(result.unwrap_or(u64::MAX));
            }
            abi::THREAD_EXIT => {
                if slot == 1 && (&raw const SHARED_THREAD).read() {
                    finish_user(slot, a);
                    return schedule(frame as usize);
                }
                frame.add(14).write(u64::MAX);
            }
            abi::THREAD_ID => {
                frame.add(14).write(slot as u64 + 1);
            }
            abi::THREAD_JOIN => {
                let value = if slot != 0 || a != 2 || !(&raw const SHARED_THREAD).read() {
                    u64::MAX
                } else if !USER_DONE[1].load(Ordering::Acquire) {
                    u64::MAX - 1
                } else {
                    (&raw mut SHARED_THREAD).write(false);
                    USER_STATUS[1].load(Ordering::Acquire).min(u64::MAX - 2) + 1
                };
                frame.add(14).write(value);
            }
            abi::YIELD => {
                frame.add(14).write(0);
                return schedule(frame as usize);
            }
            abi::SEND => {
                let destination = a.checked_sub(1).and_then(|n| usize::try_from(n).ok());
                let ok = destination.is_some_and(|i| {
                    i < 2
                        && i != slot
                        && !(&raw const SHARED_THREAD).read()
                        && b <= i64::MAX as u64
                        && !USER_DONE[i].load(Ordering::Acquire)
                        && (*(&raw mut MAILBOX))[i].is_none()
                });
                if ok {
                    (*(&raw mut MAILBOX))[destination.unwrap()] = Some(b);
                    frame.add(14).write(0);
                } else {
                    frame.add(14).write(u64::MAX);
                }
            }
            abi::RECEIVE => {
                if (&raw const SHARED_THREAD).read() {
                    frame.add(14).write(u64::MAX - 1);
                    return frame as usize;
                }
                let mailbox = (&raw mut MAILBOX).cast::<Option<u64>>().add(process);
                let value = (*mailbox).take().unwrap_or_else(|| {
                    if USER_DONE[1 - process].load(Ordering::Acquire) {
                        u64::MAX - 1
                    } else {
                        u64::MAX
                    }
                });
                frame.add(14).write(value);
            }
            abi::MAP_ANONYMOUS => {
                frame
                    .add(14)
                    .write(reserve_anonymous(process, a).unwrap_or(u64::MAX));
            }
            abi::UNMAP => {
                frame.add(14).write(if release_anonymous(process, a, b) {
                    0
                } else {
                    u64::MAX
                });
            }
            abi::CPU_FEATURES => {
                let features = abi::FEATURE_SSE2
                    | if fpu::avx_enabled() {
                        abi::FEATURE_AVX
                    } else {
                        0
                    }
                    | if fpu::avx_enabled()
                        && __cpuid(0).eax >= 7
                        && __cpuid_count(7, 0).ebx & (1 << 5) != 0
                    {
                        abi::FEATURE_AVX2
                    } else {
                        0
                    };
                frame.add(14).write(features);
            }
            abi::FILE_OPEN | abi::MAKE_DIRECTORY | abi::REMOVE_PATH => {
                let result =
                    if b > 0 && b <= abi::MAX_PATH_BYTES as u64 && user_range(process, a, b, false)
                    {
                        let path = core::slice::from_raw_parts(a as *const u8, b as usize);
                        match call {
                            abi::FILE_OPEN => storage_io::open(process, path, *frame.add(11)),
                            abi::MAKE_DIRECTORY => storage_io::mkdir(path),
                            _ => storage_io::remove(path),
                        }
                    } else {
                        None
                    };
                frame.add(14).write(result.unwrap_or(u64::MAX));
            }
            abi::FILE_READ | abi::FILE_WRITE => {
                let len = *frame.add(11);
                let result = if len <= abi::MAX_FILE_TRANSFER as u64
                    && user_range(process, b, len, call == abi::FILE_READ)
                {
                    if call == abi::FILE_READ {
                        let buf = if len == 0 {
                            &mut []
                        } else {
                            core::slice::from_raw_parts_mut(b as *mut u8, len as usize)
                        };
                        storage_io::read(process, a, buf)
                    } else {
                        let buf = if len == 0 {
                            &[]
                        } else {
                            core::slice::from_raw_parts(b as *const u8, len as usize)
                        };
                        storage_io::write(process, a, buf)
                    }
                } else {
                    None
                };
                frame.add(14).write(result.unwrap_or(u64::MAX));
            }
            abi::FILE_SEEK => {
                frame
                    .add(14)
                    .write(storage_io::seek(process, a, b).unwrap_or(u64::MAX));
            }
            abi::FILE_CLOSE => {
                frame.add(14).write(if file_is_mapped(process, a) {
                    u64::MAX
                } else {
                    storage_io::close(process, a).unwrap_or(u64::MAX)
                });
            }
            abi::FILE_SIZE => {
                frame
                    .add(14)
                    .write(storage_io::size(process, a).unwrap_or(u64::MAX));
            }
            abi::DIRECTORY_ENTRY => {
                let index = *frame.add(11);
                let output = *frame.add(7);
                let size = core::mem::size_of::<abi::DirectoryEntry>() as u64;
                let result = if b > 0
                    && b <= abi::MAX_PATH_BYTES as u64
                    && user_range(process, a, b, false)
                    && user_range(process, output, size, true)
                {
                    let path = core::slice::from_raw_parts(a as *const u8, b as usize);
                    match storage_io::directory(path, index) {
                        Some(Some(entry)) => {
                            ptr::write_unaligned(output as *mut abi::DirectoryEntry, entry);
                            1
                        }
                        Some(None) => 0,
                        None => u64::MAX,
                    }
                } else {
                    u64::MAX
                };
                frame.add(14).write(result);
            }
            abi::MAP_FILE => {
                frame
                    .add(14)
                    .write(reserve_file(process, a, b, *frame.add(11)).unwrap_or(u64::MAX));
            }
            abi::MONOTONIC_NS => {
                frame
                    .add(14)
                    .write(clock::now(TICKS.load(Ordering::Relaxed)));
            }
            abi::MEMORY_INFO => {
                let owned = &(*(&raw const OWNED))[process];
                frame
                    .add(14)
                    .write((owned.limit as u64) << 32 | owned.count as u64);
            }
            abi::MEMORY_LIMIT => {
                let owned = &mut (*(&raw mut OWNED))[process];
                let ok = a <= PAGE_BUDGET as u64 && a >= owned.count as u64;
                if ok {
                    owned.limit = a as usize;
                    update_pressure(owned);
                }
                frame.add(14).write(if ok { 0 } else { u64::MAX });
            }
            abi::MEMORY_EVENTS => {
                let owned = &mut (*(&raw mut OWNED))[process];
                frame
                    .add(14)
                    .write(core::mem::replace(&mut owned.events, 0));
            }
            abi::WRITE => {
                let valid = b <= abi::MAX_WRITE as u64
                    && a.checked_add(b).is_some_and(|end| {
                        b == 0
                            || (a & !4095..end)
                                .step_by(4096)
                                .all(|p| paging::user_page(process, p).is_some())
                    });
                if valid {
                    if b != 0 {
                        serial(core::slice::from_raw_parts(a as *const u8, b as usize));
                    }
                    frame.add(14).write(b);
                } else {
                    frame.add(14).write(u64::MAX);
                }
            }
            _ => {
                frame.add(14).write(u64::MAX);
            }
        }
        frame as usize
    }
}

fn serial(bytes: &[u8]) {
    for &b in bytes {
        interrupts::out(0x3f8, b);
    }
}
fn serial_init() {
    for (port, value) in [
        (0x3fb, 0x80),
        (0x3f8, 1),
        (0x3f9, 0),
        (0x3fb, 3),
        (0x3fa, 7),
        (0x3fc, 3),
    ] {
        interrupts::out(port, value);
    }
}
fn number(mut value: u64) {
    let mut buf = [0; 20];
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    serial(&buf[pos..]);
}
fn hex(value: u64) {
    serial(b"0x");
    for shift in (0..16).rev() {
        interrupts::out(
            0x3f8,
            b"0123456789abcdef"[((value >> (shift * 4)) & 15) as usize],
        );
    }
}
fn stop() -> ! {
    loop {
        unsafe {
            asm!("cli; hlt", options(nomem, nostack));
        }
    }
}
fn fatal(message: &[u8]) -> ! {
    serial(message);
    serial(b"\n");
    stop()
}

fn cpu_features() -> bool {
    let basic = __cpuid(0).eax;
    let extended = __cpuid(0x8000_0000).eax;
    let nx = extended >= 0x8000_0001 && __cpuid(0x8000_0001).edx & (1 << 20) != 0;
    let leaf1 = __cpuid(1);
    let sse2 = leaf1.edx & (1 << 26) != 0;
    let avx2 = basic >= 7 && __cpuid_count(7, 0).ebx & (1 << 5) != 0;
    let usable_avx = if leaf1.ecx & (1 << 27) != 0 && leaf1.ecx & (1 << 28) != 0 {
        let lo: u32;
        let hi: u32;
        unsafe {
            asm!("xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") hi, options(nomem, nostack));
        }
        let _ = hi;
        lo & 6 == 6
    } else {
        false
    };
    serial(b"ZIYOU native: CPU NX=");
    number(nx as u64);
    serial(b" SSE2=");
    number(sse2 as u64);
    serial(b" AVX2=");
    number(avx2 as u64);
    serial(b" AVX-state-enabled=");
    number(usable_avx as u64);
    serial(b"\n");
    nx
}

unsafe fn initialize_frames(info: &BootInfo) -> bool {
    let (base, bytes, stride) = (
        info.memory_map as usize,
        info.map_bytes as usize,
        info.descriptor_bytes as usize,
    );
    if base == 0
        || base >= 0x1_0000_0000
        || bytes > 65536
        || stride < size_of::<MemoryDescriptor>()
        || bytes % stride != 0
        || base
            .checked_add(bytes)
            .is_none_or(|end| end > 0x1_0000_0000)
    {
        return false;
    }
    let frames = unsafe { &mut *(&raw mut FRAMES) };
    for offset in (0..bytes).step_by(stride) {
        let d = unsafe { ptr::read_unaligned((base + offset) as *const MemoryDescriptor) };
        if d.kind == 7 && d.attributes & (1 << 63) == 0 {
            frames.add_region(d.physical, d.pages.saturating_mul(4096));
        }
    }
    let stats = frames.stats();
    serial(b"ZIYOU native: free pages=");
    number(stats.free as u64);
    serial(b" largest run=");
    number(stats.largest_free_run as u64);
    serial(b"\n");
    let Some(address) = frames.allocate(4, 4) else {
        return false;
    };
    let ok = frames.release(address, 4) && !frames.release(address, 4);
    ok && frames.stats().free == stats.free
}

unsafe fn initialize_threads() {
    unsafe extern "C" fn worker0() -> ! {
        worker(0)
    }
    unsafe extern "C" fn worker1() -> ! {
        worker(1)
    }
    let entries = [worker0 as *const () as usize, worker1 as *const () as usize];
    for (i, entry) in entries.into_iter().enumerate() {
        let top = unsafe { ptr::addr_of_mut!((*(&raw mut STACKS))[i].data) as usize + STACK_BYTES };
        // Interrupt return frame, followed in memory by the 15 saved registers.
        let sp = top - 8;
        unsafe {
            (sp as *mut u64).write(0);
            let frame = (sp - 20 * 8) as *mut u64;
            for n in 0..20 {
                frame.add(n).write(0);
            }
            frame.add(15).write(entry as u64);
            frame.add(16).write(8);
            frame.add(17).write(0x202);
            frame.add(18).write(sp as u64);
            frame.add(19).write(16);
            (&raw mut THREADS)
                .cast::<Thread>()
                .add(i + 1)
                .write(Thread {
                    frame: frame as usize,
                });
        }
    }
}

fn worker(index: usize) -> ! {
    let start = TICKS.load(Ordering::Relaxed);
    while TICKS.load(Ordering::Relaxed).wrapping_sub(start) < 60 {
        WORK[index].fetch_add(1, Ordering::Relaxed);
        core::hint::spin_loop();
    }
    DONE[index].store(true, Ordering::Release);
    loop {
        unsafe {
            asm!("hlt", options(nomem, nostack));
        }
    }
}

// IRQs run with interrupts disabled. The saved frame can belong to a different
// kernel stack, so the assembly returns through the selected thread's frame.
#[unsafe(no_mangle)]
extern "C" fn native_timer_interrupt(frame: usize) -> usize {
    unsafe {
        let elapsed = *(&raw const INTERVAL);
        TICKS.fetch_add(elapsed, Ordering::Relaxed);
        let idle = DONE[0].load(Ordering::Acquire)
            && DONE[1].load(Ordering::Acquire)
            && USER_DONE.iter().all(|done| done.load(Ordering::Acquire));
        *(&raw mut INTERVAL) = if idle { 50 } else { 1 };
        interrupts::out(0x20, 0x20);
        interrupts::arm_timer(if idle { 50 } else { 1 });
        schedule(frame)
    }
}

#[unsafe(no_mangle)]
extern "C" fn native_fault(frame: *const u64) -> ! {
    let (vector, error, ip, cs, flags, sp) = unsafe {
        (
            *frame,
            *frame.add(1),
            *frame.add(2),
            *frame.add(3),
            *frame.add(4),
            *frame.add(5),
        )
    };
    serial(b"ZIYOU native: crash dump begin v1\n");
    serial(b"ZIYOU native: fault vector=");
    number(vector);
    serial(b" error=");
    hex(error);
    serial(b" ip=");
    hex(ip);
    serial(b" cs=");
    hex(cs);
    serial(b" flags=");
    hex(flags);
    serial(b" sp=");
    hex(sp);
    let cr3: u64;
    unsafe {
        asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack));
    }
    serial(b" cr3=");
    hex(cr3);
    let (cr0, cr2): (u64, u64);
    unsafe {
        asm!("mov {}, cr0", "mov {}, cr2", out(reg) cr0, out(reg) cr2, options(nomem, nostack));
    }
    serial(b" cr0=");
    hex(cr0);
    serial(b" cr2=");
    hex(cr2);
    if vector == 14 {
        let address: u64;
        unsafe {
            asm!("mov {}, cr2", out(reg) address, options(nomem, nostack));
        }
        serial(b" address=");
        hex(address);
    }
    serial(b"\n");
    // Both exception stubs save the general registers immediately before
    // the vector and error code.
    let registers = unsafe { core::slice::from_raw_parts(frame.sub(15), 15) };
    let names: [&[u8]; 15] = [
        b"r15", b"r14", b"r13", b"r12", b"r11", b"r10", b"r9", b"r8", b"rdi", b"rsi", b"rbp",
        b"rdx", b"rcx", b"rbx", b"rax",
    ];
    for (name, &value) in names.iter().zip(registers) {
        serial(name);
        serial(b"=");
        hex(value);
        serial(b"\n");
    }
    serial(b"ZIYOU native: crash dump end\n");
    stop()
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
extern "C" fn _start(info: *const BootInfo) -> ! {
    serial_init();
    serial(b"ZIYOU native: x86-64 kernel entered\n");
    if info.is_null() {
        fatal(b"missing boot information");
    }
    let info = unsafe { &*info };
    if info.magic != MAGIC
        || info.version != VERSION
        || info.stack_bytes != 9 * 4096
        || info
            .kernel_base
            .checked_add(info.kernel_bytes)
            .is_none_or(|e| e > 0x1_0000_0000)
    {
        fatal(b"invalid boot information");
    }
    if !unsafe { fpu::initialize() } {
        fatal(b"ZIYOU native: SSE2 and FXSR are required");
    }
    if !cpu_features() {
        fatal(b"ZIYOU native: NX is required");
    }
    clock::initialize();
    serial(if fpu::avx_enabled() {
        b"ZIYOU native: SIMD context switching enabled (AVX)\n"
    } else {
        b"ZIYOU native: SIMD context switching enabled (SSE2)\n"
    });
    let guards = unsafe { guards(info.stack_guard) };
    if !unsafe { paging::install(&guards) } {
        fatal(b"page table setup failed");
    }
    serial(b"ZIYOU native: W^X and stack guard enabled\n");
    if !unsafe { initialize_frames(info) } {
        fatal(b"physical allocator self-test failed");
    }
    serial(b"ZIYOU native: frame allocation self-test passed\n");
    let ring0_stack = unsafe { kernel_stack(0) };
    let emergency =
        unsafe { ptr::addr_of!((*(&raw const EMERGENCY_STACK)).data) as u64 + STACK_BYTES as u64 };
    unsafe {
        interrupts::install(ring0_stack, emergency);
    }
    for guard in guards {
        if !unsafe { protection_tests(guard) } {
            fatal(b"memory protection self-test failed");
        }
    }
    serial(b"ZIYOU native: write, execute and guard fault tests passed\n");
    unsafe {
        initialize_threads();
    }
    let free_before = unsafe { (&*(&raw const FRAMES)).stats().free };
    if !unsafe { initialize_user(INIT, 2, true) } {
        fatal(b"native user address space allocation failed");
    }
    let start_cycles = unsafe { _rdtsc() };
    interrupts::arm_timer(1);
    unsafe {
        asm!("sti", options(nomem, nostack));
    }
    while !(DONE[0].load(Ordering::Acquire)
        && DONE[1].load(Ordering::Acquire)
        && USER_DONE.iter().all(|done| done.load(Ordering::Acquire)))
    {
        unsafe {
            asm!("hlt", options(nomem, nostack));
        }
    }
    if WORK.iter().any(|n| n.load(Ordering::Relaxed) == 0) {
        fatal(b"scheduler self-test failed");
    }
    if USER_STATUS[0].load(Ordering::Acquire) != 0
        || USER_STATUS[1].load(Ordering::Acquire) != 0x10e
        || DEMAND_FAULTS.load(Ordering::Relaxed) != 2
        || COW_FAULTS.load(Ordering::Relaxed) != 2
        || ANONYMOUS_FAULTS.load(Ordering::Relaxed) != 6
        || IMAGE_COW_FAULTS.load(Ordering::Relaxed) != 2
    {
        fatal(b"native user self-test failed");
    }
    if !unsafe { release_users() } || unsafe { (&*(&raw const FRAMES)).stats().free } != free_before
    {
        fatal(b"native process reclamation failed");
    }
    serial(
        b"ZIYOU native: isolated ELF processes, IPC, demand paging, COW and reclamation passed\n",
    );
    serial(b"ZIYOU native: anonymous mapping and ELF copy-on-write tests passed\n");
    serial(b"ZIYOU native: preemptive kernel threads self-test passed\n");
    serial(b"ZIYOU native: timer test cycles=");
    number(unsafe { _rdtsc() }.wrapping_sub(start_cycles));
    serial(b"\n");
    #[cfg(feature = "crash-test")]
    unsafe {
        asm!("ud2", options(nomem, nostack));
    }
    if !APP.is_empty() {
        // Build the optional application with interrupts disabled so the scheduler
        // never observes a partially initialized address space or interrupt frame.
        unsafe {
            asm!("cli", options(nomem, nostack));
        }
        unsafe {
            *(&raw mut CONFORMANCE) = false;
            *(&raw mut MAILBOX) = [None; 2];
        }
        if !unsafe { initialize_user(APP, 1, false) } {
            fatal(b"native application ELF rejected or out of memory");
        }
        USER_STATUS[0].store(u64::MAX, Ordering::Release);
        USER_DONE[0].store(false, Ordering::Release);
        unsafe {
            *(&raw mut INTERVAL) = 1;
            interrupts::arm_timer(1);
            asm!("sti", options(nomem, nostack));
        }
        serial(b"ZIYOU native: starting application\n");
        while !USER_DONE[0].load(Ordering::Acquire) {
            unsafe {
                asm!("hlt", options(nomem, nostack));
            }
        }
        unsafe {
            asm!("cli", options(nomem, nostack));
        }
        if !unsafe { release_users() } {
            fatal(b"native application reclamation failed");
        }
        serial(b"ZIYOU native: application exited status=");
        number(USER_STATUS[0].load(Ordering::Acquire));
        serial(b"\n");
        unsafe {
            asm!("sti", options(nomem, nostack));
        }
    }
    serial(b"ZIYOU native: READY\n");
    loop {
        unsafe {
            asm!("hlt", options(nomem, nostack));
        }
    }
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    serial(b"ZIYOU native: kernel panic");
    if let Some(location) = info.location() {
        serial(b" at ");
        serial(location.file().as_bytes());
        serial(b":");
        number(location.line() as u64);
    }
    fatal(b"")
}
