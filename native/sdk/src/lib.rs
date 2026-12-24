//! Zìyóu native x86-64 userspace ABI v1.
#![no_std]

#[path = "../../abi.rs"]
mod abi;
pub use abi::*;

/// Request a storage-synchronized ACPI power-off. Returns only on failure.
pub fn power_off() -> Result<(), ()> {
    result(call(POWER_OFF, 0, 0))
}

#[cfg(feature = "file-crypto")]
pub mod file_crypto;

#[cfg(feature = "network")]
pub fn network_init() -> Result<[u8; 6], ()> {
    let mut mac = [0; 6];
    result(call(NETWORK_INIT, mac.as_mut_ptr() as u64, 0))?;
    Ok(mac)
}
#[cfg(feature = "network")]
pub fn network_transmit(frame: &[u8]) -> Result<(), ()> {
    if !(14..=NETWORK_FRAME_BYTES).contains(&frame.len()) { return Err(()); }
    let n = call(NETWORK_TRANSMIT, frame.as_ptr() as u64, frame.len() as u64);
    if n == frame.len() as i64 { Ok(()) } else { Err(()) }
}
#[cfg(feature = "network")]
pub fn network_receive(frame: &mut [u8; NETWORK_FRAME_BYTES]) -> Result<usize, ()> {
    let n = call(NETWORK_RECEIVE, frame.as_mut_ptr() as u64, frame.len() as u64);
    if n >= 0 && n as usize <= frame.len() { Ok(n as usize) } else { Err(()) }
}

/// Fill a buffer from the kernel CSPRNG. Returns an error if boot entropy was unavailable.
pub fn random(bytes: &mut [u8]) -> Result<(), ()> {
    for chunk in bytes.chunks_mut(256) {
        let result = call(RANDOM_BYTES, chunk.as_mut_ptr() as u64, chunk.len() as u64);
        if result != chunk.len() as i64 { bytes.fill(0); return Err(()); }
    }
    Ok(())
}

/// Read an audit record when the process has audit permission.
pub fn audit_record(sequence: u64) -> Result<AuditRecord, ()> {
    let mut record = AuditRecord::default();
    result(call(AUDIT_READ, sequence, &mut record as *mut _ as u64))?;
    Ok(record)
}
pub fn audit_next_sequence() -> Result<u64, ()> {
    u64::try_from(call(AUDIT_READ, 0, 0)).map_err(|_| ())
}
pub fn session_info() -> Result<SessionInfo, ()> {
    let mut info = SessionInfo::default();
    result(call(SESSION_INFO, &mut info as *mut _ as u64, 0))?;
    Ok(info)
}
/// Lock the session until its owner authenticates again.
pub fn session_lock() -> Result<(), ()> { result(call(SESSION_CONTROL, 0, 0)) }
pub fn session_logout() -> Result<(), ()> { result(call(SESSION_CONTROL, 1, 0)) }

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
    /// Create a new file and fail if any entry already exists.
    CreateNew = 4,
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

