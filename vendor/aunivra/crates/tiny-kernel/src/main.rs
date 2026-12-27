#![no_std]
#![no_main]

// Make Cargo relink if the memory layout changes.
const _: &str = include_str!("../linker.ld");

use core::{arch::asm, panic::PanicInfo, ptr};

#[cfg(feature = "storage-ata-pio")]
mod ata_pio;
#[cfg(feature = "audio-pc-speaker")]
mod audio;
#[cfg(feature = "storage-ata-pio")]
mod files;
mod interrupts;
#[cfg(any(feature = "network-ne2000", feature = "ethernet"))]
mod ne2000;
#[cfg(feature = "ethernet")]
mod ethernet;
#[cfg(feature = "network-ne2000")]
mod net;
#[cfg(feature = "programs")]
mod task;
#[cfg(feature = "programs")]
mod kernel_heap;
#[cfg(feature = "programs")]
mod pci;
mod timer;
#[cfg(feature = "programs")]
mod event_log;
#[cfg(feature = "graphics")]
mod vga;
#[cfg(feature = "graphics")]
mod mouse;
#[cfg(any(feature = "graphics", feature = "ethernet"))]
mod rtc;

core::arch::global_asm!(include_str!("traps.S"), programs = const cfg!(feature = "programs") as u8, options(att_syntax));
#[cfg(feature = "programs")]
core::arch::global_asm!(include_str!("task.S"), options(att_syntax));

const VGA: *mut u16 = 0x000b_8000 as *mut u16;
const WIDTH: usize = 80;
const HEIGHT: usize = 25;
const COLOR: u16 = 0x0f00;
const LINE_CAPACITY: usize = if cfg!(feature = "storage-ata-pio") {
    96
} else {
    48
};

#[derive(Default)]
struct Console {
    vga: bool,
    column: usize,
    row: usize,
    cr: bool,
    extended: u8,
    shift: u8,
    ctrl: u8,
    meta: u8,
    #[cfg(feature = "programs")]
    keys: [u8; 32],
    #[cfg(feature = "programs")]
    key_count: usize,
    #[cfg(feature = "network-ne2000")]
    network: net::Link,
}

impl Console {
    fn clear(&mut self) {
        for b in b"\x1b[2J\x1b[H" {
            serial(*b);
        }
        if !self.vga {
            return;
        }
        for index in 0..WIDTH * HEIGHT {
            // SAFETY: VGA text memory is a device aperture, not ordinary RAM.
            unsafe { ptr::write_volatile(VGA.add(index), COLOR | u16::from(b' ')) };
        }
        self.column = 0;
        self.row = 0;
    }

