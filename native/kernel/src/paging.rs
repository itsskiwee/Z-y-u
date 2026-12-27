//! Identity map the first 4 GiB, with page permissions for the kernel image.
use core::{arch::asm, ptr};

const PAGE: usize = 4096;
const LARGE: usize = 2 * 1024 * 1024;
const NX: u64 = 1 << 63;
const COW: u64 = 1 << 9; // software-owned PTE bit
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
const SPLITS: usize = 8;
pub const USER_BASE: u64 = zi_native_kernel::elf::USER_BASE;
pub const USER_DEMAND: u64 = USER_BASE + 0x10_0000;
pub const USER_COW_A: u64 = USER_BASE + 0x10_1000;
pub const USER_COW_B: u64 = USER_BASE + 0x10_2000;
pub const USER_STACK: u64 = USER_BASE + 0x1f_c000;
pub const USER_STACK_TOP: u64 = USER_STACK + 4 * 4096;
pub const ANONYMOUS_START: u64 = USER_BASE + 0x11_0000;
pub const THREAD_STACK: u64 = USER_STACK - 4 * 4096;
pub const ANONYMOUS_END: u64 = THREAD_STACK - 4096; // guard page
const _: () = assert!(
    ANONYMOUS_START + zi_native_kernel::abi::MAX_ANONYMOUS_PAGES as u64 * 4096 == ANONYMOUS_END
);

#[repr(C, align(4096))]
struct Tables {
    root: [u64; 512],
    pointer: [u64; 512],
    directories: [[u64; 512]; 4],
    split: [[u64; 512]; SPLITS],
}
static mut TABLES: Tables = Tables {
    root: [0; 512],
    pointer: [0; 512],
    directories: [[0; 512]; 4],
    split: [[0; 512]; SPLITS],
};

// A supervisor-only, uncached window for a controller BAR outside the
// identity-mapped physical range. The window is shared by all address spaces.
const MMIO_BASE: u64 = 0x100_0000_0000;
#[repr(C, align(4096))]
struct MmioTables {
    pointer: [u64; 512],
    directory: [u64; 512],
}
static mut MMIO: MmioTables = MmioTables {
    pointer: [0; 512],
    directory: [0; 512],
};

pub unsafe fn map_mmio(physical: u64, bytes: u64) -> Option<usize> {
    const MASK: u64 = LARGE as u64 - 1;
    let start = physical & !MASK;
    let offset = physical & MASK;
    let count = offset.checked_add(bytes)?.div_ceil(LARGE as u64);
    if bytes == 0 || count > 2 || physical.checked_add(bytes)? > (1u64 << 52) {
        return None;
    }
    unsafe {
        let t = &raw mut MMIO;
        (*t).directory.fill(0);
        (*t).pointer[0] = ptr::addr_of!((*t).directory) as u64 | 3;
        for i in 0..count {
            // Present, writable, large, uncacheable and non-executable.
            (*t).directory[i as usize] = (start + i * LARGE as u64) | 0x9b | NX;
        }
        (*(&raw mut TABLES)).root[2] = ptr::addr_of!((*t).pointer) as u64 | 3;
        for index in 0..2 {
            (*user_tables(index)).root[2] = (*(&raw const TABLES)).root[2];
        }
        // Preserve the active user address space while invalidating its TLB.
        let root: u64;
        asm!("mov {}, cr3", out(reg) root, options(nostack));
        asm!("mov cr3, {}", in(reg) root, options(nostack));
    }
    Some((MMIO_BASE + offset) as usize)
}

// Shared by every user address space. It maps the trap entry pages at their
// identity addresses and nothing else from the kernel.
const ENTRY_TABLES: usize = 8;
#[repr(C, align(4096))]
struct EntryTables {
    pointer: [u64; 512],
    tables: [[u64; 512]; ENTRY_TABLES],
}
static mut ENTRY: EntryTables = EntryTables {
    pointer: [0; 512],
    tables: [[0; 512]; ENTRY_TABLES],
};
static mut ENTRY_USED: usize = 0;

