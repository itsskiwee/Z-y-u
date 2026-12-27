//! Timer-preempted user tasks share one kernel stack and one active page table.
use crate::{
    Console,
    files::{File, Storage},
    timer, write_decimal, write_hex_byte,
};
use aunivra_tiny_abi::{MAX_ARGS, MAX_PATH, PAGE, Result, TaskInfo, call, error::*};
use core::{mem::size_of, ptr, slice};

const LEGACY: usize = 0x8000;
const ROOT: usize = 0x9000;
const TABLE: usize = 0xa000;
const TEXT: usize = 0x400000;
const DATA: usize = 0x500000;
const LIMIT: usize = 0x700000;
// Leave one unmapped guard page below the downward-growing stack.
const STACK: usize = 0x701000;
// Shell scripts can nest bounded 4 KiB streams. Keep a guard page below
// a 128 KiB user stack so those calls can report errors safely.
const TOP: usize = 0x721000;

#[derive(Default)]
#[repr(C)]
pub(crate) struct Frame {
    // pushal, then the processor's privilege-transition frame.
    pub(crate) edi: u32,
    esi: u32,
    ebp: u32,
    ignored: u32,
    pub(crate) ebx: u32,
    pub(crate) edx: u32,
    pub(crate) ecx: u32,
    pub(crate) eax: u32,
    ip: u32,
    cs: u32,
    flags: u32,
    sp: u32,
    ss: u32,
}
const _: () = assert!(size_of::<Frame>() == 52);

unsafe extern "C" {
    fn task_resume(frame: *mut Frame) -> u32;
    static task_fault_ip: u32;
    static task_fault_code: u32;
    static task_fault_address: u32;
}

fn fault_hex(console: &mut Console, value: u32) {
    console.write(b"0x");
    for byte in value.to_be_bytes() { write_hex_byte(console, byte); }
}

// The loader, syscall validator and page table share the same boundaries.
// Paging is enabled only between task_resume and its matching trap.
pub(crate) struct Space {
    text: Region,
    data: Region,
    stack: Region,
    text_end: usize,
    heap: usize,
    end: usize,
}

fn clear(start: usize, end: usize) {
    unsafe {
        ptr::write_bytes(start as *mut u8, 0, end - start);
    }
}

// One byte per physical page and a task table sized for the smallest ELF
// (one text and two stack pages). Reserve both at the top of usable RAM.
#[derive(Clone, Copy)]
struct Pool {
    end: usize,
    low: usize,
    slots: usize,
    map: usize,
}
static mut POOL: Pool = Pool {
    end: 0,
    low: 0,
    slots: 0,
    map: 0,
};
// The four pages after the tables are the kernel and interrupt stack.
const FIRST: usize = 0x10000 / PAGE;
const HIGH: usize = 0x100000 / PAGE;
type Slot = Option<Task>;

pub fn initialize(end: usize, low: usize) {
    // Standard PC layout. Never use the VGA/ROM hole or PCI aperture.
    let mut top = end.min(0x80000000) / PAGE;
    let low = (low / PAGE).min(160).min(top);
    if top < HIGH + 4 {
        top = low;
    }
    let count = low.saturating_sub(FIRST) + top.saturating_sub(HIGH);
    if count < 4 {
        return;
    }
    let slots = count / 3;
    let bytes = slots * size_of::<Slot>();
    let end = top - (bytes + top).div_ceil(PAGE);
    clear(end * PAGE + bytes, end * PAGE + bytes + end);
    unsafe {
        POOL = Pool {
            end,
            low,
            slots,
            map: end * PAGE + bytes,
        };
    }
}

pub fn report(c: &mut Console) {
    let pool = unsafe { POOL };
    c.write(b"Shared app pages: ");
    write_decimal(
        c,
        (pool.low.min(pool.end).saturating_sub(FIRST) + pool.end.saturating_sub(HIGH)) as u32,
    );
    c.put(b'\n');
}

#[derive(Default)]
struct Region {
    base: usize,
    pages: usize,
}

/// Reserve physical pages permanently for kernel-owned allocations.
pub fn kernel_pages(pages: usize) -> Result<*mut u8> {
    let mut region = Region::default();
    region.resize(FIRST * PAGE, pages)?;
    Ok(region.base as *mut u8)
}

impl Region {
    fn mark(&self, value: u8) {
        if self.pages != 0 && self.base != LEGACY {
            unsafe {
                ptr::write_bytes((POOL.map + self.base / PAGE) as *mut u8, value, self.pages);
            }
        }
    }