    fn put(&mut self, byte: u8) {
        if byte == b'\n' {
            serial(b'\r');
        }
        serial(byte);
        if !self.vga {
            return;
        }
        if byte == b'\r' {
            self.column = 0;
            return;
        }
        if byte == b'\n' {
            self.newline();
            return;
        }
        if self.column >= WIDTH {
            self.newline();
        }
        let index = self.row * WIDTH + self.column;
        // SAFETY: row and column are bounded by this console's dimensions.
        unsafe { ptr::write_volatile(VGA.add(index), COLOR | u16::from(byte)) };
        self.column += 1;
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.put(byte);
        }
    }

    #[cfg(feature = "storage-ata-pio")]
    fn text(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.put(match b {
                b'\n' | b' '..=b'~' => b,
                _ => b'.',
            });
        }
    }

    fn input(&mut self) -> Option<u8> {
        let status = unsafe { inb(COM + 5) };
        if status != 0xff && status & 1 != 0 {
            let b = unsafe { inb(COM) };
            let skip = self.cr && b == b'\n';
            self.cr = b == b'\r';
            return (!skip && status & 0x1e == 0).then_some(if self.cr { b'\n' } else { b });
        }
        let scan = poll_scancode()?;
        if self.extended == 0xe0 {
            self.extended = 0;
            match scan {
                0x1d => self.ctrl |= 2,
                0x9d => self.ctrl &= !2,
                0x38 => self.meta |= 1,
                0xb8 => self.meta &= !1,
                0x5b | 0x5c => self.meta |= 2,
                0xdb | 0xdc => self.meta &= !2,
                0x1c => return Some(b'\n'),
                0x35 => return Some(b'/'),
                #[cfg(feature = "graphics")]
                0x37 => return Some(aunivra_tiny_abi::key::SCREENSHOT),
                #[cfg(feature = "graphics")]
                0x48 | 0x50 | 0x4b | 0x4d if self.meta & 2 != 0 => {
                    use aunivra_tiny_abi::key::*;
                    return Some(match (scan, self.ctrl != 0) {
                        (0x4b, true) => PREVIOUS_DESKTOP,
                        (0x4d, true) => NEXT_DESKTOP,
                        (0x48, _) => SNAP_UP,
                        (0x50, _) => SNAP_DOWN,
                        (0x4b, _) => SNAP_LEFT,
                        _ => SNAP_RIGHT,
                    });
                }
                #[cfg(feature = "graphics")]
                0x48 if self.ctrl != 0 => return Some(0x85),
                0x50 if self.ctrl != 0 => return Some(0x86),
                0x4b if self.ctrl != 0 => return Some(0x87),
                0x4d if self.ctrl != 0 => return Some(0x88),
                0x48 => return Some(0x80), // up
                #[cfg(feature = "graphics")]
                0x50 => return Some(0x81), // down
                #[cfg(feature = "graphics")]
                0x4b => return Some(0x82), // left
                #[cfg(feature = "graphics")]
                0x4d => return Some(0x83), // right
                #[cfg(feature = "graphics")]
                0x53 => return Some(0x84), // delete
                _ => {}
            }
            return None;
        }
        if self.extended > 0 {
            self.extended -= 1;
            return None;
        }
        #[cfg(feature = "graphics")]
        if self.meta & 2 != 0 {
            use aunivra_tiny_abi::key::*;
            let action = match scan {
                0x12 => FILES,
                0x14 => TERMINAL,
                0x26 => LOCK,
                0x20 => DESKTOP,
                0x1f if self.shift != 0 => REGION,
                0x1f => SEARCH,
                0x17 => SETTINGS,
                _ => 0,
            };
            if action != 0 { return Some(action); }
            if scan < 0x80 && scan != 0x1d && scan != 0x2a && scan != 0x36
                && scan != 0x38 && scan != 0x60
            {
                return None;
            }
        }
        match scan {
            // A release already queued at reset can still be an untranslated
            // set-2 F0 pair. Never interpret its second byte as a key press.
            0xe0 => self.extended = 0xe0,
            0xf0 => self.extended = 1,
            0xe1 => self.extended = 5,
            0x1d => self.ctrl |= 1,
            0x9d => self.ctrl &= !1,
            0x38 => self.meta |= 1,
            0xb8 => self.meta &= !1,
            0x2a => self.shift |= 1,
            0xaa => self.shift &= !1,
            0x36 => self.shift |= 2,
            0xb6 => self.shift &= !2,
            #[cfg(feature = "graphics")]
            0x2e if self.ctrl != 0 => return Some(aunivra_tiny_abi::key::COPY),
            #[cfg(not(feature = "graphics"))]
            0x2e if self.ctrl != 0 => return Some(3),
            #[cfg(feature = "graphics")]
            0x2d if self.ctrl != 0 => return Some(aunivra_tiny_abi::key::CUT),
            #[cfg(feature = "graphics")]
            0x2f if self.ctrl != 0 && self.shift != 0 => return Some(aunivra_tiny_abi::key::PASTE_PLAIN),
            #[cfg(feature = "graphics")]
            0x2f if self.ctrl != 0 => return Some(aunivra_tiny_abi::key::PASTE),
            #[cfg(feature = "graphics")]
            0x1e if self.ctrl != 0 => return Some(aunivra_tiny_abi::key::SELECT_ALL),
            #[cfg(feature = "graphics")]
            0x0f if self.meta & 1 != 0 => return Some(aunivra_tiny_abi::key::SWITCH),
            #[cfg(feature = "graphics")]
            0x01 if self.ctrl != 0 && self.shift != 0 => return Some(aunivra_tiny_abi::key::TASKS),
            #[cfg(feature = "graphics")]
            0x1f if self.ctrl != 0 => return Some(19), // Ctrl+S
            #[cfg(feature = "graphics")]
            0x21 if self.ctrl != 0 => return Some(6), // Ctrl+F
            #[cfg(feature = "graphics")]
            0x13 if self.ctrl != 0 => return Some(18), // Ctrl+R
            #[cfg(feature = "graphics")]
            0x26 if self.ctrl != 0 => return Some(12), // Ctrl+L
            #[cfg(feature = "graphics")]
            0x24 if self.ctrl != 0 => return Some(0x8a), // Ctrl+K
            #[cfg(feature = "graphics")]
            0x25 if self.ctrl != 0 => return Some(0x89), // Ctrl+J
            #[cfg(feature = "graphics")]
            0x11 if self.ctrl != 0 => return Some(23), // Ctrl+W
            0x1c => return Some(b'\n'),
            0x0e => return Some(8),
            #[cfg(feature = "graphics")]
            0x3b..=0x41 => return Some(0x90 + scan - 0x3b), // F1 through F7
            #[cfg(feature = "programs")]
            0x31 if self.ctrl != 0 => return Some(14),
            #[cfg(feature = "programs")]
            0x0f => return Some(9),
            #[cfg(feature = "programs")]
            0x01 => return Some(27),
            _ => return key_ascii(scan, self.shift != 0),
        }
        None
    }

    // Keep ordinary typeahead while a program runs. Ctrl+C is checked even
    // when the queue is full or the program never makes a system call. An init
    // image has no console to return to: input must never stop the desktop,
    // because that would discard its lock screen.
    #[cfg(feature = "programs")]
    fn interrupted(&mut self) -> bool {
        match self.input() {
            Some(3) if cfg!(feature = "init") => {}
            Some(3) => {
                self.key_count = 0;
                self.write(b"^C\n");
                return true;
            }
            Some(b) if self.key_count < self.keys.len() => {
                self.keys[self.key_count] = b;
                self.key_count += 1;
            }
            // A full queue drops the newest key and leaves the program running.
            Some(_) | None => {}
        }
        false
    }

    #[cfg(feature = "programs")]
    fn queued(&mut self) -> Option<u8> {
        if self.key_count == 0 {
            return None;
        }
        let b = self.keys[0];
        self.keys.copy_within(1..self.key_count, 0);
        self.key_count -= 1;
        Some(b)
    }

    fn next_key(&mut self) -> Option<u8> {
        #[cfg(feature = "programs")]
        if let Some(b) = self.queued() {
            return Some(b);
        }
        self.input()
    }

    #[cfg(feature = "programs")]
    fn input_pending(&self) -> bool {
        let serial = unsafe { inb(COM + 5) };
        let keyboard = unsafe { inb(0x64) };
        (serial != 0xff && serial & 1 != 0) || (keyboard != 0xff && keyboard & 1 != 0)
    }

    fn idle(&mut self) {
        #[cfg(feature = "network-ne2000")]
        if self.network.poll() {
            return;
        }
        // IRQ0 bounds polling latency to one timer tick.
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }

    fn newline(&mut self) {
        self.column = 0;
        if self.row + 1 < HEIGHT {
            self.row += 1;
        } else {
            // Shift one row at a time in the text aperture, without a shadow buffer.
            unsafe {
                for cell in 0..(HEIGHT - 1) * WIDTH {
                    ptr::write_volatile(VGA.add(cell), ptr::read_volatile(VGA.add(cell + WIDTH)));
                }
                for cell in (HEIGHT - 1) * WIDTH..HEIGHT * WIDTH {
                    ptr::write_volatile(VGA.add(cell), COLOR | u16::from(b' '));
                }
            }
        }
    }

    fn backspace(&mut self) {
        for b in b"\x08 \x08" {
            serial(*b);
        }
        if !self.vga || (self.column == 0 && self.row == 0) {
            return;
        }
        if self.column == 0 {
            self.row -= 1;
            self.column = WIDTH;
        }
        self.column -= 1;
        let index = self.row * WIDTH + self.column;
        // SAFETY: row and column stay within the console dimensions.
        unsafe { ptr::write_volatile(VGA.add(index), COLOR | u16::from(b' ')) };
    }
}

