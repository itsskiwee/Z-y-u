#![no_std]
#![no_main]

use core::{panic::PanicInfo, ptr};
use ziy_native_sdk as sys;

// Boot-time conformance program. Its test pages are supplied by the kernel.
const DEMAND: *mut u64 = 0x8000100000 as *mut u64;
const COW_A: *mut u64 = 0x8000101000 as *mut u64;
const COW_B: *mut u64 = 0x8000102000 as *mut u64;
static mut PRIVATE_DATA: u64 = 0x1234;

// Use distinct values in the same SIMD registers in both processes, then
// force a switch. The register contents must survive the intervening process.
fn test_simd(id: u64) -> bool {
    let features = sys::cpu_features();
    if features & sys::FEATURE_SSE2 == 0 {
        return false;
    }
    let input = [id; 4];
    let mut output = [0u64; 4];
    unsafe {
        if features & sys::FEATURE_AVX != 0 {
            core::arch::asm!("vmovdqu ymm0, [{p}]", p = in(reg) input.as_ptr(), options(nostack));
        } else {
            core::arch::asm!("movdqu xmm0, [{p}]", p = in(reg) input.as_ptr(), options(nostack));
        }
        sys::yield_now();
        if features & sys::FEATURE_AVX != 0 {
            core::arch::asm!("vmovdqu [{p}], ymm0", p = in(reg) output.as_mut_ptr(), options(nostack));
            output == input
        } else {
            core::arch::asm!("movdqu [{p}], xmm0", p = in(reg) output.as_mut_ptr(), options(nostack));
            output[..2] == input[..2]
        }
    }
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
extern "C" fn _start() -> ! {
    if sys::ticks() == 0 {
        sys::exit(1);
    }
    let id = sys::process_id();
    if !(1..=2).contains(&id) {
        sys::exit(6);
    }
    let Ok(Some(info)) = sys::process_info((id - 1) as usize) else { sys::exit(23); };
    if info.id != id || info.state != sys::PROCESS_RUNNING || info.threads != 1
        || info.committed_pages == 0 || info.peak_pages < info.committed_pages
        || info.limit_pages < info.committed_pages || sys::process_info(2) != Ok(None)
        || unsafe { sys::raw_call(sys::PROCESS_INFO, id - 1, 0x1000) } != -1
    {
        sys::exit(24);
    }
    if !test_simd(id) {
        sys::exit(21);
    }
    let before = sys::monotonic_ns();
    sys::yield_now();
    if sys::monotonic_ns() < before {
        sys::exit(22);
    }
    let Some(all) = sys::map_anonymous(sys::MAX_ANONYMOUS_PAGES) else {
        sys::exit(19);
    };
    unsafe {
        if sys::map_anonymous(1).is_some()
            || sys::unmap(all, sys::MAX_ANONYMOUS_PAGES).is_err()
            || sys::unmap(all, 1).is_ok()
            || sys::raw_call(sys::MAP_ANONYMOUS, u64::MAX, 0) != -1
        {
            sys::exit(20);
        }
    }
    let Some(memory) = sys::map_anonymous(2) else {
        sys::exit(11);
    };
    unsafe {
        if ptr::read_volatile(memory) != 0 {
            sys::exit(12);
        }
        ptr::write_volatile(memory.add(sys::PAGE_BYTES), 0x5a);
        if ptr::read_volatile(memory.add(sys::PAGE_BYTES)) != 0x5a
            || sys::unmap(memory.add(1), 2).is_ok()
            || sys::unmap(memory, 2).is_err()
        {
            sys::exit(13);
        }
    }
    let Some(reused) = sys::map_anonymous(2) else {
        sys::exit(14);
    };
    unsafe {
        if reused != memory || ptr::read_volatile(reused) != 0 || sys::unmap(reused, 2).is_err() {
            sys::exit(15);
        }
    }
    if sys::map_anonymous(0).is_some() {
        sys::exit(16);
    }
    // Both processes initially share the writable ELF data page.
    unsafe {
        let data = ptr::addr_of_mut!(PRIVATE_DATA);
        if ptr::read_volatile(data) != 0x1234 {
            sys::exit(17);
        }
        ptr::write_volatile(data, id);
        sys::yield_now();
        if ptr::read_volatile(data) != id {
            sys::exit(18);
        }
    }
    unsafe {
        ptr::write_volatile(DEMAND, id);
        if ptr::read_volatile(COW_A) != 0x1234 {
            sys::exit(2);
        }
        ptr::write_volatile(COW_B, 0x5678);
        if ptr::read_volatile(COW_A) != 0x1234 {
            sys::exit(3);
        }
        if sys::raw_call(sys::WRITE, 0x1000, 1) != -1 {
            sys::exit(4);
        }
    }
    // The two processes take opposite sides of a blocking exchange.
    let message = if id == 1 {
        let Ok(value) = sys::receive_wait() else { sys::exit(9); };
        if sys::send(2, 100).is_err() { sys::exit(7); }
        value
    } else {
        if sys::send(1, 200).is_err() { sys::exit(7); }
        let Ok(value) = sys::receive_wait() else { sys::exit(9); };
        value
    };
    if message != (3 - id) * 100 || unsafe { ptr::read_volatile(DEMAND) } != id {
        sys::exit(8);
    }
    let message = b"native user syscall passed\n";
    if sys::write(message) != Ok(message.len()) {
        sys::exit(5);
    }
    // The second conformance process deliberately touches a supervisor page.
    if id == 2 {
        unsafe {
            ptr::read_volatile(0x1000 as *const u8);
        }
        sys::exit(10); // reaching this line means isolation failed
    }
    sys::exit(0)
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    sys::exit(255)
}