    fn resize(&mut self, preferred: usize, pages: usize) -> Result<()> {
        // Only the scheduler allocates. Temporarily release this region to
        // allow overlapping moves. A failed growth preserves the old mapping.
        let pool = unsafe { POOL };
        self.mark(0);
        let found = core::iter::once(preferred / PAGE)
            .chain(FIRST..pool.low.min(pool.end))
            .chain(HIGH..pool.end)
            .find(|&i| {
                i + pages <= pool.end
                    && i >= FIRST
                    && (i >= HIGH || i + pages <= pool.low)
                    && (i..i + pages).all(|p| unsafe { *((pool.map + p) as *const u8) == 0 })
            });
        let Some(page) = found else {
            self.mark(1);
            return Err(FULL);
        };
        let base = page * PAGE;
        let keep = self.pages.min(pages) * PAGE;
        if keep != 0 && self.base != base {
            unsafe { ptr::copy(self.base as *const u8, base as *mut u8, keep) };
        }
        for old in (self.base..self.base + self.pages * PAGE).step_by(PAGE) {
            if !(base..base + pages * PAGE).contains(&old) {
                clear(old, old + PAGE);
            }
        }
        clear(base + keep, base + pages * PAGE);
        *self = Self { base, pages };
        self.mark(1);
        Ok(())
    }

    fn map(&self, addr: usize, flags: u32) {
        let table = if addr >= TEXT { TABLE + PAGE + (addr - TEXT) / PAGE * 4 }
            else { TABLE + addr / PAGE * 4 };
        for i in 0..self.pages {
            unsafe {
                (table as *mut u32)
                    .add(i)
                    .write((self.base + i * PAGE) as u32 | flags);
            }
        }
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        for r in [&self.text, &self.data, &self.stack] {
            if r.pages != 0 {
                clear(r.base, r.base + r.pages * PAGE);
                r.mark(0);
            }
        }
    }
}

impl Space {
    fn activate(&self) {
        clear(TABLE + 8 * 4, TABLE + 9 * 4);
        clear(TABLE + PAGE, TABLE + 2 * PAGE);
        if self.text_end == TEXT {
            self.text.map(LEGACY, 7);
        } else {
            self.text.map(TEXT, 5);
            self.data.map(DATA, 7);
            self.stack.map(STACK, 7);
        }
    }

    #[inline(never)]
    fn load(storage: &mut Storage, file: File, args: &[u8], legacy: bool) -> Result<(Self, Frame)> {
        let mut space = Space {
            text: Region::default(),
            data: Region::default(),
            stack: Region::default(),
            text_end: TEXT,
            heap: DATA,
            end: DATA,
        };
        let mut frame = Frame {
            cs: 0x1b,
            ss: 0x23,
            flags: 0x202,
            ..Frame::default()
        };
        if legacy {
            if !(1..=3840).contains(&file.size) {
                return Err(INVALID);
            }
            space.text = Region {
                base: LEGACY,
                pages: 1,
            };
            clear(LEGACY, LEGACY + PAGE);
            storage.read(file, 0, unsafe {
                slice::from_raw_parts_mut(LEGACY as *mut u8, file.size)
            })?;

            frame.ip = LEGACY as u32;
            frame.sp = (LEGACY + PAGE) as u32;
        } else {
            frame.ip = space.elf(storage, file)?;
            space.stack.resize(FIRST * PAGE, (TOP - STACK) / PAGE)?;
            frame.sp = arguments(args, space.stack.base)?;
        }
        Ok((space, frame))
    }