const COM: u16 = 0x3f8;

fn serial(byte: u8) {
    for _ in 0..65536 {
        let status = unsafe { inb(COM + 5) };
        if status == 0xff {
            return;
        }
        if status & 0x20 != 0 {
            unsafe { outb(COM, byte) };
            break;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start(bios: u32, _end: usize, _low: usize) -> ! {
    unsafe {
        outb(COM + 3, 0x80);
        outb(COM, 1); // 115200 baud, 8N1
        outb(COM + 1, 0);
        outb(COM + 3, 3);
        outb(COM + 1, 0);
        outb(COM + 2, 7);
        outb(COM + 4, 3);
        if bios == 0 {
            // i8042 translation to set 1, IRQs masked.
            if controller_write(0x64, 0x60) {
                controller_write(0x60, 0x64);
            }
        }
    }
    let mut console = Console {
        vga: bios == 1,
        ..Console::default()
    };
    console.clear();
    console.write(b"AUNIVRA i686\n");
    #[cfg(feature = "storage-ata-pio")]
    if bios == 3 {
        unsafe { ata_pio::initialize_boot_ram(); }
    }
    #[cfg(feature = "programs")]
    task::initialize(_end, _low);
    #[cfg(feature = "programs")]
    kernel_heap::initialize();
    #[cfg(feature = "graphics")]
    if matches!(bios, 2 | 3) {
        vga::initialize();
        mouse::initialize();
    }
    interrupts::install();
    timer::initialize();
    #[cfg(feature = "programs")]
    {
        event_log::initialize();
        event_log::record(aunivra_tiny_abi::LOG_BOOT, bios, [0; 16]);
    }
    unsafe { asm!("sti", options(nomem, nostack)) };
    #[cfg(feature = "init")]
    supervise(&mut console);
    #[cfg(not(feature = "init"))]
    {
        console.write(b"Type help for commands.\n");
        command_loop(&mut console)
    }
}

/// Keep the desktop running. The kernel console has no authentication, so an
/// init image never exposes it, even when the desktop faults or cannot start.
#[cfg(feature = "init")]
fn supervise(console: &mut Console) -> ! {
    loop {
        console.key_count = 0;
        files::command(console, b"run", b"desktop.elf");
        console.write(b"Desktop stopped, restarting\n");
        // Bound the restart rate if the desktop fails immediately.
        let start = timer::ticks();
        while timer::ticks().wrapping_sub(start) < timer::TICKS_PER_SECOND {
            console.idle();
        }
    }
}

#[cfg_attr(feature = "init", allow(dead_code))]
fn command_loop(console: &mut Console) -> ! {
    let mut line = [0u8; LINE_CAPACITY];
    loop {
        console.write(b"> ");
        let mut length = 0;
        let mut overflow = false;
        loop {
            let Some(byte) = console.next_key() else {
                console.idle();
                continue;
            };
            match byte {
                b'\r' | b'\n' => {
                    console.put(b'\n');
                    if overflow {
                        console.write(b"line too long\n");
                    } else {
                        dispatch(console, &mut line[..length]);
                    }
                    break;
                }
                3 => {
                    console.write(b"^C\n");
                    break;
                }
                8 | 127 if length != 0 => {
                    length -= 1;
                    console.backspace();
                }
                b' '..=b'~' if length < LINE_CAPACITY => {
                    line[length] = byte;
                    length += 1;
                    console.put(byte);
                }
                b' '..=b'~' => overflow = true,
                _ => {}
            }
        }
    }
}

fn split(line: &[u8]) -> (&[u8], &[u8]) {
    match line.iter().position(|&b| b == b' ') {
        Some(i) => (&line[..i], &line[i + 1..]),
        None => (line, b""),
    }
}

fn dispatch(console: &mut Console, line: &mut [u8]) {
    let cmd_len = split(line).0.len();
    line[..cmd_len].make_ascii_lowercase();
    let (command, _args) = split(line);
    if !_args.is_empty() {
        #[cfg(feature = "storage-ata-pio")]
        files::command(console, command, _args);
        #[cfg(not(feature = "storage-ata-pio"))]
        console.write(b"unknown command; type help\n");
        return;
    }
    if command.is_empty() {
        return;
    }
    if command == b"help" {
        console.write(b"help version mem uptime");
        #[cfg(feature = "audio-pc-speaker")]
        console.write(b" beep");
        #[cfg(feature = "storage-ata-pio")]
        console.write(b" disk readsector ls cat save rm");
        #[cfg(feature = "network-ne2000")]
        console.write(b" net netpoll");
        #[cfg(feature = "programs")]
        console.write(b" run");
        console.write(b" clear reboot\n");
    } else if command == b"version" {
        console.write(b"Aunivra i686 ");
        console.write(env!("CARGO_PKG_VERSION").as_bytes());
        console.put(b'\n');
    } else if command == b"mem" {
        unsafe extern "C" {
            static __kernel_end: u8;
        }
        console.write(b"Kernel bytes: ");
        write_decimal(console, ptr::addr_of!(__kernel_end) as u32 - 0x1000);
        let mut p = 0xc000;
        while p < 0x10000 && unsafe { ptr::read_volatile(p as *const u32) } == 0xa5a5a5a5 {
            p += 4;
        }
        console.write(b" stack high water: ");
        write_decimal(console, 0x10000 - p);
        console.write(b"/16384 B\n");
        #[cfg(feature = "programs")]
        task::report(console);
    } else if command == b"uptime" {
        console.write(b"Uptime: ");
        write_decimal(console, timer::ticks() / timer::TICKS_PER_SECOND);
        console.write(b" seconds\n");
    } else if command == b"clear" {
        console.clear();
    } else if command == b"reboot" {
        if controller_write(0x64, 0xfe) {
            halt_forever();
        }
        console.write(b"reboot unavailable\n");
    } else {
        match command {
            #[cfg(feature = "audio-pc-speaker")]
            b"beep" => audio::beep(console),
            #[cfg(feature = "network-ne2000")]
            b"net" => net::start(console),
            #[cfg(feature = "network-ne2000")]
            b"netpoll" => net::status(console),
            #[cfg(feature = "storage-ata-pio")]
            _ => files::command(console, command, _args),
            #[cfg(not(feature = "storage-ata-pio"))]
            _ => console.write(b"unknown command; type help\n"),
        }
    }
}

fn controller_write(port: u16, value: u8) -> bool {
    for _ in 0..65536 {
        let status = unsafe { inb(0x64) };
        if status == 0xff {
            break;
        }
        if status & 2 == 0 {
            unsafe {
                outb(port, value);
            }
            return true;
        }
    }
    false
}

fn poll_scancode() -> Option<u8> {
    let status = unsafe { inb(0x64) };
    if status == 0xff || status & 1 == 0 {
        return None;
    }
    let scan = unsafe { inb(0x60) };
    #[cfg(feature = "graphics")]
    if status & 0x20 != 0 {
        mouse::accept(scan);
        return None;
    }
    (status & 0xe0 == 0).then_some(scan)
}

fn key_ascii(code: u8, shift: bool) -> Option<u8> {
    // Printable US set-1 keys indexed by make code, starting at 0x02.
    const NORMAL: &[u8] = b"1234567890-=\0\0qwertyuiop[]\0\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
    const SHIFT: &[u8] = b"!@#$%^&*()_+\0\0QWERTYUIOP{}\0\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
    let keys = if shift { SHIFT } else { NORMAL };
    keys.get(code.checked_sub(2)? as usize)
        .copied()
        .filter(|&key| key != 0)
}

fn write_decimal(console: &mut Console, value: u32) {
    let mut digits = [0u8; 10];
    let mut number = value;
    let mut length = 0;
    loop {
        digits[length] = b'0' + (number % 10) as u8;
        length += 1;
        number /= 10;
        if number == 0 {
            break;
        }
    }
    while length != 0 {
        length -= 1;
        console.put(digits[length]);
    }
}

unsafe fn outb(port: u16, value: u8) {
    // SAFETY: callers use fixed legacy PC hardware ports while running at CPL0.
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
    };
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    // SAFETY: callers read fixed legacy PC hardware ports while running at CPL0.
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags))
    };
    value
}