/// Keep one kernel page mapped, for the supervisor only, while user code runs.
unsafe fn map_entry_page(address: u64, executable: bool) -> bool {
    if address >= 0x1_0000_0000 || address & 4095 != 0 { return false; }
    unsafe {
        let mut table = (&raw mut ENTRY.pointer).cast::<u64>();
        for shift in [30, 21] {
            let entry = table.add((address >> shift) as usize & 511);
            if entry.read() == 0 {
                let used = (&raw const ENTRY_USED).read();
                if used == ENTRY_TABLES { return false; }
                (&raw mut ENTRY_USED).write(used + 1);
                entry.write((&raw const ENTRY.tables).cast::<[u64; 512]>().add(used) as u64 | 3);
            }
            table = (entry.read() & ADDRESS) as *mut u64;
        }
        table.add((address >> 12) as usize & 511)
            .write(address | if executable { 1 } else { 3 | NX });
    }
    true
}

/// Build the kernel part of every user address space. Call once, after `install`.
pub unsafe fn install_entry(code: (u64, u64), data: (u64, u64), emergency_stack: u64) -> bool {
    unsafe {
        (code.0..code.1).step_by(PAGE).all(|page| map_entry_page(page, true))
            && (data.0..data.1).step_by(PAGE).all(|page| map_entry_page(page, false))
            // The processor's own pushes fit in the top page of this stack.
            && map_entry_page(emergency_stack - PAGE as u64, false)
    }
}

/// The address space used by kernel threads.
pub fn master_root() -> u64 { unsafe { &raw const TABLES.root as u64 } }

// `root` is active in the kernel and maps the kernel and the process.
// `user_root` is active in user mode and shares only the process's own tables,
// so speculative reads from user code cannot reach kernel memory.
#[repr(C, align(4096))]
struct UserTables {
    root: [u64; 512],
    user_root: [u64; 512],
    pointer: [u64; 512],
    directory: [u64; 512],
    pages: [u64; 512],
}
const EMPTY_USER: UserTables = UserTables {
    root: [0; 512],
    user_root: [0; 512],
    pointer: [0; 512],
    directory: [0; 512],
    pages: [0; 512],
};
static mut USER_TABLES: [UserTables; 2] = [EMPTY_USER; 2];

unsafe fn user_tables(index: usize) -> *mut UserTables {
    unsafe { (&raw mut USER_TABLES).cast::<UserTables>().add(index) }
}

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_end: u8;
}

pub unsafe fn install(guards: &[u64]) -> bool {
    let text = ptr::addr_of!(__text_start) as usize;
    let text_end = ptr::addr_of!(__text_end) as usize;
    let ro_end = ptr::addr_of!(__rodata_end) as usize;
    if text >= text_end
        || text_end > ro_end
        || ro_end > 0x1_0000_0000
        || (text | text_end | ro_end) & (PAGE - 1) != 0
        || guards
            .iter()
            .any(|&g| g >= 0x1_0000_0000 || g & (PAGE - 1) as u64 != 0)
    {
        return false;
    }
    let t = &raw mut TABLES;
    let mut split = 0;
    unsafe {
        (*t).root[0] = ptr::addr_of!((*t).pointer) as u64 | 3;
        for dir in 0..4 {
            (*t).pointer[dir] = ptr::addr_of!((*t).directories[dir]) as u64 | 3;
            for slot in 0..512 {
                let base = (dir * 512 + slot) * LARGE;
                let needs_split = (base < ro_end && text < base + LARGE)
                    || guards
                        .iter()
                        .any(|&g| (base..base + LARGE).contains(&(g as usize)));
                if !needs_split {
                    (*t).directories[dir][slot] = base as u64 | 0x83 | NX;
                    continue;
                }
                if split == SPLITS {
                    return false;
                }
                let table = ptr::addr_of_mut!((*t).split[split]);
                for page in 0..512 {
                    let address = base + page * PAGE;
                    let flags = if guards.contains(&(address as u64)) {
                        0
                    } else if (text..text_end).contains(&address) {
                        1
                    }
                    // RX
                    else if (text_end..ro_end).contains(&address) {
                        1 | NX
                    }
                    // R, NX
                    else {
                        3 | NX
                    }; // RW, NX
                    (*table)[page] = if flags == 0 {
                        0
                    } else {
                        address as u64 | flags
                    };
                }
                (*t).directories[dir][slot] = table as u64 | 3;
                split += 1;
            }
        }
        // Enable NX before loading any entry that uses it, and enforce supervisor writes.
        let (mut lo, hi): (u32, u32);
        asm!("rdmsr", in("ecx") 0xc000_0080u32, out("eax") lo, out("edx") hi, options(nostack));
        lo |= 1 << 11;
        asm!("wrmsr", in("ecx") 0xc000_0080u32, in("eax") lo, in("edx") hi, options(nostack));
        let mut cr0: usize;
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack));
        cr0 |= 1 << 16;
        asm!("mov cr0, {}", in(reg) cr0, options(nostack));
        asm!("mov cr3, {}", in(reg) ptr::addr_of!((*t).root), options(nostack));
    }
    true
}