    // Static little-endian ELF32. A leading RX segment and optional RW
    // segment avoid relocations and leave the rest of the data window free.
    fn elf(&mut self, storage: &mut Storage, file: File) -> Result<u32> {
        let mut header = [0u8; 52 + 2 * 32];
        if file.size < 84 {
            return Err(INVALID);
        }
        let len = file.size.min(header.len());
        storage.read(file, 0, &mut header[..len])?;
        let u16_at = |i: usize| u16::from_le_bytes(header[i..i + 2].try_into().unwrap());
        let u32_at = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap()) as usize;
        let count = u16_at(44) as usize;
        let entry = u32_at(24);
        if &header[..7] != b"\x7fELF\x01\x01\x01"
            || u16_at(16) != 2
            || u16_at(18) != 3
            || u32_at(20) != 1
            || u32_at(28) != 52
            || u16_at(40) != 52
            || u16_at(42) != 32
            || !(1..=2).contains(&count)
        {
            return Err(INVALID);
        }
        let mut min_offset = 52 + count * 32;
        for i in 0..count {
            let p = 52 + 32 * i;
            let offset = u32_at(p + 4);
            let start = u32_at(p + 8);
            let size = u32_at(p + 16);
            let mem = u32_at(p + 20);
            let flags = u32_at(p + 24);
            let align = u32_at(p + 28);
            let (base, limit, access) = if i == 0 {
                (TEXT, DATA, 5)
            } else {
                (DATA, LIMIT, 6)
            };
            if u32_at(p) != 1
                || start != base
                || flags != access
                || size > mem
                || mem == 0
                || mem > limit - base
                || offset < min_offset
                || offset > file.size
                || size > file.size - offset
                || (align > 1 && (!align.is_power_of_two() || start % align != offset % align))
            {
                return Err(INVALID);
            }
            let end = (start + mem).next_multiple_of(PAGE);
            if i == 0 {
                if !(start..start + size).contains(&entry) {
                    return Err(INVALID);
                }
                self.text_end = end;
            } else {
                self.heap = end;
                self.end = end;
            }
            let r = if i == 0 {
                &mut self.text
            } else {
                &mut self.data
            };
            r.resize(FIRST * PAGE, (end - start) / PAGE)?;
            storage.read(file, offset, unsafe {
                slice::from_raw_parts_mut(r.base as *mut u8, size)
            })?;
            min_offset = offset + size;
        }
        Ok(entry as u32)
    }

    fn resize(&mut self, pages: usize) -> Result<usize> {
        if pages > (LIMIT - self.heap) / PAGE {
            return Err(FULL);
        }
        let new = self.heap + pages * PAGE;
        self.data.resize(if self.data.base == 0 { FIRST * PAGE } else { self.data.base }, (new - DATA) / PAGE)?;
        self.end = new;
        Ok(self.heap)
    }

    fn translate(&self, start: usize, len: usize, write: bool) -> Result<usize> {
        let end = start.checked_add(len).ok_or(POINTER)?;
        if start >= STACK && end <= TOP {
            Ok(self.stack.base + (start - STACK))
        } else if start >= DATA && end <= self.end {
            Ok(self.data.base + (start - DATA))
        } else if !write && start >= TEXT && end <= self.text_end {
            Ok(self.text.base + (start - TEXT))
        } else {
            Err(POINTER)
        }
    }

    pub(crate) fn input(&self, start: usize, len: usize) -> Result<&[u8]> {
        if len == 0 {
            return Ok(&[]);
        }
        let start = self.translate(start, len, false)?;
        Ok(unsafe { slice::from_raw_parts(start as *const u8, len) })
    }

    pub(crate) fn output(&mut self, start: usize, len: usize) -> Result<&mut [u8]> {
        if len == 0 {
            return Ok(&mut []);
        }
        let start = self.translate(start, len, true)?;
        Ok(unsafe { slice::from_raw_parts_mut(start as *mut u8, len) })
    }
}

// cdecl entry with a null return address, argc, argv and a null argv sentinel.
// The top 260 bytes hold all 12 pointers and the command line (at most 96 B).
fn arguments(line: &[u8], base: usize) -> Result<u32> {
    let sp = TOP - 260;
    let block = unsafe { slice::from_raw_parts_mut((base + (sp - STACK)) as *mut u8, 260) };
    let mut count = 0usize;
    let mut pos = 80;
    for arg in line.split(|&b| b == b' ').filter(|arg| !arg.is_empty()) {
        if count == MAX_ARGS || pos + arg.len() >= block.len() {
            return Err(TOO_BIG);
        }
        let slot = 12 + count * 4;
        block[slot..slot + 4].copy_from_slice(&((sp + pos) as u32).to_le_bytes());
        block[pos..pos + arg.len()].copy_from_slice(arg);
        count += 1;
        pos += arg.len() + 1;
    }
    block[4..8].copy_from_slice(&(count as u32).to_le_bytes());
    block[8..12].copy_from_slice(&((sp + 12) as u32).to_le_bytes());
    Ok(sp as u32)
}

