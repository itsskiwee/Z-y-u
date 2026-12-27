use core::{arch::asm, mem::size_of, ptr};

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Gate {
    low: u16,
    selector: u16,
    ist: u8,
    flags: u8,
    middle: u16,
    high: u32,
    reserved: u32,
}
impl Gate {
    const EMPTY: Self = Self {
        low: 0,
        selector: 0,
        ist: 0,
        flags: 0,
        middle: 0,
        high: 0,
        reserved: 0,
    };
    fn interrupt(address: usize) -> Self {
        Self {
            low: address as u16,
            selector: 8,
            ist: 0,
            flags: 0x8e,
            middle: (address >> 16) as u16,
            high: (address >> 32) as u32,
            reserved: 0,
        }
    }
}
#[repr(C, packed)]
struct Descriptor {
    limit: u16,
    base: u64,
}
#[repr(C, align(16))]
struct Tss([u8; 104]);

/// Values the trap stubs need before they reach the kernel's page tables.
/// The field offsets are repeated in interrupts.S.
#[repr(C)]
struct TrapState {
    kernel_root: u64,
    user_root: u64,
    kernel_stack: u64,
    entry_stack: u64,
    master_root: u64,
    clear_buffers: u8,
    reserved: u8,
    data_selector: u16,
}

/// The only kernel data mapped while user code runs. Page alignment keeps
/// unrelated kernel data out of these pages. Its addresses are not secrets
/// that isolation can protect, because the processor needs them mapped.
#[repr(C, align(4096))]
struct Trampoline {
    state: TrapState,
    gdt: [u64; 7],
    tss: Tss,
    idt: IdtPage,
    stack: EntryStack,
}
#[repr(C, align(4096))]
struct IdtPage([Gate; 256]);
#[repr(C, align(4096))]
struct EntryStack([u8; 4096]);

#[unsafe(no_mangle)]
static mut native_trampoline: Trampoline = Trampoline {
    state: TrapState {
        kernel_root: 0,
        user_root: 0,
        kernel_stack: 0,
        entry_stack: 0,
        master_root: 0,
        clear_buffers: 0,
        reserved: 0,
        data_selector: 16,
    },
    // Set the accessed bits up front so the CPU never writes these entries.
    gdt: [
        0,
        0x00af9b000000ffff,
        0x00cf93000000ffff,
        0x00cff3000000ffff,
        0x00affb000000ffff,
        0,
        0,
    ],
    tss: Tss([0; 104]),
    idt: IdtPage([Gate::EMPTY; 256]),
    stack: EntryStack([0; 4096]),
};
const _: () = assert!(size_of::<Trampoline>() == 3 * 4096);

unsafe extern "C" {
    static exception_vectors: [usize; 32];
    fn native_irq0();
    fn native_irq1();
    fn native_irq12();
    fn native_irq7();
    fn native_irq15();
    static native_trampoline_start: u8;
    static native_trampoline_end: u8;
    fn native_int80();
}

pub fn out(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}

/// Set the kernel stack that receives the next trap frame from ring 3.
pub unsafe fn set_kernel_stack(stack: u64) {
    unsafe { (&raw mut native_trampoline.state.kernel_stack).write(stack); }
}

/// Set the page tables used inside and outside the kernel for user code.
pub unsafe fn set_roots(kernel: u64, user: u64) {
    unsafe {
        (&raw mut native_trampoline.state.kernel_root).write(kernel);
        (&raw mut native_trampoline.state.user_root).write(user);
    }
}

/// Overwrite CPU buffers with VERW on every return to user mode.
pub unsafe fn clear_buffers_on_exit() {
    unsafe { (&raw mut native_trampoline.state.clear_buffers).write(1); }
}

/// Code and data ranges that must stay mapped while user code runs.
pub fn trampoline() -> [(u64, u64); 2] {
    let data = &raw const native_trampoline as u64;
    [
        (&raw const native_trampoline_start as u64, &raw const native_trampoline_end as u64),
        (data, data + size_of::<Trampoline>() as u64),
    ]
}