#[cfg(any(feature = "network-ne2000", feature = "ethernet"))]
unsafe fn outw(port: u16, value: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags))
    };
}

#[cfg(any(feature = "network-ne2000", feature = "ethernet"))]
unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    unsafe {
        asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack, preserves_flags))
    };
    value
}

#[cfg(feature = "storage-ata-pio")]
fn parse_decimal(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut value = 0u32;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

#[cfg(any(feature = "network-ne2000", feature = "storage-ata-pio"))]
fn write_hex_byte(console: &mut Console, value: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    console.put(HEX[(value >> 4) as usize]);
    console.put(HEX[(value & 0x0f) as usize]);
}

#[unsafe(no_mangle)]
pub extern "C" fn tiny_exception(vector: u32, error: u32) -> ! {
    unsafe { asm!("cli", options(nomem, nostack)) };
    let mut console = Console {
        vga: true,
        ..Console::default()
    };
    console.write(b"FATAL CPU EXCEPTION ");
    write_decimal(&mut console, vector);
    console.write(b" error ");
    write_decimal(&mut console, error);
    console.put(b'\n');
    halt_forever()
}

fn halt_forever() -> ! {
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    unsafe { asm!("cli", options(nomem, nostack)) };
    let mut console = Console {
        vga: true,
        ..Console::default()
    };
    console.write(b"KERNEL PANIC\n");
    halt_forever()
}
