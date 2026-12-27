#![no_std]
#![no_main]

const _: &str = include_str!("../linker.ld");

mod ahci;
mod acpi_hw;
mod clock;
mod fpu;
mod interrupts;
#[cfg(feature = "network")]
mod ne2000;
mod nvme;
mod paging;
mod pci;
mod random;
mod session;
mod storage_io;
mod video;
#[cfg(feature = "usb-uhci")]
mod uhci;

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
    vma::Regions,
};
use zi_native_security::{AuditLog, Capabilities as Caps, EventKind};

// Accessed only with interrupts disabled on this single-CPU kernel.
static mut AUDIT: AuditLog<256> = AuditLog::new();
static mut POWER_CONTROL: Option<zi_native_kernel::acpi::PowerControl> = None;
static FIRMWARE_DISPLAY: AtomicU64 = AtomicU64::new(0);
static RESEED_REPORTED: AtomicBool = AtomicBool::new(false);
#[unsafe(no_mangle)]
static native_smap_enabled: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "stack-protector")]
#[unsafe(no_mangle)]
static mut __stack_chk_guard: u64 = 0x9e37_79b9_7f4a_7c00;

#[cfg(feature = "stack-protector")]
#[unsafe(no_mangle)]
extern "C" fn __stack_chk_fail() -> ! {
    fatal(b"ZIYOU native: stack canary failure")
}

#[cfg(feature = "canary-test")]
#[inline(never)]
fn trigger_canary_test() {
    let mut buffer = [0u8; 32];
    unsafe {
        ptr::write_volatile(buffer.as_mut_ptr(), 1);
        ptr::write_volatile(&raw mut __stack_chk_guard, 0);
    }
    core::hint::black_box(&mut buffer);
}

unsafe fn audit(process: usize, kind: EventKind, detail: u64) {
    unsafe { (*(&raw mut AUDIT)).record(TICKS.load(Ordering::Relaxed), process as u64 + 1, kind, detail); }
}
fn monitor_audit(kind: EventKind, detail: u64) {
    unsafe { (*(&raw mut AUDIT)).record(TICKS.load(Ordering::Relaxed), 0, kind, detail); }
}

/// Permit supervisor access to user pages only during validated copies.
struct UserAccess;
impl UserAccess {
    unsafe fn begin() -> Self {
        // Prevent a mispredicted validation branch from reaching a supervisor
        // copy through an attacker-controlled user address on supported CPUs.
        unsafe { asm!("lfence", options(nostack, preserves_flags)); }
        if native_smap_enabled.load(Ordering::Relaxed) {
            unsafe { asm!("stac", options(nostack)); }
        }
        Self
    }
}
impl Drop for UserAccess {
    fn drop(&mut self) {
        if native_smap_enabled.load(Ordering::Relaxed) {
            unsafe { asm!("clac", options(nostack)); }
        }
    }
}

unsafe fn enable_cpu_protections() {
    if __cpuid(0).eax < 7 { return; }
    let features = __cpuid_count(7, 0).ebx;
    let mut cr4: usize;
    unsafe { asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack)); }
    if features & (1 << 7) != 0 { cr4 |= 1 << 20; }
    if features & (1 << 20) != 0 { cr4 |= 1 << 21; }
    unsafe { asm!("mov cr4, {}", in(reg) cr4, options(nostack)); }
    native_smap_enabled.store(features & (1 << 20) != 0, Ordering::Relaxed);
    serial(if features & (1 << 7) != 0 { b"ZIYOU native: SMEP enabled\n" } else { b"ZIYOU native: SMEP unavailable\n" });
    serial(if features & (1 << 20) != 0 { b"ZIYOU native: SMAP enabled\n" } else { b"ZIYOU native: SMAP unavailable\n" });
}

static PREDICTOR_BARRIER: AtomicBool = AtomicBool::new(false);

/// Limit speculative leaks that separate page tables do not cover.
unsafe fn enable_speculation_controls() {
    if __cpuid(0).eax < 7 { return; }
    let features = __cpuid_count(7, 0).edx;
    unsafe {
        // MD_CLEAR: VERW also overwrites the CPU's internal data buffers.
        if features & (1 << 10) != 0 { interrupts::clear_buffers_on_exit(); }
        // IBRS and IBPB, then IBRS_ALL in IA32_ARCH_CAPABILITIES. With IBRS_ALL,
        // setting IBRS once restricts indirect branches in the kernel.
        if features & (1 << 26) != 0 {
            PREDICTOR_BARRIER.store(true, Ordering::Relaxed);
            if features & (1 << 29) != 0 {
                let low: u32;
                asm!("rdmsr", in("ecx") 0x10au32, out("eax") low, out("edx") _, options(nomem, nostack));
                if low & 2 != 0 {
                    asm!("wrmsr", in("ecx") 0x48u32, in("eax") 1u32, in("edx") 0u32, options(nostack));
                }
            }
        }
    }
}

/// Discard branch predictions made by the previous process.
unsafe fn flush_branch_predictor() {
    if PREDICTOR_BARRIER.load(Ordering::Relaxed) {
        unsafe { asm!("wrmsr", in("ecx") 0x49u32, in("eax") 1u32, in("edx") 0u32, options(nostack)); }
    }
}

/// Check supervisor protections using the already validated conformance image.
unsafe fn user_protection_tests() -> bool {
    if __cpuid(0).eax < 7 { return true; }
    let features = __cpuid_count(7, 0).ebx;
    unsafe {
        paging::activate(Some(0));
        let tests = [
            (features & (1 << 20) != 0, 1, ptr::addr_of!(probe_read_resume) as u64, probe_read as *const ()),
            (features & (1 << 7) != 0, 17, ptr::addr_of!(probe_execute_resume) as u64, probe_execute as *const ()),
        ];
        let mut ok = true;
        for (enabled, error, resume, function) in tests {
            if !enabled { continue; }
            let address = paging::USER_BASE;
            (&raw mut PROBE).write_volatile(Probe { address, resume, error });
            let call: unsafe extern "C" fn(u64) -> u64 = core::mem::transmute(function);
            ok &= call(address) == 1;
        }
        paging::activate(None);
        ok
    }
}

