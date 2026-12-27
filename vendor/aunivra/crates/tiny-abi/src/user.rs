//! No allocation or libc. The interrupt preserves every register except EAX.
use crate::{Result, call};
use core::{arch::asm, ffi::CStr};

fn invoke(number: u32, a: usize, b: usize, c: usize, d: usize) -> i32 {
    let result: i32;
    unsafe {
        asm!("int 0x30", inlateout("eax") number => result, in("ecx") a,
            in("edx") b, in("edi") c, in("ebx") d, options(nostack));
    }
    result
}

fn count(value: i32) -> Result<usize> {
    if value < 0 {
        Err(value)
    } else {
        Ok(value as usize)
    }
}

pub fn lock_state() -> Result<usize> { count(invoke(call::LOCK_STATE, 0, 0, 0, 0)) }
pub fn lock_begin() -> Result<usize> { count(invoke(call::LOCK_BEGIN, 0, 0, 0, 0)) }
pub fn lock_set(credential: &[u8; 49]) -> Result<usize> {
    count(invoke(call::LOCK_SET, credential.as_ptr() as usize, credential.len(), 0, 0))
}
pub fn lock_salt(salt: &mut [u8; 16]) -> Result<usize> {
    count(invoke(call::LOCK_SALT, salt.as_mut_ptr() as usize, salt.len(), 0, 0))
}
pub fn lock_verify(credential: &[u8; 49]) -> Result<usize> {
    count(invoke(call::LOCK_VERIFY, credential.as_ptr() as usize, credential.len(), 0, 0))
}

pub fn exit(status: u8) -> ! {
    invoke(call::EXIT, status as usize, 0, 0, 0);
    unsafe { asm!("ud2", options(noreturn)) }
}

pub fn write(bytes: &[u8]) -> Result<usize> {
    count(invoke(
        call::WRITE,
        bytes.as_ptr() as usize,
        bytes.len(),
        0,
        0,
    ))
}

/// Returns None when polling and no key is available. Ctrl+C ends the process.
pub fn key(wait: bool) -> Result<Option<u8>> {
    let value = count(invoke(call::KEY, wait as usize, 0, 0, 0))?;
    Ok((value != 0).then_some(value as u8))
}

fn file(number: u32, name: &[u8], buffer: usize, size: usize) -> Result<usize> {
    count(invoke(
        number,
        name.as_ptr() as usize,
        name.len(),
        buffer,
        size,
    ))
}

pub fn read(name: &[u8], output: &mut [u8]) -> Result<usize> {
    file(call::READ, name, output.as_mut_ptr() as usize, output.len())
}

pub fn list(directory: &[u8], output: &mut [u8]) -> Result<usize> {
    file(
        call::LIST,
        directory,
        output.as_mut_ptr() as usize,
        output.len(),
    )
}

pub fn save(name: &[u8], bytes: &[u8]) -> Result<usize> {
    file(call::SAVE, name, bytes.as_ptr() as usize, bytes.len())
}

/// Create a new file with its final mode in the same filesystem transaction.
pub fn create_file(name: &[u8], bytes: &[u8], mode: u16) -> Result<usize> {
    if bytes.len() > 4096 || mode > 0o777 { return Err(crate::error::INVALID); }
    file(call::CREATE_MODE, name, bytes.as_ptr() as usize, bytes.len() | (usize::from(mode) << 13))
}

/// Create a new empty directory with its final mode.
pub fn create_directory(name: &[u8], mode: u16) -> Result<usize> {
    if mode > 0o777 { return Err(crate::error::INVALID); }
    file(call::CREATE_MODE, name, 0, (1 << 22) | (usize::from(mode) << 13))
}

pub fn remove(name: &[u8]) -> Result<usize> {
    file(call::REMOVE, name, 0, 0)
}

/// Create a directory on the writable volume.
pub fn mkdir(name: &[u8]) -> Result<usize> {
    file(call::MKDIR, name, 0, 0)
}

/// Change the owner, group and other mode bits on a writable-volume entry.
pub fn chmod(name: &[u8], mode: u16) -> Result<usize> {
    file(call::CHMOD, name, usize::from(mode), 0)
}

/// Read an entry's octal mode bits.
pub fn file_mode(name: &[u8]) -> Result<u16> {
    file(call::FILE_MODE, name, 0, 0).map(|n| n as u16)
}

/// Read a sector from the primary boot disk. This interface is read-only.
pub fn read_sector(lba: u32, output: &mut [u8; 512]) -> Result<usize> {
    count(invoke(call::READ_SECTOR, lba as usize, 0, output.as_mut_ptr() as usize, 0))
}

/// Set the number of extra pages after this binary's initialized data and BSS.
/// Returns the base of the region. New pages are zeroed.
/// # Safety
/// Drop all pointers and references into pages before releasing them.
pub unsafe fn pages(n: usize) -> Result<*mut u8> {
    count(invoke(call::PAGES, n, 0, 0, 0)).map(|base| base as *mut u8)
}

/// Replace this process with another ELF. Invalid requests return an error.
/// A bad image discovered after replacement terminates at the kernel prompt.
pub fn exec(command: &[u8]) -> Result<usize> {
    count(invoke(
        call::EXEC,
        command.as_ptr() as usize,
        command.len(),
        0,
        0,
    ))
}

pub fn ticks() -> u32 {
    invoke(call::TICKS, 0, 0, 0, 0) as u32
}