/// Copy a file in bounded chunks without replacing an existing destination.
/// The source and destination are opened in turn while FAT32 has an exclusive
/// writer. A failed copy removes the newly created destination where possible.
pub fn copy_file(source: &str, destination: &str) -> Result<(), ()> {
    let file = File::open(source, OpenMode::Read)?;
    let size = file.size()?;
    file.close()?;
    File::open(destination, OpenMode::CreateNew)?.close()?;
    let copied = (|| {
        let mut offset = 0u32;
        let mut buffer = [0u8; MAX_FILE_TRANSFER];
        while offset < size {
            let mut input = File::open(source, OpenMode::Read)?;
            input.seek(offset)?;
            let limit = (size - offset).min(MAX_FILE_TRANSFER as u32) as usize;
            let n = input.read(&mut buffer[..limit])?;
            input.close()?;
            if n == 0 { return Err(()); }
            let mut output = File::open(destination, OpenMode::Append)?;
            let mut written = 0;
            while written < n {
                let count = output.write(&buffer[written..n])?;
                if count == 0 { return Err(()); }
                written += count;
            }
            output.close()?;
            offset += n as u32;
        }
        Ok(())
    })();
    if copied.is_err() { let _ = remove_path(destination); }
    copied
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
/// Read a process from the visible process table. Indices may contain gaps.
pub fn process_info(index: usize) -> Result<Option<ProcessInfo>, ()> {
    let mut info = ProcessInfo::default();
    match call(PROCESS_INFO, index as u64, &mut info as *mut _ as u64) {
        0 => Ok(None),
        1 => Ok(Some(info)),
        _ => Err(()),
    }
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
/// Wait for the additional userspace thread and return its exit status.
pub fn join_thread(id: u64) -> Result<u64, ()> {
    match call(THREAD_WAIT, id, 0) {
        n if n > 0 => Ok(n as u64 - 1),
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
/// Snapshot the calling process's committed-page allocation counters.
pub fn memory_profile() -> Result<MemoryProfile, ()> {
    let mut profile = MemoryProfile::default();
    result(call(MEMORY_PROFILE, &mut profile as *mut _ as u64, 0))?;
    Ok(profile)
}
/// Set a process-local limit within the kernel's fixed maximum.
pub fn set_memory_limit(pages: u32) -> Result<(), ()> {
    result(call(MEMORY_LIMIT, u64::from(pages), 0))
}
/// Consume pressure, allocation-failure and low-system-memory notification bits.
pub fn memory_events() -> u64 {
    call(MEMORY_EVENTS, 0, 0) as u64
}

/// Initialize VGA-compatible graphics and the PS/2 input queue.
pub fn video_init() -> Result<(), ()> {
    result(call(VIDEO_INIT, 0, 0))
}

/// Firmware graphics mode at boot, when reported by UEFI. The desktop uses VGA.
pub fn firmware_display_size() -> Option<(u32, u32)> {
    let packed = call(FIRMWARE_DISPLAY_INFO, 0, 0);
    if packed <= 0 { return None; }
    let width = packed as u32;
    let height = (packed as u64 >> 32) as u32;
    (width != 0 && height != 0).then_some((width, height))
}

/// Present a rectangle from a complete four-plane 640×480 frame.
pub fn video_present(frame: &[u8], bounds: (u16, u16, u16, u16)) -> Result<(), ()> {
    let (left, top, right, bottom) = bounds;
    if frame.len() != VIDEO_BYTES || left >= right || right as usize > VIDEO_WIDTH
        || top >= bottom || bottom as usize > VIDEO_HEIGHT
    {
        return Err(());
    }
    let start = u64::from(left) | (u64::from(top) << 16);
    let end = u64::from(right) | (u64::from(bottom) << 16);
    result(call3(VIDEO_PRESENT, frame.as_ptr() as u64, start, end))
}

/// Present a four-plane, full-width band at an aligned screen row.
pub fn video_present_band(band: &[u8], top: usize) -> Result<(), ()> {
    if band.len() != VIDEO_BAND_BYTES || top >= VIDEO_HEIGHT || top % VIDEO_BAND_HEIGHT != 0 {
        return Err(());
    }
    result(call(VIDEO_PRESENT_BAND, band.as_ptr() as u64, top as u64))
}

/// Set a VGA palette entry using 8-bit RGB components.
pub fn video_palette(index: u8, rgb: (u8, u8, u8)) -> Result<(), ()> {
    if index >= 16 { return Err(()); }
    let (r, g, b) = rgb;
    result(call(VIDEO_PALETTE, u64::from(index),
        (u64::from(r) << 16) | (u64::from(g) << 8) | u64::from(b)))
}

/// Poll one translated key, or return None when the queue is empty.
pub fn poll_key() -> Option<u8> {
    let key = call(KEY_POLL, 0, 0) as u8;
    (key != 0).then_some(key)
}

/// Pointer position and button mask, packed as x:10, y:9, buttons:3.
pub fn pointer() -> (u16, u16, u8) {
    let value = call(POINTER, 0, 0) as u64;
    ((value & 1023) as u16, ((value >> 10) & 511) as u16, ((value >> 19) & 7) as u8)
}

/// RTC time encoded as HH:MM:SS in three bytes.
pub fn clock_time() -> u32 { call(CLOCK_TIME, 0, 0) as u32 }

/// Suspend this thread for 1–1000 milliseconds.
pub fn sleep(milliseconds: u64) -> Result<(), ()> {
    result(call(SLEEP, milliseconds, 0))
}

/// Wait for input activity or a timeout of 1–1000 milliseconds.
pub fn wait_input(milliseconds: u64) -> Result<(), ()> {
    result(call(WAIT_INPUT, milliseconds, 0))
}

pub fn free_pages() -> u64 { call(FREE_PAGES, 0, 0) as u64 }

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
/// Wait for a message from the other native process. Returns an error if it exits.
pub fn receive_wait() -> Result<u64, ()> {
    let value = call(RECEIVE_WAIT, 0, 0);
    if value >= 0 { Ok(value as u64) } else { Err(()) }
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

/// Reserve a demand-zero virtual region. A null hint selects an available
/// address. Flags combine MAP_READ with MAP_WRITE or MAP_EXECUTE.
pub fn map_region(hint: *mut u8, pages: usize, flags: u64) -> Option<*mut u8> {
    let address = call3(MAP_REGION, hint as u64, pages as u64, flags);
    (address > 0).then_some(address as *mut u8)
}

/// Release a subrange of one region.
///
/// # Safety
/// No references or pointers into the released pages may be used afterward.
pub unsafe fn unmap_region(address: *mut u8, pages: usize) -> Result<(), ()> {
    result(call(UNMAP_REGION, address as u64, pages as u64))
}

/// Change permissions on a subrange of one region. Writable executable pages
/// are rejected.
///
/// # Safety
/// The caller must ensure existing references remain valid for the new access.
pub unsafe fn protect_region(address: *mut u8, pages: usize, flags: u64) -> Result<(), ()> {
    result(call3(PROTECT_REGION, address as u64, pages as u64, flags))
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
