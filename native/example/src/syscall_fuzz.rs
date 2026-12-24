//! Deterministic malformed syscall regression tests in a disposable process.
use ziy_native_sdk as sys;

fn call(number: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
    let result: u64;
    unsafe {
        core::arch::asm!("int 0x80", inlateout("rax") number => result,
            in("rdi") a, in("rsi") b, in("rdx") c, in("r8") d);
    }
    result
}

pub fn run() -> u64 {
    // Applications without the desktop's power capability cannot shut down.
    if call(sys::POWER_OFF, 0, 0, 0, 0) != u64::MAX { return 61; }
    let mut random = 0x8329_7b51_6d42_10efu64;
    let invalid = [0, 1, 0x1000, 0x7f_ffff_ffff, 0x8000_0000_0000, u64::MAX];
    for i in 0..4096 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let address = invalid[i % invalid.len()];
        let length = (random & 255) + 1;
        // These calls cannot succeed with the supplied pointer or bounds.
        for (number, a, b, c, d) in [
            (sys::WRITE, address, length, 0, 0),
            (sys::RANDOM_BYTES, address, length, 0, 0),
            (sys::MEMORY_PROFILE, address, 0, 0, 0),
            (sys::THREAD_CREATE, address, random, 0, 0),
            (sys::FILE_OPEN, address, length, random, 0),
            (sys::MAKE_DIRECTORY, address, length, 0, 0),
            (sys::REMOVE_PATH, address, length, 0, 0),
            (sys::FILE_READ, u64::MAX, address, length, 0),
            (sys::FILE_WRITE, u64::MAX, address, length, 0),
            (sys::FILE_SEEK, u64::MAX, random, 0, 0),
            (sys::FILE_CLOSE, u64::MAX, 0, 0, 0),
            (sys::MAP_FILE, u64::MAX, random, random, 0),
            (sys::MAP_ANONYMOUS, u64::MAX, 0, 0, 0),
            (sys::MAP_REGION, address, u64::MAX, u64::MAX, 0),
            (sys::UNMAP_REGION, address, u64::MAX, 0, 0),
            (sys::PROTECT_REGION, address, u64::MAX, random, 0),
            (sys::MEMORY_LIMIT, u64::MAX, 0, 0, 0),
            (sys::PROCESS_INFO, 0, address, 0, 0),
            (sys::VIDEO_PRESENT_BAND, address, random, 0, 0),
            (sys::FIRMWARE_DISPLAY_INFO, 0, 0, 0, 0),
            (1000 + (random & 0xffff), random, random, random, random),
        ] {
            if call(number, a, b, c, d) != u64::MAX { return 61; }
        }
    }
    let _ = sys::write(b"ZIYOU native: malformed syscall regression passed\n");
    0
}