fn syscall(f: &Frame, space: &mut Space, c: &mut Console, fs: &mut Storage) -> Result<usize> {
    let (a, b, ptr, len) = (
        f.ecx as usize,
        f.edx as usize,
        f.edi as usize,
        f.ebx as usize,
    );
    match f.eax {
        call::WRITE => {
            if b > PAGE {
                return Err(TOO_BIG);
            }
            let bytes = space.input(a, b)?;
            for &byte in bytes {
                if byte == 12 {
                    c.clear();
                } else if byte == 8 {
                    c.backspace();
                } else {
                    c.text(&[byte]);
                }
            }
            Ok(b)
        }
        call::TICKS => Ok(timer::ticks() as usize),
        call::PAGES => space.resize(a),
        call::PCI_INFO => crate::pci::info(a, b, space),
        call::STORAGE_USED => fs.used_entries(),
        call::LOG_READ => {
            if a >= 64 { return Err(INVALID); }
            if let Some(entry) = crate::event_log::get(a) {
                let out = space.output(b, size_of::<aunivra_tiny_abi::LogEntry>())?;
                unsafe { ptr::write_unaligned(out.as_mut_ptr().cast(), entry); }
                Ok(1)
            } else { Ok(0) }
        }
        // The scheduler has already checked that the caller is the shell.
        call::READ_SECTOR => {
            let out = space.output(ptr, 512)?;
            let sector: &mut [u8; 512] = out.try_into().map_err(|_| POINTER)?;
            crate::ata_pio::Disk::read_physical(a as u32, sector)?;
            Ok(512)
        }
        call::FREE_PAGES => {
            let pool = unsafe { POOL };
            let free = (FIRST..pool.low.min(pool.end)).chain(HIGH..pool.end)
                .filter(|&p| unsafe { *((pool.map + p) as *const u8) == 0 }).count();
            Ok(free)
        }
        #[cfg(feature = "ethernet")]
        call::NET_INIT | call::NET_TX | call::NET_RX | call::RANDOM | call::EPOCH =>
            crate::ethernet::syscall(f.eax, a, b, space),
        call::READ | call::LIST | call::SAVE | call::REMOVE | call::MKDIR | call::CHMOD | call::FILE_MODE | call::CREATE_MODE => {
            // Copy the name first. The output buffer may overlap its address.
            if b > MAX_PATH {
                return Err(INVALID);
            }
            let mut path = [0; MAX_PATH];
            path[..b].copy_from_slice(space.input(a, b)?);
            let path = &path[..b];
            if protected_lock_path(path) { return Err(PERMISSION); }
            match f.eax {
                call::READ => {
                    let file = fs.open(path)?;
                    if file.size > len {
                        return Err(TOO_BIG);
                    }
                    fs.read(file, 0, space.output(ptr, file.size)?)?;
                    Ok(file.size)
                }
                call::LIST => {
                    let out = space.output(ptr, len)?;
                    let mut n = 0;
                    fs.list(path, &mut |name| {
                        if n + name.len() < out.len() {
                            out[n..n + name.len()].copy_from_slice(name);
                            out[n + name.len()] = b'\n';
                        }
                        n += name.len() + 1;
                    })?;
                    if n > len {
                        return Err(TOO_BIG);
                    }
                    Ok(n)
                }
                call::SAVE => {
                    fs.change(path, Some(space.input(ptr, len)?))?;
                    Ok(len)
                }
                call::MKDIR => {
                    fs.mkdir(path)?;
                    Ok(0)
                }
                call::CREATE_MODE => {
                    let size = len & 0x1fff;
                    let mode = ((len >> 13) & 0o777) as u16;
                    let directory = len & (1 << 22) != 0;
                    if len >> 23 != 0 || size > 4096 || (directory && size != 0) { return Err(INVALID); }
                    fs.create(path, space.input(ptr, size)?, directory, mode)?;
                    Ok(size)
                }
                call::CHMOD => {
                    if ptr > 0o777 { return Err(INVALID); }
                    fs.chmod(path, ptr as u16)?;
                    Ok(0)
                }
                call::FILE_MODE => Ok(usize::from(fs.file_mode(path)?)),
                _ => {
                    fs.change(path, None)?;
                    Ok(0)
                }
            }
        }
        _ => Err(UNKNOWN),
    }
}

// The desktop verifier is accessible only through the kernel lock operations.
fn protected_lock_path(path: &[u8]) -> bool {
    cfg!(feature = "init") && path.eq_ignore_ascii_case(b"data/zi-lock")
}

const LOCK_BYTES: usize = 49;
const LOCK_PATH: &[u8] = b"data/zi-lock";

struct DesktopLock {
    credential: [u8; LOCK_BYTES],
    configured: bool,
    locked: bool,
    unavailable: bool,
    failures: u32,
    retry_at: u32,
}

impl DesktopLock {
    fn load(fs: &mut Storage) -> Self {
        let mut lock = Self { credential: [0; LOCK_BYTES], configured: false, locked: true,
            unavailable: true, failures: 0, retry_at: 0 };
        match fs.open(LOCK_PATH) {
            Err(MISSING) => { lock.locked = false; lock.unavailable = false; }
            Ok(file) if file.size == LOCK_BYTES => {
                if fs.read(file, 0, &mut lock.credential).is_ok() && lock.credential[0] == 1 {
                    lock.configured = true;
                    lock.unavailable = false;
                }
            }
            _ => {}
        }
        lock
    }