pub unsafe fn install(ring0_stack: u64, emergency_stack: u64) {
    unsafe {
        let entry_stack = &raw const native_trampoline.stack as u64 + size_of::<EntryStack>() as u64;
        set_kernel_stack(ring0_stack);
        (&raw mut native_trampoline.state.entry_stack).write(entry_stack);
        (&raw mut native_trampoline.state.master_root).write(super::paging::master_root());
        let tss = (&raw mut native_trampoline.tss).cast::<u8>();
        ptr::write_unaligned(tss.add(4).cast::<u64>(), entry_stack);
        ptr::write_unaligned(tss.add(36).cast::<u64>(), emergency_stack); // IST1 for fatal exceptions
        ptr::write_unaligned(tss.add(102).cast::<u16>(), 104); // no I/O permission bitmap
        let base = tss as u64;
        let low = 103 | ((base & 0xffffff) << 16) | (0x89 << 40) | (((base >> 24) & 0xff) << 56);
        let gdt = (&raw mut native_trampoline.gdt).cast::<u64>();
        gdt.add(5).write(low);
        gdt.add(6).write(base >> 32);
    }
    let gdtr = Descriptor {
        limit: (size_of::<[u64; 7]>() - 1) as u16,
        base: unsafe { &raw const native_trampoline.gdt } as u64,
    };
    unsafe {
        asm!("cli", "lgdt [{gdt}]", "push 8", "lea rax, [rip + 2f]", "push rax", "retfq",
            "2:", "mov ax, 16", "mov ds, ax", "mov es, ax", "mov ss, ax",
            gdt = in(reg) &gdtr, out("rax") _, options());
        asm!("ltr ax", in("ax") 0x28u16, options(nostack));
        let idt = (&raw mut native_trampoline.idt).cast::<Gate>();
        for i in 0..32 {
            idt.add(i).write(Gate::interrupt(exception_vectors[i]));
        }
        // NMI, double fault and machine check can interrupt the trap stubs.
        for vector in [2, 8, 18] { (*idt.add(vector)).ist = 1; }
        idt.add(32)
            .write(Gate::interrupt(native_irq0 as *const () as usize));
        idt.add(33).write(Gate::interrupt(native_irq1 as *const () as usize));
        idt.add(44).write(Gate::interrupt(native_irq12 as *const () as usize));
        idt.add(39).write(Gate::interrupt(native_irq7 as *const () as usize));
        idt.add(47).write(Gate::interrupt(native_irq15 as *const () as usize));
        let mut syscall = Gate::interrupt(native_int80 as *const () as usize);
        syscall.flags = 0xee; // callable from ring 3
        idt.add(128).write(syscall);
        let idtr = Descriptor {
            limit: (size_of::<[Gate; 256]>() - 1) as u16,
            base: idt as u64,
        };
        asm!("lidt [{0}]", in(reg) &idtr, options(readonly, nostack, preserves_flags));
    }
    // Remap the legacy PIC and mask every interrupt except the timer.
    for (port, value) in [
        (0x20, 0x11),
        (0xa0, 0x11),
        (0x21, 0x20),
        (0xa1, 0x28),
        (0x21, 4),
        (0xa1, 2),
        (0x21, 1),
        (0xa1, 1),
        (0x21, 0xfe),
        (0xa1, 0xff),
    ] {
        out(port, value);
    }
}

/// Unmask the PS/2 keyboard, cascade and auxiliary interrupts after setup.
pub fn enable_input() {
    out(0xa1, 0xef);
    out(0x21, 0xf8);
}

/// Channel 0 in one-shot mode. One wakeup covers the whole idle interval.
pub fn arm_timer(milliseconds: u16) {
    let count = ((1_193_182u32 * u32::from(milliseconds)) / 1000).clamp(1, 65535) as u16;
    out(0x43, 0x30);
    out(0x40, count as u8);
    out(0x40, (count >> 8) as u8);
}