/// Create a private address space. User mode runs without the kernel mappings.
pub unsafe fn install_user(index: usize, stack: u64, shared: u64) {
    unsafe {
        let t = user_tables(index);
        (*t).root[0] = ptr::addr_of!((*(&raw const TABLES)).pointer) as u64 | 3;
        (*t).root[2] = (*(&raw const TABLES)).root[2];
        (*t).root[1] = ptr::addr_of!((*t).pointer) as u64 | 7;
        (*t).user_root[0] = &raw const ENTRY.pointer as u64 | 3;
        (*t).user_root[1] = (*t).root[1];
        (*t).pointer[0] = ptr::addr_of!((*t).directory) as u64 | 7;
        (*t).directory[0] = ptr::addr_of!((*t).pages) as u64 | 7;
        if shared != 0 {
            (*t).pages[257] = shared | 5 | NX; // conformance-only COW pages
            (*t).pages[258] = shared | 5 | NX;
        }
        for i in 0..4 {
            (*t).pages[508 + i] = (stack + i as u64 * 4096) | 7 | NX;
        }
    }
}

/// Activate a process, or the kernel-only address space for a kernel thread.
pub unsafe fn activate(index: Option<usize>) {
    unsafe {
        let root = match index {
            Some(i) => {
                let tables = user_tables(i);
                let root = ptr::addr_of!((*tables).root);
                super::interrupts::set_roots(root as u64, ptr::addr_of!((*tables).user_root) as u64);
                super::flush_branch_predictor();
                root
            }
            None => ptr::addr_of!((*(&raw const TABLES)).root),
        };
        asm!("mov cr3, {}", in(reg) root, options(nostack));
    }
}

/// Map a validated ELF segment page with W^X permissions.
pub unsafe fn map_image_page(
    index: usize,
    address: u64,
    physical: u64,
    writable: bool,
    executable: bool,
    copy_on_write: bool,
) -> bool {
    if address < USER_BASE
        || address >= zi_native_kernel::elf::IMAGE_LIMIT
        || (address | physical) & 4095 != 0
        || writable && executable
        || copy_on_write && !writable
    {
        return false;
    }
    let slot = ((address - USER_BASE) / 4096) as usize;
    unsafe {
        let pte = &raw mut (*user_tables(index)).pages[slot];
        if pte.read() != 0 {
            return false;
        }
        let access = if copy_on_write {
            5 | COW
        } else if writable {
            7
        } else {
            5
        };
        pte.write(physical | access | if executable { 0 } else { NX });
    }
    true
}

/// Check whether a private writable ELF page is currently shared read-only.
pub fn image_cow(index: usize, address: u64) -> bool {
    if !(USER_BASE..zi_native_kernel::elf::IMAGE_LIMIT).contains(&address) || address & 4095 != 0 {
        return false;
    }
    let slot = ((address - USER_BASE) / 4096) as usize;
    let pte = unsafe { (*user_tables(index)).pages[slot] };
    pte & (COW | 7) == COW | 5
}

/// Replace a shared ELF page with a private writable, non-executable copy.
pub unsafe fn replace_image_cow(index: usize, address: u64, physical: u64) -> bool {
    if !image_cow(index, address) || physical & 4095 != 0 {
        return false;
    }
    unsafe {
        (*user_tables(index)).pages[((address - USER_BASE) / 4096) as usize] = physical | 7 | NX;
        asm!("invlpg [{}]", in(reg) address, options(nostack));
    }
    true
}