    fn state(&self) -> usize {
        if self.unavailable { 3 } else if self.locked { 1 } else if self.configured { 2 } else { 0 }
    }

    fn call(&mut self, number: u32, f: &Frame, space: &mut Space, fs: &mut Storage) -> Result<usize> {
        match number {
            call::LOCK_STATE => {
                if self.unavailable { *self = Self::load(fs); }
                Ok(self.state())
            }
            call::LOCK_BEGIN => {
                if self.unavailable { *self = Self::load(fs); }
                if self.configured { self.locked = true; }
                Ok(self.state())
            }
            call::LOCK_SET if !self.configured && !self.unavailable && !self.locked => {
                if f.edx as usize != LOCK_BYTES { return Err(INVALID); }
                let mut candidate = [0; LOCK_BYTES];
                candidate.copy_from_slice(space.input(f.ecx as usize, LOCK_BYTES)?);
                if candidate[0] != 1 || candidate[1..17].iter().all(|&b| b == 0) { return Err(INVALID); }
                fs.change(LOCK_PATH, Some(&candidate))?;
                self.credential = candidate;
                self.configured = true;
                self.locked = true;
                Ok(1)
            }
            call::LOCK_SALT if self.configured && self.locked && !self.unavailable => {
                if f.edx != 16 { return Err(INVALID); }
                space.output(f.ecx as usize, 16)?.copy_from_slice(&self.credential[1..17]);
                Ok(16)
            }
            call::LOCK_VERIFY if self.configured && self.locked && !self.unavailable => {
                if f.edx as usize != LOCK_BYTES { return Err(INVALID); }
                let now = timer::ticks();
                if (now.wrapping_sub(self.retry_at) as i32) < 0 { return Err(TIMEOUT); }
                let candidate = space.input(f.ecx as usize, LOCK_BYTES)?;
                let mut difference = 0u8;
                for (a, b) in candidate.iter().zip(self.credential.iter()) { difference |= a ^ b; }
                if core::hint::black_box(difference) != 0 {
                    self.failures = self.failures.saturating_add(1);
                    let seconds = 1u32 << self.failures.min(6);
                    self.retry_at = now.wrapping_add(seconds * timer::TICKS_PER_SECOND);
                    return Err(PERMISSION);
                }
                self.locked = false;
                self.failures = 0;
                self.retry_at = now;
                Ok(0)
            }
            _ => Err(PERMISSION),
        }
    }
}

// QEMU's PC ACPI power button is available through its firmware interface.
// Refuse the shutdown port on other machines until an ACPI driver is present.
fn power(reboot: u32) -> Result<usize> {
    match reboot {
        1 => {
            if !crate::controller_write(0x64, 0xfe) { return Err(IO); }
            crate::halt_forever()
        }
        0 => {
            unsafe { crate::outw(0x510, 0); }
            for expected in b"QEMU" {
                if unsafe { crate::inb(0x511) } != *expected { return Err(NO_DEVICE); }
            }
            unsafe { crate::outw(0x604, 0x2000); }
            Err(IO)
        }
        _ => Err(INVALID),
    }
}

fn replacement(f: &Frame, space: &Space, fs: &mut Storage, command: &mut [u8]) -> Result<usize> {
    let n = f.edx as usize;
    if n > command.len() {
        return Err(TOO_BIG);
    }
    let bytes = space.input(f.ecx as usize, n)?;
    let (name, _) = crate::split(bytes);
    if !name.ends_with(b".elf") || !bytes.iter().all(|b| (b' '..=b'~').contains(b)) {
        return Err(INVALID);
    }
    fs.open_exec(name)?;
    command[..n].copy_from_slice(bytes);
    Ok(n)
}

#[derive(Clone, Copy)]
enum State {
    Ready,
    Sleep(u32),
    Reading,
    Writing(usize),
}

struct Task {
    frame: Frame,
    space: Space,
    state: State,
    key: Option<u8>,
    name: [u8; 16],
    authority: bool,
    data_access: bool,
}

/// Whether a task is the shell from the read-only boot volume. Programs on the
/// writable volume keep their `data/` prefix, so they cannot take this name.
fn is_shell(name: &[u8; 16]) -> bool {
    name.eq_ignore_ascii_case(b"shell\0\0\0\0\0\0\0\0\0\0\0")
}

// The privilege transition must land in a supervisor-mapped page even
// when the task record itself lives above the active virtual address space.
#[inline(never)]
fn resume(task: &mut Task) -> u32 {
    let mut saved = core::mem::take(&mut task.frame);
    let trap = unsafe { task_resume(&mut saved) };
    task.frame = saved;
    trap
}

