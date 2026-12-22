//! Bounded kernel event history. Writers run in the kernel scheduler context.
use aunivra_tiny_abi::LogEntry;

const CAPACITY: usize = 64;
static mut ENTRIES: *mut LogEntry = core::ptr::null_mut();
static mut NEXT: usize = 0;
static mut COUNT: usize = 0;

pub fn initialize() {
    if let Ok(page) = crate::task::kernel_pages(1) {
        unsafe {
            (&raw mut ENTRIES).write(page.cast());
        }
    }
}

pub fn record(kind: u32, detail: u32, name: [u8; 16]) {
    // The single-CPU scheduler owns the log. Timer interrupt handlers never write it.
    unsafe {
        let entries = (&raw const ENTRIES).read();
        if entries.is_null() {
            return;
        }
        let i = (&raw const NEXT).read();
        entries.add(i).write(LogEntry {
            ticks: crate::timer::ticks(),
            kind,
            detail,
            name,
        });
        (&raw mut NEXT).write((i + 1) % CAPACITY);
        (&raw mut COUNT).write((&raw const COUNT).read().saturating_add(1).min(CAPACITY));
    }
}
pub fn get(index: usize) -> Option<LogEntry> {
    unsafe {
        if index >= (&raw const COUNT).read() {
            return None;
        }
        let i = ((&raw const NEXT).read() + CAPACITY - 1 - index) % CAPACITY;
        Some((&raw const ENTRIES).read().add(i).read())
    }
}
