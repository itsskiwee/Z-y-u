//! Monotonic nanoseconds from the TSC, calibrated against PIT channel 2.
use core::{
    arch::{asm, x86_64::_rdtsc},
    sync::atomic::{AtomicU64, Ordering},
};

static START: AtomicU64 = AtomicU64::new(0);
static HZ: AtomicU64 = AtomicU64::new(0);
static LAST: AtomicU64 = AtomicU64::new(0);
fn input(port: u16) -> u8 {
    let v: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack));
    }
    v
}
fn output(port: u16, v: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack));
    }
}
/// Calibrate once before interrupts are enabled. Failure falls back to PIT ticks.
pub fn initialize() {
    let old = input(0x61);
    output(0x61, old & !3);
    output(0x43, 0xb0);
    let count = 11932u16; // approximately 10 ms
    output(0x42, count as u8);
    output(0x42, (count >> 8) as u8);
    let start = unsafe { _rdtsc() };
    output(0x61, (old & !2) | 1);
    let mut elapsed = 0;
    for _ in 0..20_000_000 {
        if input(0x61) & 0x20 != 0 {
            elapsed = unsafe { _rdtsc() }.wrapping_sub(start);
            break;
        }
    }
    output(0x61, old);
    if elapsed != 0 {
        let hz = (u128::from(elapsed) * 1_193_182 / u128::from(count)) as u64;
        if hz != 0 {
            HZ.store(hz, Ordering::Relaxed);
            START.store(unsafe { _rdtsc() }, Ordering::Relaxed);
        }
    }
}
pub fn now(ticks: u64) -> u64 {
    let hz = HZ.load(Ordering::Relaxed);
    let ns = if hz == 0 {
        ticks.saturating_mul(1_000_000)
    } else {
        let delta = unsafe { _rdtsc() }.wrapping_sub(START.load(Ordering::Relaxed));
        ((u128::from(delta) * 1_000_000_000) / u128::from(hz)).min(u128::from(u64::MAX)) as u64
    };
    LAST.fetch_max(ns, Ordering::Relaxed).max(ns)
}
pub fn calibrated() -> bool { HZ.load(Ordering::Relaxed) != 0 }
