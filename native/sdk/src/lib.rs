//! Zìyóu native x86-64 userspace ABI v1.
#![no_std]

#[path = "../../abi.rs"]
mod abi;
pub use abi::*;

/// The interrupt preserves all registers except RAX. Negative values indicate errors.
#[inline]
fn call(number: u64, a: u64, b: u64) -> i64 {
    call3(number, a, b, 0)
}

#[inline]
fn call3(number: u64, a: u64, b: u64, c: u64) -> i64 {
    call4(number, a, b, c, 0)
}

#[inline]
fn call4(number: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let result: i64;
    unsafe {
        core::arch::asm!("int 0x80", inlateout("rax") number => result,
        in("rdi") a, in("rsi") b, in("rdx") c, in("r8") d);
    }
    result
}

/// A file on the optional FAT32 data volume.
pub struct File {
    handle: u64,
}

#[derive(Clone, Copy)]
pub enum OpenMode {
    Read = 0,
    ReadWrite = 1,
    Write = 2,
    Append = 3,
}

impl File {
    pub fn open(path: &str, mode: OpenMode) -> Result<Self, ()> {
        let n = call3(
            FILE_OPEN,
            path.as_ptr() as u64,
            path.len() as u64,
            mode as u64,
        );
        if n <= 0 {
            Err(())
        } else {
            Ok(Self { handle: n as u64 })
        }
    }
    /// Transfer at most MAX_FILE_TRANSFER bytes per call. A short transfer is possible.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, ()> {
        transfer(FILE_READ, self.handle, buf.as_mut_ptr() as u64, buf.len())
    }
    pub fn write(&mut self, buf: &[u8]) -> Result<usize, ()> {
        transfer(FILE_WRITE, self.handle, buf.as_ptr() as u64, buf.len())
    }
    pub fn seek(&mut self, offset: u32) -> Result<(), ()> {
        result(call(FILE_SEEK, self.handle, u64::from(offset)))
    }
    pub fn size(&self) -> Result<u32, ()> {
        u32::try_from(call(FILE_SIZE, self.handle, 0)).map_err(|_| ())
    }
    /// Flush changes to the volume and release the handle.
    pub fn close(mut self) -> Result<(), ()> {
        let handle = core::mem::replace(&mut self.handle, 0);
        result(call(FILE_CLOSE, handle, 0))
    }
}
impl Drop for File {
    fn drop(&mut self) {
        if self.handle != 0 {
            let _ = call(FILE_CLOSE, self.handle, 0);
        }
    }
}
fn result(value: i64) -> Result<(), ()> {
    if value < 0 { Err(()) } else { Ok(()) }
}
fn transfer(number: u64, handle: u64, pointer: u64, len: usize) -> Result<usize, ()> {
    if len > MAX_FILE_TRANSFER {
        return Err(());
    }
    usize::try_from(call3(number, handle, pointer, len as u64)).map_err(|_| ())
}
pub fn create_directory(path: &str) -> Result<(), ()> {
    result(call(
        MAKE_DIRECTORY,
        path.as_ptr() as u64,
        path.len() as u64,
    ))
}
pub fn remove_path(path: &str) -> Result<(), ()> {
    result(call(REMOVE_PATH, path.as_ptr() as u64, path.len() as u64))
}
/// Read one directory entry by index. Use "/" for the volume root.
pub fn directory_entry(path: &str, index: u64, out: &mut DirectoryEntry) -> Result<bool, ()> {
    match call4(
        DIRECTORY_ENTRY,
        path.as_ptr() as u64,
        path.len() as u64,
        index,
        out as *mut _ as u64,
    ) {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(()),
    }
}

/// Reserve read-only, non-executable file pages. The file must stay open
/// until the mapping is released with `unmap`. Offsets are page aligned.
pub fn map_file(file: &File, pages: usize, offset: u32) -> Option<*const u8> {
    let address = call3(MAP_FILE, file.handle, pages as u64, u64::from(offset));
    (address > 0).then_some(address as *const u8)
}