/// Replace a user PTE after a demand or copy-on-write fault.
pub unsafe fn replace_user_page(index: usize, address: u64, physical: u64) -> bool {
    if !matches!(address, USER_DEMAND | USER_COW_A | USER_COW_B) || physical & 4095 != 0 {
        return false;
    }
    unsafe {
        (*user_tables(index)).pages[((address - USER_BASE) / 4096) as usize] = physical | 7 | NX;
        asm!("invlpg [{}]", in(reg) address, options(nostack));
    }
    true
}

/// Install or remove a non-executable anonymous page in the reserved heap range.
pub unsafe fn anonymous_page(index: usize, address: u64, physical: Option<u64>) -> bool {
    if !(ANONYMOUS_START..ANONYMOUS_END).contains(&address)
        || address & 4095 != 0
        || physical.is_some_and(|p| p & 4095 != 0)
    {
        return false;
    }
    unsafe {
        let pte = &raw mut (*user_tables(index)).pages[((address - USER_BASE) / 4096) as usize];
        match physical {
            Some(p) if pte.read() == 0 => pte.write(p | 7 | NX),
            None if pte.read() != 0 => pte.write(0),
            _ => return false,
        }
        asm!("invlpg [{}]", in(reg) address, options(nostack));
    }
    true
}

/// Install a read-only, non-executable file-backed page in the mapping range.
pub unsafe fn file_page(index: usize, address: u64, physical: u64) -> bool {
    if !(ANONYMOUS_START..ANONYMOUS_END).contains(&address) || (address | physical) & 4095 != 0 {
        return false;
    }
    unsafe {
        let pte = &raw mut (*user_tables(index)).pages[((address - USER_BASE) / 4096) as usize];
        if pte.read() != 0 {
            return false;
        }
        pte.write(physical | 5 | NX);
        asm!("invlpg [{}]", in(reg) address, options(nostack));
    }
    true
}

pub fn user_executable(index: usize, address: u64) -> bool {
    if (zi_native_kernel::abi::REGION_START..zi_native_kernel::abi::REGION_END).contains(&address) {
        return general_entry(index, address).is_some_and(|p| p & 5 == 5 && p & NX == 0);
    }
    let Some(offset) = address.checked_sub(USER_BASE) else {
        return false;
    };
    if offset >= 512 * 4096 {
        return false;
    }
    let pte = unsafe { (*user_tables(index)).pages[(offset / 4096) as usize] };
    pte & 5 == 5 && pte & NX == 0
}

/// Install or remove the guarded secondary userspace stack.
pub unsafe fn thread_stack(index: usize, physical: Option<u64>) -> bool {
    let first = ((THREAD_STACK - USER_BASE) / 4096) as usize;
    if physical.is_some_and(|p| p & 4095 != 0) {
        return false;
    }
    unsafe {
        let pages = &mut (*user_tables(index)).pages;
        if physical.is_some() && pages[first..first + 4].iter().any(|&p| p != 0) {
            return false;
        }
        if physical.is_none() && pages[first..first + 4].iter().any(|&p| p == 0) {
            return false;
        }
        for i in 0..4 {
            pages[first + i] = physical.map_or(0, |p| (p + i as u64 * 4096) | 7 | NX);
            asm!("invlpg [{}]", in(reg) THREAD_STACK + i as u64 * 4096, options(nostack));
        }
    }
    true
}

pub fn user_page(index: usize, address: u64) -> Option<u64> {
    if (zi_native_kernel::abi::REGION_START..zi_native_kernel::abi::REGION_END).contains(&address) {
        let pte = general_entry(index, address)?;
        return (pte & 5 == 5).then_some(pte & ADDRESS);
    }
    let offset = address.checked_sub(USER_BASE)?;
    if offset >= 512 * 4096 {
        return None;
    }
    let pte = unsafe { (*user_tables(index)).pages[(offset / 4096) as usize] };
    (pte & 5 == 5).then_some(pte & 0x000f_ffff_ffff_f000)
}