fn capabilities(process: usize) -> Caps {
    // Conformance programs and arbitrary -AppElf programs receive no device rights.
    if unsafe { *(&raw const CONFORMANCE) } || process != 0 { return Caps::NONE; }
    let mut caps = Caps::NONE;
    if cfg!(feature = "storage-app") {
        caps = caps.union(Caps::FILE_READ).union(Caps::FILE_WRITE);
    }
    if cfg!(feature = "network") { caps = caps.union(Caps::NETWORK); }
    if cfg!(feature = "desktop") {
        caps = caps.union(Caps::DISPLAY).union(Caps::INPUT);
        if !session::ENABLED || session::identity().is_some_and(|id| id.admin) {
            caps = caps.union(Caps::AUDIT);
            if !session::locked() { caps = caps.union(Caps::POWER); }
        }
        if session::ENABLED { caps = caps.union(Caps::SESSION); }
    }
    caps
}

fn required_capability(call: u64, mode: u64) -> Caps {
    match call {
        abi::FILE_OPEN if mode == 0 => Caps::FILE_READ,
        abi::FILE_OPEN if mode == 1 => Caps::FILE_READ.union(Caps::FILE_WRITE),
        abi::FILE_OPEN | abi::FILE_WRITE | abi::MAKE_DIRECTORY | abi::REMOVE_PATH => Caps::FILE_WRITE,
        abi::FILE_READ | abi::FILE_SEEK | abi::FILE_CLOSE | abi::FILE_SIZE
        | abi::DIRECTORY_ENTRY | abi::MAP_FILE => Caps::FILE_READ,
        abi::VIDEO_INIT | abi::VIDEO_PRESENT | abi::VIDEO_PRESENT_BAND | abi::VIDEO_PALETTE
        | abi::FIRMWARE_DISPLAY_INFO => Caps::DISPLAY,
        abi::KEY_POLL | abi::POINTER | abi::WAIT_INPUT => Caps::INPUT,
        abi::AUDIT_READ => Caps::AUDIT,
        abi::SESSION_INFO | abi::SESSION_CONTROL => Caps::SESSION,
        abi::NETWORK_INIT | abi::NETWORK_TRANSMIT | abi::NETWORK_RECEIVE => Caps::NETWORK,
        abi::POWER_OFF => Caps::POWER,
        _ => Caps::NONE,
    }
}

const INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/init.elf"));
const APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.elf"));
const APP_SYSCALL_POLICY: zi_native_kernel::syscall_policy::Policy =
    zi_native_kernel::syscall_policy::Policy::from_bytes(*include_bytes!(concat!(env!("OUT_DIR"), "/syscall-policy.bin")));

global_asm!(include_str!("interrupts.S"));

// The initial address space maps 4 GiB. Only firmware conventional memory is
// handed to this allocator, which excludes the kernel, loader stack and map.
static mut FRAMES: Frames<16384> = Frames::new();
static mut SLAB: Slab<128> = Slab::new();
#[cfg(feature = "network")]
static mut NETWORK_MAC: Option<[u8; 6]> = None;
#[cfg(feature = "network")]
static mut FIREWALL: Option<zi_native_kernel::firewall::Firewall> = None;
#[cfg(feature = "network")]
static mut LAST_NETWORK_DENIAL: Option<u64> = None;

#[cfg(feature = "network")]
unsafe fn network_allowed(process: usize, packet: &[u8], outbound: bool, mac: [u8; 6]) -> bool {
    unsafe {
        let Some(firewall) = (&mut *(&raw mut FIREWALL)).as_mut() else { return false; };
        let now = clock::now(0);
        let allowed = firewall.allow(packet, outbound, mac, now);
        if allowed && firewall.take_new_flow() {
            let address = u32::from_be_bytes(packet[30..34].try_into().unwrap());
            let port = u16::from_be_bytes(packet[36..38].try_into().unwrap());
            let detail = (u64::from(packet[23]) << 48) | (u64::from(address) << 16) | u64::from(port);
            audit(process, EventKind::NetworkConnect, detail);
        } else if !allowed {
            let last = (&raw mut LAST_NETWORK_DENIAL).read();
            if last.is_none_or(|time| now.saturating_sub(time) >= 1_000_000_000) {
                (&raw mut LAST_NETWORK_DENIAL).write(Some(now));
                audit(process, EventKind::NetworkDenied, u64::from(outbound));
            }
        }
        allowed
    }
}
static TICKS: AtomicU64 = AtomicU64::new(0);
static DONE: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static WORK: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static USER_DONE: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static USER_STATUS: [AtomicU64; 2] = [AtomicU64::new(u64::MAX), AtomicU64::new(u64::MAX)];
// Page-fault error code from the conformance program's read of kernel memory.
static KERNEL_READ_ERROR: AtomicU64 = AtomicU64::new(u64::MAX);
static DEMAND_FAULTS: AtomicU64 = AtomicU64::new(0);
static COW_FAULTS: AtomicU64 = AtomicU64::new(0);
static ANONYMOUS_FAULTS: AtomicU64 = AtomicU64::new(0);
static IMAGE_COW_FAULTS: AtomicU64 = AtomicU64::new(0);

