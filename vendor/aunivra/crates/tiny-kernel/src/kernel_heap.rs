//! Single-CPU kernel heap. Interrupt handlers never allocate from this heap.
use core::{alloc::Layout, ptr::NonNull};
use linked_list_allocator::Heap;

static mut HEAP: Heap = Heap::empty();

pub fn initialize() {
    if let Ok(base) = crate::task::kernel_pages(4) {
        unsafe { (&raw mut HEAP).as_mut().unwrap().init(base, 4 * 4096); }
    }
}

/// The foreground kernel owns the heap exclusively.
pub fn allocate(layout: Layout) -> Option<NonNull<u8>> {
    unsafe { (&raw mut HEAP).as_mut().unwrap().allocate_first_fit(layout).ok() }
}

#[allow(dead_code)]
pub unsafe fn deallocate(ptr: NonNull<u8>, layout: Layout) {
    unsafe { (&raw mut HEAP).as_mut().unwrap().deallocate(ptr, layout); }
}
