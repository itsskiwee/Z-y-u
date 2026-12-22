//! Per-thread x87, SSE and, when available, AVX state.
//!
//! The kernel target uses soft float. Interrupt handlers therefore leave the
//! current thread's state untouched until the scheduler switches threads.
use core::{
    arch::{
        asm,
        x86_64::{__cpuid, __cpuid_count},
    },
    sync::atomic::{AtomicBool, Ordering},
};

const THREAD_COUNT: usize = 5;
const STATE_BYTES: usize = 1024;
static XSAVE: AtomicBool = AtomicBool::new(false);

#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct State([u8; STATE_BYTES]);

impl State {
    const fn initial() -> Self {
        let mut bytes = [0; STATE_BYTES];
        // Initial x87 control word and MXCSR for FXRSTOR.
        bytes[0] = 0x7f;
        bytes[1] = 0x03;
        bytes[24] = 0x80;
        bytes[25] = 0x1f;
        Self(bytes)
    }
}

static mut STATES: [State; THREAD_COUNT] = [State::initial(); THREAD_COUNT];

/// Enable the state components managed by this kernel before interrupts start.
pub unsafe fn initialize() -> bool {
    let features = __cpuid(1);
    if features.edx & (1 << 26) == 0 || features.edx & (1 << 24) == 0 {
        return false;
    }
    unsafe {
        let mut cr0: u64;
        let mut cr4: u64;
        asm!("mov {}, cr0", out(reg) cr0, options(nostack));
        cr0 = (cr0 & !((1 << 2) | (1 << 3))) | (1 << 1) | (1 << 5);
        asm!("mov cr0, {}", in(reg) cr0, options(nostack));
        asm!("mov {}, cr4", out(reg) cr4, options(nostack));
        cr4 |= (1 << 9) | (1 << 10);
        let xsave = __cpuid(0).eax >= 0x0d
            && features.ecx & (1 << 26) != 0
            && features.ecx & (1 << 28) != 0
            && __cpuid_count(0x0d, 0).eax & 7 == 7
            && {
                let avx = __cpuid_count(0x0d, 2);
                avx.ebx as usize + avx.eax as usize <= STATE_BYTES
            };
        if xsave {
            cr4 |= 1 << 18;
        }
        asm!("mov cr4, {}", in(reg) cr4, options(nostack));
        if xsave {
            asm!("xsetbv", in("ecx") 0u32, in("eax") 7u32, in("edx") 0u32, options(nostack));
            XSAVE.store(true, Ordering::Relaxed);
        }
        restore(0);
    }
    true
}

pub fn avx_enabled() -> bool {
    XSAVE.load(Ordering::Relaxed)
}

unsafe fn save(index: usize) {
    let state = unsafe { (&raw mut STATES).cast::<State>().add(index) };
    if avx_enabled() {
        unsafe {
            asm!("xsave64 [{}]", in(reg) state, in("eax") 7u32, in("edx") 0u32, options(nostack));
        }
    } else {
        unsafe {
            asm!("fxsave64 [{}]", in(reg) state, options(nostack));
        }
    }
}

unsafe fn restore(index: usize) {
    let state = unsafe { (&raw const STATES).cast::<State>().add(index) };
    if avx_enabled() {
        unsafe {
            asm!("xrstor64 [{}]", in(reg) state, in("eax") 7u32, in("edx") 0u32, options(nostack));
        }
    } else {
        unsafe {
            asm!("fxrstor64 [{}]", in(reg) state, options(nostack));
        }
    }
}

/// Called with interrupts disabled on the single active CPU.
pub unsafe fn switch(current: usize, next: usize) {
    unsafe {
        save(current);
        restore(next);
    }
}

/// Reset a reused thread slot to its initial state.
pub unsafe fn reset(index: usize) {
    unsafe {
        (&raw mut STATES)
            .cast::<State>()
            .add(index)
            .write(State::initial());
    }
}