const STACK_BYTES: usize = 64 * 1024;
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
    peak: usize,
    allocated: u64,
    released: u64,
    failures: u64,
}
const EMPTY_OWNED: Owned = Owned {
    pages: [0; PAGE_BUDGET],
    count: 0,
    limit: PAGE_BUDGET,
    pressure: false,
    events: 0,
    peak: 0,
    allocated: 0,
    released: 0,
    failures: 0,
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
static mut PROCESS_COUNT: usize = 0;
static mut SHARED_THREAD: bool = false;
static mut THREAD_PAGES: Option<u64> = None;
#[derive(Clone, Copy)]
struct Thread {
    frame: usize,
}
static mut THREADS: [Thread; 5] = [Thread { frame: 0 }; 5];
static mut CURRENT: usize = 0;
static mut INTERVAL: u64 = 1;
static mut WAKE_AT: [u64; 2] = [0; 2];
static mut WAITING_INPUT: [bool; 2] = [false; 2];
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    None,
    Mailbox,
    Join,
}
static mut WAITING_EVENT: [Wait; 2] = [Wait::None; 2];
static mut REGIONS: [Regions; 2] = [Regions::new(); 2];
static INPUT_INTERRUPTS: AtomicU64 = AtomicU64::new(0);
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
        if page == 0x1000 && unsafe { *(&raw const CONFORMANCE) } {
            KERNEL_READ_ERROR.store(error, Ordering::Relaxed);
        }
        if let Some(region) = unsafe { (*(&raw const REGIONS))[process].lookup(page) } {
            let permitted = error & 1 == 0 && error & 8 == 0
                && (error & 2 == 0 || region.flags & abi::MAP_WRITE != 0)
                && (error & 16 == 0 || region.flags & abi::MAP_EXECUTE != 0);
            if permitted {
                if let Some(physical) = unsafe { allocate_user(process, 1) } {
                    unsafe {
                        ptr::write_bytes(physical as *mut u8, 0, 4096);
                        if paging::map_general(process, page, physical, region.flags, || allocate_user(process, 1)) {
                            return 0;
                        }
                        release_owned_page(process, physical);
                    }
                }
            }
            return unsafe { abort_user(14, frame as usize) };
        }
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

/// Snapshot a process while the single-CPU scheduler is stopped in a syscall.
unsafe fn process_info(index: usize) -> Option<abi::ProcessInfo> {
    unsafe {
        if index >= *(&raw const PROCESS_COUNT) { return None; }
        let owned = &(*(&raw const OWNED))[index];
        let done = USER_DONE[index].load(Ordering::Acquire);
        let shared = index == 0 && *(&raw const SHARED_THREAD)
            && !USER_DONE[1].load(Ordering::Acquire);
        let current = *(&raw const CURRENT);
        let now = TICKS.load(Ordering::Relaxed);
        let thread_state = |slot: usize| {
            if current == slot + 3 { return abi::PROCESS_RUNNING; }
            match (*(&raw const WAITING_EVENT))[slot] {
                Wait::Mailbox => return abi::PROCESS_MAILBOX_WAIT,
                Wait::Join => return abi::PROCESS_JOIN_WAIT,
                Wait::None => {}
            }
            let wake = (*(&raw const WAKE_AT))[slot];
            if (now.wrapping_sub(wake) as i64) < 0 {
                if (*(&raw const WAITING_INPUT))[slot] { abi::PROCESS_INPUT_WAIT }
                else { abi::PROCESS_SLEEPING }
            } else { abi::PROCESS_READY }
        };
        let mut state = if done { abi::PROCESS_EXITED } else { thread_state(index) };
        if shared && state != abi::PROCESS_RUNNING
            && matches!(thread_state(1), abi::PROCESS_RUNNING | abi::PROCESS_READY) {
            state = thread_state(1);
        }
        Some(abi::ProcessInfo {
            id: index as u64 + 1,
            state,
            threads: if done { 0 } else { 1 + u64::from(shared) },
            committed_pages: owned.count as u64,
            limit_pages: owned.limit as u64,
            peak_pages: owned.peak as u64,
            failed_requests: owned.failures,
            exit_status: if done { USER_STATUS[index].load(Ordering::Acquire) } else { 0 },
        })
    }
}

/// Complete a blocked syscall using its saved interrupt frame. The caller runs
/// with interrupts disabled, after the waiter has switched out.
unsafe fn wake_user(slot: usize, value: u64) {
    unsafe {
        let frame = (*(&raw const THREADS).cast::<Thread>().add(3 + slot)).frame as *mut u64;
        frame.add(14).write(value);
        (*(&raw mut WAITING_EVENT))[slot] = Wait::None;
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
                owned.released = owned.released.saturating_add(1);
            }
            clear_physical(base, 4);
            if !(&mut *(&raw mut FRAMES)).release(base, 4) {
                fatal(b"thread stack release failed");
            }
            update_pressure(owned);
        }
        USER_STATUS[1].store(status, Ordering::Release);
        USER_DONE[1].store(true, Ordering::Release);
        if (*(&raw const WAITING_EVENT))[0] == Wait::Join {
            (&raw mut SHARED_THREAD).write(false);
            wake_user(0, status.min(i64::MAX as u64 - 1) + 1);
        }
    }
}

unsafe fn finish_user(slot: usize, status: u64) {
    unsafe {
        audit(space(slot), EventKind::ProcessExit, status);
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
        let peer = 1 - slot;
        if (*(&raw const WAITING_EVENT))[peer] == Wait::Mailbox {
            wake_user(peer, u64::MAX - 1);
        }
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
        audit(space(current - 3), EventKind::UserFault, vector);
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
            (*owned).failures = (*owned).failures.saturating_add(1);
            return None;
        }
        let Some(base) = (&mut *(&raw mut FRAMES)).allocate(pages, 1) else {
            (*owned).events |= abi::MEMORY_ALLOCATION_FAILED;
            (*owned).failures = (*owned).failures.saturating_add(1);
            return None;
        };
        // No page may cross a process boundary with its previous contents intact.
        ptr::write_bytes(base as *mut u8, 0, pages * 4096);
        for page in 0..pages {
            (*owned).pages[(*owned).count] = base + page as u64 * 4096;
            (*owned).count += 1;
        }
        (*owned).peak = (*owned).peak.max((*owned).count);
        (*owned).allocated = (*owned).allocated.saturating_add(pages as u64);
        update_pressure(&mut *owned);
        if (&*(&raw const FRAMES)).free_pages() < 256 {
            (*owned).events |= abi::MEMORY_SYSTEM_LOW;
        }
        Some(base)
    }
}