#[inline(never)]
fn launch(slot: &mut Option<Task>, fs: &mut Storage, args: &[u8], authority: bool, data_access: bool) -> Result<()> {
    let (program, tail) = crate::split(args);
    if protected_lock_path(program) { return Err(PERMISSION); }
    if cfg!(feature = "init") && !data_access && program.starts_with(b"data/") {
        return Err(PERMISSION);
    }
    let legacy = program.ends_with(b".bin");
    // Flat binaries run from one writable, executable page. Init images reject them.
    if legacy && (cfg!(feature = "init") || !tail.is_empty()) || !legacy && !program.ends_with(b".elf") {
        return Err(INVALID);
    }
    let file = fs.open_exec(program)?;
    let (space, frame) = Space::load(fs, file, args, legacy)?;
    let mut name = [0; 16];
    let short = program.strip_suffix(b".elf").unwrap_or(program);
    let n = short.len().min(name.len());
    name[..n].copy_from_slice(&short[..n]);
    *slot = Some(Task {
        frame,
        space,
        state: State::Ready,
        key: None,
        name,
        authority,
        // Writable-volume programs cannot regain desktop data access by exec.
        data_access: data_access && !program.starts_with(b"data/"),
    });
    crate::event_log::record(aunivra_tiny_abi::LOG_START, 0, name);
    Ok(())
}

// Slot zero owns the terminal. Its children have one input byte and
// backpressure on output: the child's buffer remains live until drained.
fn control(parent: &mut Task, children: &mut [Option<Task>], fs: &mut Storage) -> Result<usize> {
    let f = &parent.frame;
    if f.eax == call::SPAWN {
        let i = children.iter().position(Option::is_none).ok_or(FULL)?;
        let mut line = [0; crate::LINE_CAPACITY];
        let len = replacement(f, &parent.space, fs, &mut line)?;
        let (program, _) = crate::split(&line[..len]);
        let authority = parent.authority && program.eq_ignore_ascii_case(b"shell.elf");
        launch(&mut children[i], fs, &line[..len], authority, parent.data_access)?;
        return Ok(i + 1);
    }
    if f.ecx == 0 {
        return Err(INVALID);
    }
    let slot = children.get_mut(f.ecx as usize - 1).ok_or(MISSING)?;
    let child = slot.as_mut().ok_or(MISSING)?;
    match f.eax {
        call::CLOSE => *slot = None,
        call::SEND => {
            if f.edx == 0 || f.edx > 255 {
                return Err(INVALID);
            }
            if child.key.is_some() {
                return Err(FULL);
            }
            child.key = Some(f.edx as u8);
        }
        _ => {
            if let State::Writing(pos) = child.state {
                let size = child.frame.edx as usize;
                let n = (size - pos).min(f.ebx as usize);
                let bytes = child.space.input(child.frame.ecx as usize, size)?;
                parent
                    .space
                    .output(f.edi as usize, n)?
                    .copy_from_slice(&bytes[pos..pos + n]);
                child.state = if pos + n == size {
                    State::Ready
                } else {
                    State::Writing(pos + n)
                };
                return Ok(n);
            }
        }
    }
    Ok(0)
}

struct Tasks {
    records: *mut Slot,
    initialized: usize,
    capacity: usize,
}

impl Tasks {
    fn prefix(&mut self, count: usize) -> &mut [Slot] {
        let n = count.min(self.capacity);
        // Only this scheduler owns the reserved table. Never borrow an
        // uninitialized Option, even on hardware with nonzero initial RAM.
        unsafe {
            while self.initialized < n {
                self.records.add(self.initialized).write(None);
                self.initialized += 1;
            }
            slice::from_raw_parts_mut(self.records, n)
        }
    }
}