/// Check the user and write bits before copying data into a user buffer.
pub fn user_writable(index: usize, address: u64) -> bool {
    if (zi_native_kernel::abi::REGION_START..zi_native_kernel::abi::REGION_END).contains(&address) {
        return general_entry(index, address).is_some_and(|p| p & 7 == 7);
    }
    let Some(offset) = address.checked_sub(USER_BASE) else {
        return false;
    };
    if offset >= 512 * 4096 {
        return false;
    }
    let pte = unsafe { (*user_tables(index)).pages[(offset / 4096) as usize] };
    pte & 7 == 7
}

/// Locate a general mapping's leaf entry. Page-table pages are identity mapped.
fn general_pte(index: usize, address: u64) -> Option<*mut u64> {
    use zi_native_kernel::abi::{REGION_END, REGION_START};
    if !(REGION_START..REGION_END).contains(&address) { return None; }
    let offset = address - USER_BASE;
    let directory = (offset / LARGE as u64) as usize;
    let leaf = ((offset / PAGE as u64) % 512) as usize;
    unsafe {
        let pde = (*user_tables(index)).directory[directory];
        if pde & 1 == 0 { return None; }
        Some((pde & ADDRESS) as *mut u64).map(|table| table.add(leaf))
    }
}
fn general_entry(index: usize, address: u64) -> Option<u64> {
    Some(unsafe { general_pte(index, address)?.read() })
}
fn general_flags(flags: u64) -> u64 {
    let write = flags & zi_native_kernel::abi::MAP_WRITE != 0;
    let execute = flags & zi_native_kernel::abi::MAP_EXECUTE != 0;
    5 | if write { 2 } else { 0 } | if execute { 0 } else { NX }
}

/// Install a demand-committed page, allocating a leaf table only when needed.
pub unsafe fn map_general(
    index: usize, address: u64, physical: u64, flags: u64, allocate_table: impl FnOnce() -> Option<u64>,
) -> bool {
    use zi_native_kernel::abi::{REGION_END, REGION_START};
    if !(REGION_START..REGION_END).contains(&address) || (address | physical) & 4095 != 0 { return false; }
    unsafe {
        let offset = address - USER_BASE;
        let directory = (offset / LARGE as u64) as usize;
        let pde = &raw mut (*user_tables(index)).directory[directory];
        if pde.read() & 1 == 0 {
            let Some(table) = allocate_table() else { return false; };
            ptr::write_bytes(table as *mut u8, 0, PAGE);
            pde.write(table | 7);
        }
        let Some(pte) = general_pte(index, address) else { return false; };
        if pte.read() != 0 { return false; }
        pte.write(physical | general_flags(flags));
        asm!("invlpg [{}]", in(reg) address, options(nostack));
    }
    true
}

/// Change an existing general page's permissions, or remove it and return its frame.
pub unsafe fn update_general(index: usize, address: u64, flags: Option<u64>) -> Option<u64> {
    unsafe {
        let pte = general_pte(index, address)?;
        let old = pte.read();
        if old & 1 == 0 { return None; }
        let physical = old & ADDRESS;
        pte.write(flags.map_or(0, |f| physical | general_flags(f)));
        asm!("invlpg [{}]", in(reg) address, options(nostack));
        Some(physical)
    }
}

/// Detach an empty leaf table. The caller releases the returned frame.
pub unsafe fn take_empty_general_table(index: usize, address: u64) -> Option<u64> {
    use zi_native_kernel::abi::{REGION_END, REGION_START};
    if !(REGION_START..REGION_END).contains(&address) { return None; }
    unsafe {
        let dir = ((address - USER_BASE) / LARGE as u64) as usize;
        let pde = &raw mut (*user_tables(index)).directory[dir];
        let value = pde.read();
        if value & 1 == 0 { return None; }
        let table = value & ADDRESS;
        if (0..512).any(|i| (table as *const u64).add(i).read() != 0) { return None; }
        pde.write(0);
        // Flush page-walk caches before returning the table to the allocator.
        activate(Some(index));
        Some(table)
    }
}

/// Call only after switching away from this address space.
pub unsafe fn destroy_user(index: usize) {
    unsafe {
        ptr::write_bytes(user_tables(index).cast::<u8>(), 0, size_of::<UserTables>());
    }
}