/// Scrub frames before returning them to the physical allocator.
unsafe fn clear_physical(base: u64, pages: usize) {
    unsafe {
        let bytes = core::slice::from_raw_parts_mut(base as *mut u8, pages * 4096);
        zi_native_security::accounts::clear_secret(bytes);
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
                owned.released = owned.released.saturating_add(1);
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
            (*(&raw mut REGIONS))[process] = Regions::new();
            let owned = (&raw mut OWNED).cast::<Owned>().add(process);
            for page in 0..(*owned).count {
                clear_physical((*owned).pages[page], 1);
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

/// Release a single frame previously charged to this process.
unsafe fn release_owned_page(process: usize, physical: u64) {
    unsafe {
        let owned = &mut (*(&raw mut OWNED))[process];
        let Some(index) = owned.pages[..owned.count].iter().position(|&p| p == physical) else {
            fatal(b"general page ownership mismatch");
        };
        clear_physical(physical, 1);
        if !(&mut *(&raw mut FRAMES)).release(physical, 1) {
            fatal(b"general page release failed");
        }
        owned.count -= 1;
        owned.pages[index] = owned.pages[owned.count];
        owned.released = owned.released.saturating_add(1);
        update_pressure(owned);
    }
}

/// Change one region or subrange, updating committed PTEs and reclaiming tables.
unsafe fn change_region(process: usize, start: u64, pages: u64, flags: Option<u64>) -> bool {
    unsafe {
        if !(*(&raw mut REGIONS))[process].change(start, pages, flags) { return false; }
        let end = start + pages * 4096; // validated by Regions::change
        let mut address = start;
        while address < end {
            let boundary = ((address - paging::USER_BASE) / (2 * 1024 * 1024) + 1)
                * (2 * 1024 * 1024) + paging::USER_BASE;
            let stop = end.min(boundary);
            for page in (address..stop).step_by(4096) {
                if let Some(physical) = paging::update_general(process, page, flags) {
                    if flags.is_none() { release_owned_page(process, physical); }
                }
            }
            if flags.is_none() {
                if let Some(table) = paging::take_empty_general_table(process, address) {
                    release_owned_page(process, table);
                }
            }
            address = stop;
        }
        true
    }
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
    // Both instances share the same relocated image and use copy-on-write data.
    let mut slide = 0;
    if image.pie {
        let mut entropy = [0u8; 8];
        if random_bytes(&mut entropy) {
            let pages = image.slide_limit() / 4096 + 1;
            slide = (u64::from_le_bytes(entropy) % pages) * 4096;
        }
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
            let mut entropy = [0u8; 8];
            if random_bytes(&mut entropy) {
                (*(&raw mut REGIONS))[process] = Regions::randomized(u64::from_le_bytes(entropy));
            }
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
                    let linked_address = segment.address + page * 4096;
                    let address = linked_address + slide;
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
                        image.relocate_page(linked_address, slide,
                            core::slice::from_raw_parts_mut(physical as *mut u8, 4096));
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
            frame.add(15).write(image.entry + slide);
            frame.add(16).write(0x23);
            frame.add(17).write(0x202);
            let mut stack_random = [0u8; 1];
            let offset = if random_bytes(&mut stack_random) { u64::from(stack_random[0]) * 16 } else { 0 };
            frame.add(18).write(paging::USER_STACK_TOP - 8 - offset);
            frame.add(19).write(0x1b);
            (&raw mut THREADS)
                .cast::<Thread>()
                .add(3 + process)
                .write(Thread {
                    frame: frame as usize,
                });
            audit(process, EventKind::ProcessStart, 0);
        }
    }
    unsafe { (&raw mut PROCESS_COUNT).write(count); }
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
                _ => {
                    let slot = next - 3;
                    let wake = (*(&raw const WAKE_AT))[slot];
                    !session::locked() && !USER_DONE[slot].load(Ordering::Acquire)
                        && (*(&raw const WAITING_EVENT))[slot] == Wait::None
                        && TICKS.load(Ordering::Relaxed).wrapping_sub(wake) as i64 >= 0
                }
            };
            if ready {
                break;
            }
        }
        *(&raw mut CURRENT) = next;
        if next >= 3 {
            (*(&raw mut WAITING_INPUT))[next - 3] = false;
        }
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

unsafe fn copy_from_user(process: usize, address: u64, out: &mut [u8]) -> bool {
    if out.is_empty() { return true; }
    if !user_range(process, address, out.len() as u64, false) { return false; }
    unsafe {
        let _access = UserAccess::begin();
        ptr::copy_nonoverlapping(address as *const u8, out.as_mut_ptr(), out.len());
    }
    true
}
unsafe fn copy_to_user(process: usize, address: u64, data: &[u8]) -> bool {
    if data.is_empty() { return true; }
    if !user_range(process, address, data.len() as u64, true) { return false; }
    unsafe {
        let _access = UserAccess::begin();
        ptr::copy_nonoverlapping(data.as_ptr(), address as *mut u8, data.len());
    }
    true
}
unsafe fn write_user<T: Copy>(process: usize, address: u64, value: T) -> bool {
    if address == 0 || !user_range(process, address, size_of::<T>() as u64, true) { return false; }
    unsafe {
        let _access = UserAccess::begin();
        (address as *mut T).write_unaligned(value);
    }
    true
}

/// Use the kernel CSPRNG. Failure never returns weak bytes.
fn random_bytes(out: &mut [u8]) -> bool {
    unsafe { random::fill(out) }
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
        if (!(&raw const CONFORMANCE).read() && !APP_SYSCALL_POLICY.allows(call))
            || !capabilities(process).contains(required_capability(call, *frame.add(11))) {
            audit(process, EventKind::AccessDenied, call);
            frame.add(14).write(u64::MAX);
            return frame as usize;
        }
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
            abi::THREAD_WAIT => {
                if slot != 0 || a != 2 || !(&raw const SHARED_THREAD).read() {
                    frame.add(14).write(u64::MAX);
                } else if USER_DONE[1].load(Ordering::Acquire) {
                    (&raw mut SHARED_THREAD).write(false);
                    let status = USER_STATUS[1].load(Ordering::Acquire);
                    frame.add(14).write(status.min(i64::MAX as u64 - 1) + 1);
                } else {
                    (*(&raw mut WAITING_EVENT))[slot] = Wait::Join;
                    return schedule(frame as usize);
                }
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
                    let destination = destination.unwrap();
                    if (*(&raw const WAITING_EVENT))[destination] == Wait::Mailbox {
                        wake_user(destination, b);
                    } else {
                        (*(&raw mut MAILBOX))[destination] = Some(b);
                    }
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
            abi::RECEIVE_WAIT => {
                if (&raw const SHARED_THREAD).read() {
                    frame.add(14).write(u64::MAX);
                } else if let Some(value) = (*(&raw mut MAILBOX))[process].take() {
                    frame.add(14).write(value);
                } else if USER_DONE[1 - process].load(Ordering::Acquire) {
                    frame.add(14).write(u64::MAX);
                } else {
                    (*(&raw mut WAITING_EVENT))[slot] = Wait::Mailbox;
                    return schedule(frame as usize);
                }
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
                let mut buffer = [0u8; abi::MAX_PATH_BYTES];
                let result =
                    if b > 0 && b <= abi::MAX_PATH_BYTES as u64
                        && copy_from_user(process, a, &mut buffer[..b as usize])
                    {
                        let path = &buffer[..b as usize];
                        if !session::permits(path) {
                            audit(process, EventKind::AccessDenied, call);
                            None
                        } else { match call {
                            abi::FILE_OPEN => storage_io::open(process, path, *frame.add(11)),
                            abi::MAKE_DIRECTORY => storage_io::mkdir(path),
                            _ => storage_io::remove(path),
                        } }
                    } else {
                        None
                    };
                frame.add(14).write(result.unwrap_or(u64::MAX));
            }
            abi::FILE_READ | abi::FILE_WRITE => {
                let len = *frame.add(11);
                let mut buffer = [0u8; abi::MAX_FILE_TRANSFER];
                let result = if len <= abi::MAX_FILE_TRANSFER as u64 {
                    let buffer = &mut buffer[..len as usize];
                    if call == abi::FILE_READ {
                        if !user_range(process, b, len, true) { None } else {
                            storage_io::read(process, a, buffer).and_then(|n| {
                                (n <= buffer.len() as u64 && copy_to_user(process, b, &buffer[..n as usize])).then_some(n)
                            })
                        }
                    } else {
                        if copy_from_user(process, b, buffer) { storage_io::write(process, a, buffer) } else { None }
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
                let mut buffer = [0u8; abi::MAX_PATH_BYTES];
                let result = if b > 0
                    && b <= abi::MAX_PATH_BYTES as u64
                    && copy_from_user(process, a, &mut buffer[..b as usize])
                    && user_range(process, output, size, true)
                {
                    let path = &buffer[..b as usize];
                    if !session::permits(path) {
                        audit(process, EventKind::AccessDenied, call);
                        u64::MAX
                    } else { match storage_io::directory(path, index) {
                        Some(Some(entry)) => {
                            if write_user(process, output, entry) { 1 } else { u64::MAX }
                        }
                        Some(None) => 0,
                        None => u64::MAX,
                    } }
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
            abi::MEMORY_PROFILE => {
                if a != 0 && user_range(process, a, size_of::<abi::MemoryProfile>() as u64, true) {
                    let owned = &(*(&raw const OWNED))[process];
                    let ok = write_user(process, a, abi::MemoryProfile {
                        current_pages: owned.count as u64,
                        peak_pages: owned.peak as u64,
                        allocated_pages: owned.allocated,
                        released_pages: owned.released,
                        failed_requests: owned.failures,
                    });
                    frame.add(14).write(if ok { 0 } else { u64::MAX });
                } else {
                    frame.add(14).write(u64::MAX);
                }
            }
            abi::PROCESS_INFO => {
                // Ordinary applications can inspect their own process. Administrators
                // and the boot conformance tests may inspect the complete table.
                let visible = a < 2 && (a as usize == process
                    || *(&raw const CONFORMANCE) || capabilities(process).contains(Caps::AUDIT));
                let result = if !visible { 0 } else if let Some(info) = process_info(a as usize) {
                    if write_user(process, b, info) { 1 } else { u64::MAX }
                } else { 0 };
                frame.add(14).write(result);
            }
            abi::VIDEO_INIT => {
                #[cfg(feature = "usb-uhci")]
                { uhci::initialize(); }
                video::initialize();
                interrupts::enable_input();
                frame.add(14).write(0);
            }
            abi::FIRMWARE_DISPLAY_INFO => {
                frame.add(14).write(FIRMWARE_DISPLAY.load(Ordering::Relaxed));
            }
            abi::VIDEO_PRESENT => {
                let bounds = *frame.add(11);
                let left = (b & 0xffff) as usize;
                let top = ((b >> 16) & 0xffff) as usize;
                let right = (bounds & 0xffff) as usize;
                let bottom = ((bounds >> 16) & 0xffff) as usize;
                if !video::active() || left >= right || right > abi::VIDEO_WIDTH
                    || top >= bottom || bottom > abi::VIDEO_HEIGHT
                    || !user_range(process, a, abi::VIDEO_BYTES as u64, false)
                {
                    frame.add(14).write(u64::MAX);
                } else {
                    let _access = UserAccess::begin();
                    let pixels = core::slice::from_raw_parts(a as *const u8, abi::VIDEO_BYTES);
                    video::present(pixels, left, top, right, bottom);
                    frame.add(14).write(0);
                }
            }
            abi::VIDEO_PRESENT_BAND => {
                let top = usize::try_from(b).unwrap_or(usize::MAX);
                if !video::active() || top >= abi::VIDEO_HEIGHT || top % abi::VIDEO_BAND_HEIGHT != 0
                    || !user_range(process, a, abi::VIDEO_BAND_BYTES as u64, false)
                {
                    frame.add(14).write(u64::MAX);
                } else {
                    let _access = UserAccess::begin();
                    let pixels = core::slice::from_raw_parts(a as *const u8, abi::VIDEO_BAND_BYTES);
                    video::present_band(pixels, top);
                    frame.add(14).write(0);
                }
            }
            abi::VIDEO_PALETTE => {
                if video::active() && a < 16 && b <= 0xff_ffff {
                    video::palette(a as u8, b as u32);
                    frame.add(14).write(0);
                } else {
                    frame.add(14).write(u64::MAX);
                }
            }
            abi::KEY_POLL => {
                frame.add(14).write(if video::active() { u64::from(video::key()) } else { 0 });
            }
            abi::POINTER => {
                frame.add(14).write(if video::active() { video::pointer() } else { 0 });
            }
            abi::CLOCK_TIME => {
                frame.add(14).write(u64::from(video::clock_time()));
            }
            abi::SLEEP => {
                if a == 0 || a > 1000 {
                    frame.add(14).write(u64::MAX);
                } else {
                    (*(&raw mut WAKE_AT))[slot] = TICKS.load(Ordering::Relaxed).wrapping_add(a);
                    (*(&raw mut WAITING_INPUT))[slot] = false;
                    frame.add(14).write(0);
                    return schedule(frame as usize);
                }
            }
            abi::FREE_PAGES => {
                frame.add(14).write((&*(&raw const FRAMES)).free_pages() as u64);
            }
            abi::WAIT_INPUT => {
                if a == 0 || a > 1000 || !video::active() {
                    frame.add(14).write(u64::MAX);
                } else if video::has_event() {
                    frame.add(14).write(0);
                } else {
                    (*(&raw mut WAKE_AT))[slot] = TICKS.load(Ordering::Relaxed).wrapping_add(a);
                    (*(&raw mut WAITING_INPUT))[slot] = true;
                    frame.add(14).write(0);
                    return schedule(frame as usize);
                }
            }
            abi::MAP_REGION => {
                let flags = *frame.add(11);
                frame.add(14).write((*(&raw mut REGIONS))[process].reserve(a, b, flags).unwrap_or(u64::MAX));
            }
            abi::UNMAP_REGION | abi::PROTECT_REGION => {
                let flags = (call == abi::PROTECT_REGION).then(|| *frame.add(11));
                frame.add(14).write(if change_region(process, a, b, flags) { 0 } else { u64::MAX });
            }
            abi::WRITE => {
                let mut buffer = [0u8; abi::MAX_WRITE];
                let valid = b <= abi::MAX_WRITE as u64 && copy_from_user(process, a, &mut buffer[..b as usize]);
                if valid {
                    application_output(&buffer[..b as usize]);
                    frame.add(14).write(b);
                } else {
                    frame.add(14).write(u64::MAX);
                }
            }
            #[cfg(feature = "network")]
            abi::NETWORK_INIT => {
                let mac = if user_range(process, a, 6, true) {
                    match (&raw const NETWORK_MAC).read() {
                        Some(mac) => Some(mac),
                        None => ne2000::initialize().ok().inspect(|mac| (&raw mut NETWORK_MAC).write(Some(*mac))),
                    }
                } else { None };
                let ok = mac.is_some_and(|mac| copy_to_user(process, a, &mac));
                frame.add(14).write(if ok { 0 } else { u64::MAX });
            }
            #[cfg(feature = "network")]
            abi::NETWORK_TRANSMIT => {
                let mut packet = [0u8; abi::NETWORK_FRAME_BYTES];
                let ok = (&raw const NETWORK_MAC).read().is_some_and(|mac| {
                    (14..=packet.len() as u64).contains(&b)
                    && copy_from_user(process, a, &mut packet[..b as usize])
                    && network_allowed(process, &packet[..b as usize], true, mac)
                    && ne2000::send_frame(&packet[..b as usize]).is_ok()
                });
                frame.add(14).write(if ok { b } else { u64::MAX });
            }
            #[cfg(feature = "network")]
            abi::NETWORK_RECEIVE => {
                let mut packet = [0u8; abi::NETWORK_FRAME_BYTES];
                let result = if (&raw const NETWORK_MAC).read().is_some()
                    && b == packet.len() as u64 && user_range(process, a, b, true) {
                    ne2000::receive_frame(&mut packet).ok().and_then(|n| {
                        let n = n.unwrap_or(0);
                        let mac = (&raw const NETWORK_MAC).read().unwrap();
                        if n != 0 && !network_allowed(process, &packet[..n], false, mac) { return Some(0); }
                        copy_to_user(process, a, &packet[..n]).then_some(n as u64)
                    })
                } else { None };
                frame.add(14).write(result.unwrap_or(u64::MAX));
            }
            abi::AUDIT_READ => {
                if a == 0 {
                    frame.add(14).write((*(&raw const AUDIT)).next_sequence());
                } else {
                    let record = (*(&raw const AUDIT)).read(a).map(|e| abi::AuditRecord {
                        sequence: e.sequence, tick: e.tick, process: e.process, kind: e.kind, detail: e.detail,
                    });
                    let ok = record.is_some_and(|e| write_user(process, b, e));
                    frame.add(14).write(if ok { 0 } else { u64::MAX });
                }
            }
            abi::RANDOM_BYTES => {
                let mut bytes = [0u8; 256];
                let ok = b <= bytes.len() as u64 && user_range(process, a, b, true)
                    && random_bytes(&mut bytes[..b as usize]) && copy_to_user(process, a, &bytes[..b as usize]);
                bytes.fill(0);
                frame.add(14).write(if ok { b } else { u64::MAX });
            }
            abi::SESSION_INFO => {
                let ok = session::identity().is_some_and(|id| {
                    let mut info = abi::SessionInfo { uid: id.uid, gid: id.gid, admin: u32::from(id.admin),
                        name_bytes: id.name().len() as u32, name: [0; 32] };
                    info.name[..id.name().len()].copy_from_slice(id.name());
                    write_user(process, a, info)
                });
                frame.add(14).write(if ok { 0 } else { u64::MAX });
            }
            abi::SESSION_CONTROL => {
                match a {
                    0 => {
                        session::lock();
                        frame.add(14).write(0);
                        return schedule(frame as usize);
                    }
                    1 => {
                        // End the whole process, whichever thread asked. This also
                        // stops the second thread and closes its file handles.
                        session::logout();
                        finish_user(0, 0);
                        return schedule(frame as usize);
                    }
                    _ => { frame.add(14).write(u64::MAX); }
                }
            }
            abi::POWER_OFF => {
                let control = (&raw const POWER_CONTROL).read();
                if let Some(control) = control.filter(|&c| acpi_hw::ready(c)) {
                    if storage_io::sync_for_shutdown() {
                        audit(process, EventKind::PowerOff, 0);
                        serial(b"ZIYOU native: storage synchronized, requesting ACPI S5\n");
                        acpi_hw::request(control);
                        let start = clock::now(0);
                        for _ in 0..50_000_000 {
                            if !clock::calibrated() || clock::now(0).saturating_sub(start) >= 1_000_000_000 { break; }
                            core::hint::spin_loop();
                        }
                        serial(b"ZIYOU native: ACPI power-off failed\n");
                    }
                }
                frame.add(14).write(u64::MAX);
            }
            _ => {
                frame.add(14).write(u64::MAX);
            }
        }
        frame as usize
    }
}

/// An application's output line is unfinished. Used in authenticated builds.
static APPLICATION_LINE: AtomicBool = AtomicBool::new(false);

/// Write text from user mode. Control bytes could drive the operator's terminal,
/// so only printable ASCII, tabs and newlines pass. Authenticated builds also
/// mark every line, so an application cannot imitate the serial login prompt.
fn application_output(bytes: &[u8]) {
    for &b in bytes {
        if session::ENABLED && !APPLICATION_LINE.load(Ordering::Relaxed) {
            serial(b"app: ");
        }
        interrupts::out(0x3f8, zi_native_kernel::console::printable(b));
        APPLICATION_LINE.store(session::ENABLED && b != b'\n', Ordering::Relaxed);
    }
}

fn serial(bytes: &[u8]) {
    if APPLICATION_LINE.swap(false, Ordering::Relaxed) {
        interrupts::out(0x3f8, b'\n');
    }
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
#[cfg(feature = "crash-test")]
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
        session::check_idle();
        let elapsed = *(&raw const INTERVAL);
        let now = TICKS.fetch_add(elapsed, Ordering::Relaxed).wrapping_add(elapsed);
        if random::periodic_reseed(now) && !RESEED_REPORTED.swap(true, Ordering::Relaxed) {
            serial(b"ZIYOU native: runtime entropy reseeded\n");
        }
        if video::active() && video::has_event() { wake_input_waiters(); }
        let workers_idle = DONE[0].load(Ordering::Acquire) && DONE[1].load(Ordering::Acquire);
        let mut interval = if workers_idle { 50 } else { 1 };
        for slot in 0..2 {
            if !USER_DONE[slot].load(Ordering::Acquire)
                && (*(&raw const WAITING_EVENT))[slot] == Wait::None
            {
                let wake = (*(&raw const WAKE_AT))[slot];
                let remaining = wake.wrapping_sub(now) as i64;
                interval = interval.min(if remaining <= 0 { 1 } else { remaining as u64 });
            }
        }
        *(&raw mut INTERVAL) = interval;
        interrupts::out(0x20, 0x20);
        interrupts::arm_timer(interval as u16);
        schedule(frame)
    }
}

/// Called with interrupts disabled after the input controller has been polled.
unsafe fn wake_input_waiters() {
    unsafe {
        for slot in 0..2 {
            if (*(&raw const WAITING_INPUT))[slot] {
                (*(&raw mut WAITING_INPUT))[slot] = false;
                (*(&raw mut WAKE_AT))[slot] = 0;
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn native_input_interrupt(frame: usize, irq: u64) -> usize {
    if INPUT_INTERRUPTS.fetch_add(1, Ordering::Relaxed) == 0 {
        serial(b"ZIYOU native: PS/2 input interrupt\n");
    }
    if video::has_event() { session::activity(); unsafe { wake_input_waiters(); } }
    if irq == 12 { interrupts::out(0xa0, 0x20); }
    interrupts::out(0x20, 0x20);
    unsafe { schedule(frame) }
}

#[cfg(not(feature = "crash-test"))]
#[unsafe(no_mangle)]
extern "C" fn native_fault(frame: *const u64) -> ! {
    // Keep addresses and register contents out of the default serial console.
    serial(b"ZIYOU native: fatal fault vector=");
    number(unsafe { frame.read() });
    serial(b"\n");
    stop()
}

#[cfg(feature = "crash-test")]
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
extern "C" fn _start(info: *mut BootInfo) -> ! {
    serial_init();
    serial(b"ZIYOU native: x86-64 kernel entered\n");
    if info.is_null() {
        fatal(b"missing boot information");
    }
    let info = unsafe { &mut *info };
    if info.magic != MAGIC
        || info.version != VERSION
        || info.flags & !(zi_native_kernel::protocol::HAS_ENTROPY | zi_native_kernel::protocol::RANDOMIZED_KERNEL) != 0
        || info.stack_bytes != 9 * 4096
        || info
            .kernel_base
            .checked_add(info.kernel_bytes)
            .is_none_or(|e| e > 0x1_0000_0000)
    {
        fatal(b"invalid boot information");
    }
    if (1..=16384).contains(&info.display_width) && (1..=16384).contains(&info.display_height) {
        FIRMWARE_DISPLAY.store(u64::from(info.display_width) | (u64::from(info.display_height) << 32), Ordering::Relaxed);
        serial(b"ZIYOU native: firmware display ");
        number(u64::from(info.display_width));
        serial(b"x");
        number(u64::from(info.display_height));
        serial(b"\n");
    }
    if session::ENABLED && info.flags & (zi_native_kernel::protocol::HAS_ENTROPY | zi_native_kernel::protocol::RANDOMIZED_KERNEL)
        != zi_native_kernel::protocol::HAS_ENTROPY | zi_native_kernel::protocol::RANDOMIZED_KERNEL {
        fatal(b"authenticated sessions require boot entropy and a randomized kernel");
    }
    if !unsafe { fpu::initialize() } {
        fatal(b"ZIYOU native: SSE2 and FXSR are required");
    }
    unsafe {
        let mut seed = info.entropy;
        let available = info.flags & zi_native_kernel::protocol::HAS_ENTROPY != 0;
        let dest = info.entropy.as_mut_ptr();
        for i in 0..32 { dest.add(i).write_volatile(0); }
        random::initialize(&mut seed, available);
    }
    #[cfg(feature = "stack-protector")]
    {
        let mut bytes = [0u8; 8];
        if !random_bytes(&mut bytes) { fatal(b"stack protection requires boot entropy"); }
        let guard = u64::from_le_bytes(bytes) & !0xff;
        zi_native_security::accounts::clear_secret(&mut bytes);
        if guard == 0 { fatal(b"invalid stack guard entropy"); }
        unsafe { ptr::write_volatile(&raw mut __stack_chk_guard, guard); }
        serial(b"ZIYOU native: randomized stack canary initialized\n");
    }
    if !cpu_features() {
        fatal(b"ZIYOU native: NX is required");
    }
    let Some(disabled) = pci::quarantine_bus_masters() else {
        fatal(b"cannot disable unclaimed PCI bus mastering");
    };
    serial(b"ZIYOU native: disabled unclaimed PCI bus masters=");
    number(disabled as u64);
    serial(b"\n");
    clock::initialize();
    #[cfg(feature = "network")]
    {
        if !clock::calibrated() { fatal(b"network firewall requires a calibrated clock"); }
        let Some(policy) = zi_native_kernel::firewall::Policy::parse(include_bytes!(concat!(env!("OUT_DIR"), "/network.policy")))
            else { fatal(b"invalid network policy"); };
        unsafe { (&raw mut FIREWALL).write(Some(zi_native_kernel::firewall::Firewall::new(policy))); }
    }
    serial(if fpu::avx_enabled() {
        b"ZIYOU native: SIMD context switching enabled (AVX)\n"
    } else {
        b"ZIYOU native: SIMD context switching enabled (SSE2)\n"
    });
    let guards = unsafe { guards(info.stack_guard) };
    if !unsafe { paging::install(&guards) } {
        fatal(b"page table setup failed");
    }
    let power = acpi_hw::FirmwareTables::new(info)
        .and_then(|memory| zi_native_kernel::acpi::discover(&memory, info.acpi_rsdp));
    unsafe { (&raw mut POWER_CONTROL).write(power); }
    serial(if power.is_some() { b"ZIYOU native: ACPI S5 available\n" }
        else { b"ZIYOU native: ACPI S5 unavailable\n" });
    unsafe { enable_cpu_protections(); }
    serial(b"ZIYOU native: W^X and stack guard enabled\n");
    if !unsafe { initialize_frames(info) } {
        fatal(b"physical allocator self-test failed");
    }
    serial(b"ZIYOU native: frame allocation self-test passed\n");
    let ring0_stack = unsafe { kernel_stack(0) };
    let emergency =
        unsafe { ptr::addr_of!((*(&raw const EMERGENCY_STACK)).data) as u64 + STACK_BYTES as u64 };
    unsafe {
        let [code, data] = interrupts::trampoline();
        if !paging::install_entry(code, data, emergency) {
            fatal(b"user page table setup failed");
        }
        interrupts::install(ring0_stack, emergency);
        enable_speculation_controls();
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
    if !unsafe { user_protection_tests() } { fatal(b"supervisor protection self-test failed"); }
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
    // The page exists in the kernel's tables. A user fault with the present bit
    // clear shows that the running user tables did not contain it.
    if KERNEL_READ_ERROR.load(Ordering::Relaxed) != 4 {
        fatal(b"kernel page table isolation self-test failed");
    }
    serial(b"ZIYOU native: kernel page table isolation passed\n");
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
    #[cfg(feature = "canary-test")]
    {
        serial(b"ZIYOU native: testing stack canary\n");
        trigger_canary_test();
        fatal(b"stack canary test failed to detect corruption");
    }
    if !APP.is_empty() {
      loop {
        // Build the optional application with interrupts disabled so the scheduler
        // never observes a partially initialized address space or interrupt frame.
        unsafe {
            asm!("cli", options(nomem, nostack));
        }
        if session::ENABLED { session::authenticate(false); }
        unsafe {
            *(&raw mut CONFORMANCE) = false;
            *(&raw mut MAILBOX) = [None; 2];
            *(&raw mut WAKE_AT) = [0; 2];
            *(&raw mut WAITING_INPUT) = [false; 2];
            *(&raw mut WAITING_EVENT) = [Wait::None; 2];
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
            if session::locked() {
                unsafe { asm!("cli", options(nomem, nostack)); }
                session::authenticate(true);
                unsafe { asm!("sti", options(nomem, nostack)); }
                continue;
            }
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
        if session::ENABLED {
            session::logout();
            continue;
        }
        unsafe {
            asm!("sti", options(nomem, nostack));
        }
        break;
      }
    } else if session::ENABLED {
        fatal(b"authenticated build requires a desktop application");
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
    #[cfg(feature = "crash-test")]
    if let Some(location) = info.location() {
        serial(b" at ");
        serial(location.file().as_bytes());
        serial(b":");
        number(location.line() as u64);
    }
    #[cfg(not(feature = "crash-test"))]
    let _ = info;
    fatal(b"")
}
