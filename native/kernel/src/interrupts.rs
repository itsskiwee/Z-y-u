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
// Set the accessed bits up front so the CPU never writes the read-only GDT.
static mut GDT: [u64; 7] = [
    0,
    0x00af9b000000ffff,
    0x00cf93000000ffff,
    0x00cff3000000ffff,
    0x00affb000000ffff,
    0,
    0,
];
#[repr(C, align(16))]
struct Tss([u8; 104]);
static mut TSS: Tss = Tss([0; 104]);
static mut IDT: [Gate; 256] = [Gate::EMPTY; 256];

unsafe extern "C" {
    static exception_vectors: [usize; 32];
    fn native_irq0();
    fn native_irq1();
    fn native_irq12();
    fn native_int80();
}

pub fn out(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}

/// Set the kernel stack used for the next transition from ring 3.
pub unsafe fn set_kernel_stack(stack: u64) {
    unsafe {
        ptr::write_unaligned((&raw mut TSS).cast::<u8>().add(4).cast::<u64>(), stack);
    }
}

pub unsafe fn install(ring0_stack: u64, emergency_stack: u64) {
    unsafe {
        let tss = (&raw mut TSS).cast::<u8>();
        ptr::write_unaligned(tss.add(4).cast::<u64>(), ring0_stack);
        ptr::write_unaligned(tss.add(36).cast::<u64>(), emergency_stack); // IST1 for double faults
        ptr::write_unaligned(tss.add(102).cast::<u16>(), 104); // no I/O permission bitmap
        let base = tss as u64;
        let low = 103 | ((base & 0xffffff) << 16) | (0x89 << 40) | (((base >> 24) & 0xff) << 56);
        (&raw mut GDT).cast::<u64>().add(5).write(low);
        (&raw mut GDT).cast::<u64>().add(6).write(base >> 32);
    }
    let gdtr = Descriptor {
        limit: (size_of::<[u64; 7]>() - 1) as u16,
        base: (&raw const GDT) as u64,
    };
    unsafe {
        asm!("cli", "lgdt [{gdt}]", "push 8", "lea rax, [rip + 2f]", "push rax", "retfq",
            "2:", "mov ax, 16", "mov ds, ax", "mov es, ax", "mov ss, ax",
            gdt = in(reg) &gdtr, out("rax") _, options());
        asm!("ltr ax", in("ax") 0x28u16, options(nostack));
        let idt = &raw mut IDT as *mut Gate;
        for i in 0..32 {
            idt.add(i).write(Gate::interrupt(exception_vectors[i]));
        }
        (*idt.add(8)).ist = 1;
        idt.add(32)
            .write(Gate::interrupt(native_irq0 as *const () as usize));
        idt.add(33).write(Gate::interrupt(native_irq1 as *const () as usize));
        idt.add(44).write(Gate::interrupt(native_irq12 as *const () as usize));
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