pub fn ticks() -> u64 {
    call(TICKS, 0, 0) as u64
}
pub fn process_id() -> u64 {
    call(PROCESS_ID, 0, 0) as u64
}
pub fn thread_id() -> u64 {
    call(THREAD_ID, 0, 0) as u64
}
/// Start a thread in the current address space. One secondary thread is
/// supported per process. The entry function must call thread_exit or diverge.
pub fn spawn_thread(entry: extern "C" fn(u64) -> !, argument: u64) -> Result<u64, ()> {
    let id = call(THREAD_CREATE, entry as usize as u64, argument);
    if id > 0 { Ok(id as u64) } else { Err(()) }
}
pub fn exit_thread(status: u64) -> ! {
    call(THREAD_EXIT, status, 0);
    unsafe {
        core::arch::asm!("ud2", options(noreturn));
    }
}
/// Return None while the thread is running, or its exit status after joining.
pub fn try_join_thread(id: u64) -> Result<Option<u64>, ()> {
    match call(THREAD_JOIN, id, 0) {
        -2 => Ok(None),
        n if n > 0 => Ok(Some(n as u64 - 1)),
        _ => Err(()),
    }
}
pub fn yield_now() {
    call(YIELD, 0, 0);
}

/// CPU features that the kernel enables and preserves across context switches.
pub fn cpu_features() -> u64 {
    call(CPU_FEATURES, 0, 0) as u64
}
/// Monotonic time in nanoseconds since kernel clock initialization.
pub fn monotonic_ns() -> u64 {
    call(MONOTONIC_NS, 0, 0) as u64
}

/// Committed and maximum pages for this process, including its threads.
pub fn memory_info() -> (u32, u32) {
    let packed = call(MEMORY_INFO, 0, 0) as u64;
    (packed as u32, (packed >> 32) as u32)
}
/// Set a process-local limit within the kernel's fixed maximum.
pub fn set_memory_limit(pages: u32) -> Result<(), ()> {
    result(call(MEMORY_LIMIT, u64::from(pages), 0))
}
/// Consume pressure, allocation-failure and low-system-memory notification bits.
pub fn memory_events() -> u64 {
    call(MEMORY_EVENTS, 0, 0) as u64
}

/// Send one bounded message to another native process.
pub fn send(process: u64, value: u64) -> Result<(), ()> {
    if value > i64::MAX as u64 || call(SEND, process, value) < 0 {
        Err(())
    } else {
        Ok(())
    }
}
pub fn receive() -> Result<Option<u64>, ()> {
    let result = call(RECEIVE, 0, 0);
    match result {
        -1 => Ok(None),
        -2 => Err(()),
        n if n >= 0 => Ok(Some(n as u64)),
        _ => Err(()),
    }
}

pub fn write(bytes: &[u8]) -> Result<usize, ()> {
    if bytes.len() > MAX_WRITE {
        return Err(());
    }
    let result = call(WRITE, bytes.as_ptr() as u64, bytes.len() as u64);
    if result < 0 {
        Err(())
    } else {
        Ok(result as usize)
    }
}

/// Reserve writable, non-executable pages. Physical pages are zeroed on first
/// access. The returned pointer is page-aligned.
pub fn map_anonymous(pages: usize) -> Option<*mut u8> {
    if pages == 0 || pages > MAX_ANONYMOUS_PAGES {
        return None;
    }
    let address = call(MAP_ANONYMOUS, pages as u64, 0);
    (address > 0).then_some(address as *mut u8)
}

/// Release a range previously reserved with `map_anonymous`.
///
/// # Safety
/// No references or pointers into the range may be used after a successful
/// release. The address and length are in pages.
pub unsafe fn unmap(address: *mut u8, pages: usize) -> Result<(), ()> {
    if call(UNMAP, address as u64, pages as u64) == 0 {
        Ok(())
    } else {
        Err(())
    }
}

pub fn exit(status: u64) -> ! {
    call(EXIT, status, 0);
    unsafe {
        core::arch::asm!("ud2", options(noreturn));
    }
}

/// Low-level ABI access for runtime and kernel conformance tests.
/// # Safety
/// Arguments must satisfy the selected system call's contract.
pub unsafe fn raw_call(number: u64, a: u64, b: u64) -> i64 {
    call(number, a, b)
}
