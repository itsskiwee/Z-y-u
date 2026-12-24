//! Single-CPU kernel CSPRNG with periodic hardware-assisted reseeding.
use core::arch::{asm, x86_64::{__cpuid, __cpuid_count}};
use zi_native_kernel::random_core::Generator;
use zi_native_security::accounts::clear_secret;

// Access only before interrupts start or with interrupts disabled.
static mut GENERATOR: Generator = Generator::new();
static mut NEXT_RESEED: u64 = 60_000;
const RESEED_INTERVAL: u64 = 60_000;

pub unsafe fn initialize(seed: &mut [u8; 32], available: bool) {
    unsafe { (&mut *(&raw mut GENERATOR)).initialize(seed, available); }
}

pub unsafe fn fill(bytes: &mut [u8]) -> bool {
    unsafe { (&mut *(&raw mut GENERATOR)).fill(bytes) }
}

fn hardware_word(seed: bool) -> Option<u64> {
    // Both instructions report availability through the carry flag. Bound
    // retries so a depleted hardware source cannot stall the scheduler.
    for _ in 0..8 {
        let (word, ok): (u64, u8);
        unsafe {
            if seed {
                asm!("rdseed {word}", "setc {ok}", word = out(reg) word,
                    ok = out(reg_byte) ok, options(nostack));
            } else {
                asm!("rdrand {word}", "setc {ok}", word = out(reg) word,
                    ok = out(reg_byte) ok, options(nostack));
            }
        }
        if ok != 0 { return Some(word); }
    }
    None
}

fn hardware_entropy(seed: bool, bytes: &mut [u8; 32]) -> bool {
    let mut previous = None;
    for chunk in bytes.chunks_exact_mut(8) {
        let Some(word) = hardware_word(seed) else { clear_secret(bytes); return false; };
        if previous == Some(word) { clear_secret(bytes); return false; }
        chunk.copy_from_slice(&word.to_le_bytes());
        previous = Some(word);
    }
    true
}

/// Called from the timer interrupt. A failed source leaves the existing
/// generator intact and is retried at the next interval.
pub unsafe fn periodic_reseed(now: u64) -> bool {
    unsafe {
        if (now.wrapping_sub(*(&raw const NEXT_RESEED)) as i64) < 0 { return false; }
        (&raw mut NEXT_RESEED).write(now.wrapping_add(RESEED_INTERVAL));
        let rdseed = __cpuid(0).eax >= 7 && __cpuid_count(7, 0).ebx & (1 << 18) != 0;
        let rdrand = __cpuid(1).ecx & (1 << 30) != 0;
        let mut entropy = [0; 32];
        let available = (rdseed && hardware_entropy(true, &mut entropy))
            || (rdrand && hardware_entropy(false, &mut entropy));
        let reseeded = if available {
            (&mut *(&raw mut GENERATOR)).reseed(&mut entropy)
        } else { false };
        clear_secret(&mut entropy);
        reseeded
    }
}