fn schedule(table: &mut Tasks, c: &mut Console, fs: &mut Storage, lock: &mut DesktopLock) -> Result<()> {
    let mut sampled = timer::ticks();
    let mut idle_ticks = 0u32;
    let mut next = 0;
    let mut span = 1;
    loop {
        // Keep one spare slot for spawning. Visits scale with the active set.
        let jobs = table.prefix(span + 1);
        if jobs[0].is_none() {
            break;
        }
        let now = timer::ticks();
        if now != sampled || c.input_pending() {
            sampled = now;
            // Drain complete keyboard and mouse packets on each timer tick.
            for _ in 0..32 {
                if c.interrupted() {
                    return Ok(());
                }
                if !c.input_pending() {
                    break;
                }
            }
            #[cfg(feature = "network-ne2000")]
            c.network.poll();
        }
        let mut ran = false;
        while span > 1 && jobs[span - 1].is_none() {
            span -= 1;
        }
        if next >= span {
            next = 0;
        }
        let round = span;
        for _ in 0..round {
            let i = next;
            next = (next + 1) % round;
            if cfg!(feature = "init") && lock.locked && i != 0 { continue; }
            let Some(task) = &mut jobs[i] else { continue };
            match task.state {
                State::Writing(_) => continue,
                State::Sleep(until) if (now.wrapping_sub(until) as i32) < 0 => continue,
                State::Reading => {
                    let key = if i == 0 { c.queued() } else { task.key.take() };
                    let Some(key) = key else { continue };
                    task.frame.eax = key as u32;
                }
                _ => {}
            }
            ran = true;
            task.state = State::Ready;
            task.space.activate();
            let trap = resume(task);
            let f = &mut task.frame;
            #[cfg(feature = "graphics")]
            if f.eax == call::TASK {
                let index = f.ecx as usize;
                let address = f.edx as usize;
                let info = if index >= span {
                    Err(MISSING)
                } else if let Some(t) = &jobs[index] {
                    let state = match t.state {
                        State::Ready => 0,
                        State::Sleep(_) => 1,
                        State::Reading => 2,
                        State::Writing(_) => 3,
                    };
                    Ok(Some(TaskInfo {
                        id: index as u32,
                        pages: (t.space.text.pages + t.space.data.pages + t.space.stack.pages) as u32,
                        state,
                        name: t.name,
                    }))
                } else {
                    Ok(None)
                };
                let task = jobs[i].as_mut().unwrap();
                let result = info.and_then(|info| {
                    if let Some(info) = info {
                        let out = task.space.output(address, size_of::<TaskInfo>())?;
                        unsafe { ptr::write_unaligned(out.as_mut_ptr().cast::<TaskInfo>(), info) };
                        Ok(1)
                    } else {
                        Ok(0)
                    }
                });
                task.frame.eax = result.unwrap_or_else(|e| e as usize) as u32;
                continue;
            }
            if trap == 1 {
                break;
            }
            if trap >= 0x100 {
                crate::event_log::record(aunivra_tiny_abi::LOG_FAULT, trap - 0x100, task.name);
                c.write(b"program fault vector ");
                write_decimal(c, trap - 0x100);
                c.write(b" ip ");
                fault_hex(c, unsafe { ptr::read_volatile(&raw const task_fault_ip) });
                c.write(b" code ");
                fault_hex(c, unsafe { ptr::read_volatile(&raw const task_fault_code) });
                if trap == 0x10e {
                    c.write(b" address ");
                    fault_hex(c, unsafe { ptr::read_volatile(&raw const task_fault_address) });
                }
                c.put(b'\n');
                jobs[i] = None;
                break;
            }
            if task.space.text_end == TEXT {
                let offset = (f.eax as usize).wrapping_sub(LEGACY);
                let length = f.edx as usize;
                if length > 256 || (length != 0 && offset > PAGE - length) {
                    c.write(b"invalid program output\n");
                } else if length != 0 {
                    c.text(unsafe { slice::from_raw_parts(f.eax as *const u8, length) });
                    c.put(b'\n');
                }
                return Ok(());
            }
            let result = match f.eax {
                call::EXIT => {
                    crate::event_log::record(aunivra_tiny_abi::LOG_EXIT, f.ecx & 255, task.name);
                    if i == 0 && f.ecx != 0 {
                        c.write(b"exit status ");
                        write_decimal(c, f.ecx & 255);
                        c.put(b'\n');
                    }
                    jobs[i] = None;
                    break;
                }
                call::EXEC => {
                    if cfg!(feature = "init") && lock.locked {
                        f.eax = PERMISSION as u32;
                        continue;
                    }
                    let mut line = [0; crate::LINE_CAPACITY];
                    match replacement(f, &task.space, fs, &mut line) {
                        Ok(n) => {
                            let (program, _) = crate::split(&line[..n]);
                            let authority = task.authority && program.eq_ignore_ascii_case(b"shell.elf");
                            let data_access = task.data_access;
                            jobs[i] = None;
                            let result = launch(&mut jobs[i], fs, &line[..n], authority, data_access);
                            if i == 0 {
                                result?;
                            }
                            break;
                        }
                        Err(e) => Err(e),
                    }
                }
                call::SLEEP => {
                    if f.ecx > i32::MAX as u32 {
                        Err(INVALID)
                    } else {
                        task.state = State::Sleep(timer::ticks().wrapping_add(f.ecx));
                        Ok(0)
                    }
                }
                call::IDLE_TICKS => Ok(idle_ticks as usize),
                call::LOCK_STATE | call::LOCK_BEGIN | call::LOCK_SET | call::LOCK_SALT | call::LOCK_VERIFY
                    if cfg!(feature = "init") && i == 0 && task.data_access && task.name.eq_ignore_ascii_case(b"desktop\0\0\0\0\0\0\0\0\0") =>
                    lock.call(f.eax, f, &mut task.space, fs),
                call::LOCK_STATE | call::LOCK_BEGIN | call::LOCK_SET | call::LOCK_SALT | call::LOCK_VERIFY => Err(PERMISSION),
                call::CHMOD if !task.authority || !is_shell(&task.name) => Err(PERMISSION),
                call::READ | call::LIST | call::SAVE | call::REMOVE | call::MKDIR | call::FILE_MODE | call::CREATE_MODE
                | call::LOG_READ | call::PCI_INFO | call::STORAGE_USED | call::NET_INIT | call::NET_TX | call::NET_RX
                    if cfg!(feature = "init") && !task.data_access => Err(PERMISSION),
                call::POWER if task.authority && is_shell(&task.name) => power(f.ecx),
                call::POWER => Err(INVALID),
                // Raw sectors bypass file modes. Only the read-only volume's
                // shell needs them, to browse the FAT32 boot partition.
                call::READ_SECTOR if !task.authority || !is_shell(&task.name) => Err(PERMISSION),
                call::KEY => {
                    let key = if i == 0 {
                        if c.key_count == 0 && c.interrupted() {
                            return Ok(());
                        }
                        c.queued()
                    } else {
                        task.key.take()
                    };
                    if key.is_none() && f.ecx != 0 {
                        task.state = State::Reading;
                    }
                    Ok(key.unwrap_or(0) as usize)
                }
                #[cfg(feature = "graphics")]
                call::VIDEO | call::PALETTE if i == 0 => crate::vga::syscall(f, &task.space),
                #[cfg(feature = "graphics")]
                call::POINTER if i == 0 => Ok(crate::mouse::pointer() as usize),
                #[cfg(feature = "graphics")]
                call::TIME => Ok(crate::rtc::time() as usize),
                call::WRITE if i != 0 => {
                    let n = f.edx as usize;
                    if n > PAGE {
                        Err(TOO_BIG)
                    } else if n == 0 {
                        Ok(0)
                    } else {
                        task.space.input(f.ecx as usize, n).map(|_| {
                            task.state = State::Writing(0);
                            n
                        })
                    }
                }
                call::SPAWN..=call::CLOSE if i == 0 => {
                    if cfg!(feature = "init") && lock.locked {
                        f.eax = PERMISSION as u32;
                        continue;
                    }
                    let spawning = f.eax == call::SPAWN;
                    let (root, children) = jobs.split_first_mut().unwrap();
                    let result = control(root.as_mut().unwrap(), children, fs);
                    if spawning && let Ok(id) = result {
                        span = span.max(id + 1);
                    }
                    result
                }
                _ => syscall(f, &mut task.space, c, fs),
            };
            jobs[i].as_mut().unwrap().frame.eax = result.unwrap_or_else(|e| e as usize) as u32;
            break;
        }
        if !ran {
            let before = timer::ticks();
            c.idle();
            idle_ticks = idle_ticks.wrapping_add(timer::ticks().wrapping_sub(before));
        }
    }
    Ok(())
}