pub fn sleep(ticks: u32) -> Result<usize> {
    count(invoke(call::SLEEP, ticks as usize, 0, 0, 0))
}

pub struct Args<'a>(&'a [*const u8]);

impl<'a> Args<'a> {
    /// # Safety
    /// Use only the entry stack supplied by the Aunivra loader. Each pointer
    /// must reference an immutable, NUL-terminated string for the whole call.
    pub unsafe fn from_raw(argc: usize, argv: *const *const u8) -> Self {
        Self(unsafe { core::slice::from_raw_parts(argv, argc) })
    }

    pub fn get(&self, index: usize) -> Option<&[u8]> {
        let p = *self.0.get(index)?;
        Some(unsafe { CStr::from_ptr(p.cast()) }.to_bytes())
    }
}

/// Supply a function taking Args and returning an 8-bit exit status.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        unsafe extern "C" fn _start(argc: usize, argv: *const *const u8) -> ! {
            let args = unsafe { $crate::user::Args::from_raw(argc, argv) };
            $crate::user::exit($main(args))
        }

        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
            $crate::user::exit(101)
        }
    };
}

/// Start a child ELF. Only the terminal owner can manage child IDs.
pub fn spawn(command: &[u8]) -> Result<usize> {
    file(call::SPAWN, command, 0, 0)
}

/// Queue a nonzero key. FULL means the previous key has not been read.
pub fn send(id: usize, key: u8) -> Result<usize> {
    count(invoke(call::SEND, id, key as usize, 0, 0))
}

/// Drain a child's terminal output. Zero means idle, MISSING means closed.
pub fn receive(id: usize, out: &mut [u8]) -> Result<usize> {
    count(invoke(
        call::RECEIVE,
        id,
        0,
        out.as_mut_ptr() as usize,
        out.len(),
    ))
}

pub fn close(id: usize) -> Result<usize> {
    count(invoke(call::CLOSE, id, 0, 0, 0))
}

pub fn present(frame: &[u8], left: u16, top: u16, right: u16, bottom: u16) -> Result<usize> {
    if frame.len() != 4 * 80 * 480 {
        return Err(crate::error::INVALID);
    }
    count(invoke(
        call::VIDEO,
        frame.as_ptr() as usize,
        usize::from(left) | (usize::from(top) << 16),
        usize::from(right) | (usize::from(bottom) << 16),
        0,
    ))
}

pub fn palette(index: u8, r: u8, g: u8, b: u8) -> Result<usize> {
    count(invoke(call::PALETTE, index.into(), r.into(), g.into(), b.into()))
}

/// Coordinates and buttons packed as x (10 bits), y (9 bits), buttons (3 bits).
pub fn pointer() -> u32 {
    invoke(call::POINTER, 0, 0, 0, 0) as u32
}

/// RTC time encoded as HH:MM:SS in three bytes.
pub fn time() -> u32 {
    invoke(call::TIME, 0, 0, 0, 0) as u32
}

/// Inspect a task slot. Empty slots return false, end of table returns MISSING.
pub fn task(index: usize, out: &mut crate::TaskInfo) -> Result<bool> {
    count(invoke(call::TASK, index, out as *mut _ as usize, 0, 0)).map(|n| n != 0)
}

pub fn net_init(mac: &mut [u8;6]) -> Result<usize> {
    count(invoke(call::NET_INIT, mac.as_mut_ptr() as usize, 0, 0, 0))
}
pub fn net_send(frame: &[u8]) -> Result<usize> {
    count(invoke(call::NET_TX, frame.as_ptr() as usize, frame.len(), 0, 0))
}
pub fn net_receive(frame: &mut [u8;1518]) -> Result<usize> {
    count(invoke(call::NET_RX, frame.as_mut_ptr() as usize, frame.len(), 0, 0))
}
pub fn random(bytes: &mut [u8]) -> Result<usize> {
    count(invoke(call::RANDOM, bytes.as_mut_ptr() as usize, bytes.len(), 0, 0))
}
pub fn epoch() -> u32 { invoke(call::EPOCH, 0, 0, 0, 0) as u32 }

/// Number of currently unallocated physical pages in the application pool.
pub fn free_pages() -> u32 { invoke(call::FREE_PAGES, 0, 0, 0, 0) as u32 }

/// Timer ticks spent idle by the scheduler since this session began.
pub fn idle_ticks() -> u32 { invoke(call::IDLE_TICKS, 0, 0, 0, 0) as u32 }

/// Read one kernel event, newest first. False means the end of the ring.
pub fn log_entry(index: usize, out: &mut crate::LogEntry) -> Result<bool> {
    count(invoke(call::LOG_READ, index, out as *mut _ as usize, 0, 0)).map(|n| n != 0)
}

/// Number of occupied entries on the legacy writable volume, out of 12.
pub fn storage_used() -> Result<usize> { count(invoke(call::STORAGE_USED, 0, 0, 0, 0)) }

/// Read PCI identification, class and header words for a bus/device/function.
pub fn pci_info(bdf: u16, words: &mut [u32; 3]) -> Result<bool> {
    count(invoke(call::PCI_INFO, bdf as usize, words.as_mut_ptr() as usize, 0, 0))
        .map(|n| n != 0)
}

/// Request a guest shutdown or reboot. A successful request does not return.
pub fn power(reboot: bool) -> Result<usize> {
    count(invoke(call::POWER, reboot as usize, 0, 0, 0))
}