pub fn run(c: &mut Console, fs: &mut Storage, args: &[u8]) -> Result<()> {
    let pool = unsafe { POOL };
    if pool.slots == 0 {
        return Err(FULL);
    }
    let mut table = Tasks {
        records: (pool.end * PAGE) as *mut Slot,
        initialized: 0,
        capacity: pool.slots,
    };
    clear(ROOT, TABLE + 2 * PAGE);
    unsafe {
        (ROOT as *mut u32).write(TABLE as u32 | 7);
        (ROOT as *mut u32).add(1).write((TABLE + PAGE) as u32 | 7);
    }
    Region {
        base: PAGE,
        pages: 7,
    }
    .map(PAGE, 3);
    Region { base: 0xc000, pages: 4 }.map(0xc000, 3);
    let mut lock = DesktopLock::load(fs);
    let (program, _) = crate::split(args);
    let authority = program.eq_ignore_ascii_case(b"shell.elf")
        || cfg!(feature = "init") && program.eq_ignore_ascii_case(b"desktop.elf");
    let result = launch(&mut table.prefix(1)[0], fs, args, authority, true)
        .and_then(|_| schedule(&mut table, c, fs, &mut lock));
    for job in table.prefix(table.initialized) {
        *job = None;
    }
    clear(ROOT, TABLE + 2 * PAGE);
    clear(
        pool.end * PAGE,
        pool.end * PAGE + table.initialized * size_of::<Slot>(),
    );
    result
}
