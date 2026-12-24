//! VGA mode 12h and polled PS/2 input for the native desktop.
//! All calls run with interrupts disabled on the single active CPU.
use crate::interrupts::out;
use core::{arch::asm, ptr};
use zi_native_kernel::{abi, keyboard::Keyboard};

fn input(port: u16) -> u8 {
    let value: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack));
    }
    value
}
fn out_word(port: u16, value: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack));
    }
}
fn register(index_port: u16, data_port: u16, index: u8, value: u8) {
    out(index_port, index);
    out(data_port, value);
}

struct Input {
    keyboard: Keyboard,
    keys: [u8; 64],
    head: usize,
    count: usize,
    x: i16,
    y: i16,
    buttons: u8,
    reported: (i16, i16, u8),
    packet: [u8; 3],
    used: usize,
}
impl Input {
    const fn new() -> Self {
        Self {
            keyboard: Keyboard::new(),
            keys: [0; 64],
            head: 0,
            count: 0,
            x: 320,
            y: 240,
            buttons: 0,
            reported: (320, 240, 0),
            packet: [0; 3],
            used: 0,
        }
    }
    fn accept(&mut self, byte: u8, mouse: bool) {
        if !mouse {
            if let Some(key) = self.keyboard.accept(byte) {
                if self.count < self.keys.len() {
                    self.keys[(self.head + self.count) % self.keys.len()] = key;
                    self.count += 1;
                }
            }
            return;
        }
        if self.used == 0 && byte & 8 == 0 {
            return;
        }
        self.packet[self.used] = byte;
        self.used += 1;
        if self.used == 3 {
            self.used = 0;
            let [flags, dx, dy] = self.packet;
            self.buttons = flags & 7;
            if flags & 0xc0 == 0 {
                let dx = i16::from(dx) - if flags & 0x10 != 0 { 256 } else { 0 };
                let dy = i16::from(dy) - if flags & 0x20 != 0 { 256 } else { 0 };
                self.x = (self.x + dx).clamp(0, 639);
                self.y = (self.y - dy).clamp(0, 479);
            }
        }
    }
    fn poll(&mut self) {
        #[cfg(feature = "usb-uhci")]
        unsafe {
            super::uhci::poll_input(|event| match event {
                super::uhci::InputEvent::Scan(scan) => self.accept(scan, false),
                super::uhci::InputEvent::Mouse { dx, dy, buttons } => {
                    self.x = (self.x + i16::from(dx)).clamp(0, 639);
                    self.y = (self.y + i16::from(dy)).clamp(0, 479);
                    self.buttons = buttons;
                }
            });
        }
        for _ in 0..64 {
            let status = input(0x64);
            if status == 0xff || status & 1 == 0 {
                break;
            }
            let byte = input(0x60);
            if status & 0xc0 == 0 {
                self.accept(byte, status & 0x20 != 0);
            }
        }
    }
}
static mut INPUT: Input = Input::new();
static mut ACTIVE: bool = false;

const FONT: &[u8; 4096] = include_bytes!("../../../crates/desktop/src/font8x16.bin");
static mut LOGIN_FRAME: [u8; abi::VIDEO_BAND_BYTES] = [0; abi::VIDEO_BAND_BYTES];

/// Draw the trusted login screen using kernel-owned memory.
pub fn login_screen(label: &[u8], value: &[u8], locked: bool) {
    fn rect(frame: &mut [u8], top: usize, x: usize, y: usize, width: usize, height: usize, color: u8) {
        for row in y.max(top)..(y + height).min(top + abi::VIDEO_BAND_HEIGHT) {
            for col in x..(x + width).min(abi::VIDEO_WIDTH) {
                let offset = (row - top) * abi::VIDEO_STRIDE + col / 8;
                let mask = 0x80 >> (col % 8);
                for plane in 0..4 {
                    let byte = &mut frame[plane * abi::VIDEO_STRIDE * abi::VIDEO_BAND_HEIGHT + offset];
                    if color & (1 << plane) != 0 {
                        *byte |= mask;
                    } else {
                        *byte &= !mask;
                    }
                }
            }
        }
    }
    fn text(frame: &mut [u8], top: usize, x: usize, y: usize, color: u8, bytes: &[u8]) {
        if y + 16 <= top || y >= top + abi::VIDEO_BAND_HEIGHT { return; }
        for (i, &byte) in bytes.iter().enumerate() {
            for row in 0..16 {
                let bits = FONT[usize::from(byte) * 16 + row];
                for col in 0..8 {
                    if bits & (0x80 >> col) != 0 {
                        rect(frame, top, x + i * 8 + col, y + row, 1, 1, color);
                    }
                }
            }
        }
    }
    unsafe {
        let frame = &mut *(&raw mut LOGIN_FRAME);
        for (index, rgb) in [
            (0, 0x182b3a),
            (1, 0x34576f),
            (2, 0xd8dce0),
            (3, 0xffffff),
            (4, 0x101820),
        ] {
            palette(index, rgb);
        }
        for top in (0..abi::VIDEO_HEIGHT).step_by(abi::VIDEO_BAND_HEIGHT) {
            frame.fill(0);
            rect(frame, top, 0, 0, 640, 48, 1);
            rect(frame, top, 92, 138, 456, 196, 2);
            rect(frame, top, 112, 230, 416, 28, 3);
            text(frame, top, 24, 16, 3, if locked {
                b"Ziyou - Session locked"
            } else { b"Ziyou - Sign in" });
            text(frame, top, 112, 160, 4, if locked {
                b"Unlock your session"
            } else { b"Sign in to your account" });
            text(frame, top, 112, 204, 4, label);
            text(frame, top, 120, 236, 4, &value[..value.len().min(48)]);
            text(frame, top, 112, 290, 4, b"Press Enter to continue");
            present_band(frame, top);
        }
    }
}

/// Request a desktop redraw after the trusted screen is dismissed.
pub fn queue_redraw() {
    unsafe {
        let state = &mut *(&raw mut INPUT);
        if state.count < state.keys.len() {
            state.keys[(state.head + state.count) % state.keys.len()] = 0x8f;
            state.count += 1;
        }
    }
}

fn controller_write(port: u16, value: u8) -> bool {
    for _ in 0..65536 {
        if input(0x64) & 2 == 0 {
            out(port, value);
            return true;
        }
    }
    false
}

pub unsafe fn initialize() {
    // Program the VGA-compatible adapter for 640×480, 16 colors.
    out_word(0x1ce, 4);
    out_word(0x1cf, 0);
    out(0x3c2, 0xe3);
    for (i, v) in [0x03, 0x01, 0x0f, 0x00, 0x06].into_iter().enumerate() {
        register(0x3c4, 0x3c5, i as u8, v);
    }
    register(0x3d4, 0x3d5, 0x11, 0x0e);
    let crtc = [
        0x5f, 0x4f, 0x50, 0x82, 0x54, 0x80, 0x0b, 0x3e, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xea, 0x8c, 0xdf, 0x28, 0x00, 0xe7, 0x04, 0xe3, 0xff,
    ];
    for (i, v) in crtc.into_iter().enumerate() {
        register(0x3d4, 0x3d5, i as u8, v);
    }
    for (i, v) in [0, 0, 0, 0, 0, 0, 5, 0x0f, 0xff].into_iter().enumerate() {
        register(0x3ce, 0x3cf, i as u8, v);
    }
    for i in 0..21u8 {
        let _ = input(0x3da);
        out(0x3c0, i);
        out(
            0x3c0,
            match i {
                0..=15 => i,
                16 => 1,
                18 => 0x0f,
                _ => 0,
            },
        );
    }
    let _ = input(0x3da);
    out(0x3c0, 0x20);
    // Enable translated set-1 keyboard and auxiliary interrupts in the controller.
    for _ in 0..64 {
        if input(0x64) & 1 == 0 {
            break;
        }
        let _ = input(0x60);
    }
    if controller_write(0x64, 0x20) {
        for _ in 0..65536 {
            if input(0x64) & 0x21 == 1 {
                let config = (input(0x60) | 0x43) & !0x30;
                if controller_write(0x64, 0x60) {
                    let _ = controller_write(0x60, config);
                }
                break;
            }
        }
    }
    let _ = controller_write(0x64, 0xae);
    // Enable the auxiliary device and consume its acknowledgement.
    if controller_write(0x64, 0xa8) && controller_write(0x64, 0xd4) && controller_write(0x60, 0xf4)
    {
        for _ in 0..65536 {
            if input(0x64) & 0x21 == 0x21 {
                let _ = input(0x60);
                break;
            }
        }
    }
    unsafe {
        (&raw mut INPUT).write(Input::new());
        (&raw mut ACTIVE).write(true);
    }
}

pub fn active() -> bool {
    unsafe { (&raw const ACTIVE).read() }
}

pub fn palette(index: u8, rgb: u32) {
    out(0x3c8, index);
    out(0x3c9, ((rgb >> 16) as u8) >> 2);
    out(0x3c9, ((rgb >> 8) as u8) >> 2);
    out(0x3c9, (rgb as u8) >> 2);
}

pub fn key() -> u8 {
    unsafe {
        let state = &mut *(&raw mut INPUT);
        state.poll();
        if state.count == 0 {
            return 0;
        }
        let key = state.keys[state.head];
        state.head = (state.head + 1) % state.keys.len();
        state.count -= 1;
        key
    }
}

pub fn pointer() -> u64 {
    unsafe {
        let state = &mut *(&raw mut INPUT);
        state.poll();
        state.reported = (state.x, state.y, state.buttons);
        state.x as u64 | ((state.y as u64) << 10) | (u64::from(state.buttons) << 19)
    }
}

/// Poll the controller and report unconsumed keyboard or pointer activity.
pub fn has_event() -> bool {
    unsafe {
        let state = &mut *(&raw mut INPUT);
        state.poll();
        state.count != 0 || state.reported != (state.x, state.y, state.buttons)
    }
}

/// Read a consistent RTC snapshot, returning HH:MM:SS in three bytes.
pub fn clock_time() -> u32 {
    let register = |index: u8| {
        out(0x70, index | 0x80);
        input(0x71)
    };
    let mut result = 0;
    for _ in 0..128 {
        if register(0x0a) & 0x80 != 0 {
            continue;
        }
        let second = register(0);
        let minute = register(2);
        let hour = register(4);
        let mode = register(0x0b);
        if second != register(0) {
            continue;
        }
        let decode = |n: u8| {
            if mode & 4 != 0 {
                n
            } else {
                (n >> 4) * 10 + (n & 15)
            }
        };
        let mut h = decode(hour & 0x7f);
        if mode & 2 == 0 {
            h = h % 12 + if hour & 0x80 != 0 { 12 } else { 0 };
        }
        let (m, s) = (decode(minute), decode(second));
        if h < 24 && m < 60 && s < 60 {
            result = (u32::from(h) << 16) | (u32::from(m) << 8) | u32::from(s);
            break;
        }
    }
    out(0x70, 0x0d);
    result
}

/// Bounds are validated by the syscall handler. VGA writes use device memory.
pub fn present(frame: &[u8], left: usize, top: usize, right: usize, bottom: usize) {
    present_rows(frame, left, top, right, bottom, abi::VIDEO_HEIGHT, 0);
}

/// Present a packed, full-width band after bounds validation by the caller.
pub fn present_band(frame: &[u8], top: usize) {
    present_rows(frame, 0, top, abi::VIDEO_WIDTH, top + abi::VIDEO_BAND_HEIGHT,
        abi::VIDEO_BAND_HEIGHT, top);
}

fn present_rows(frame: &[u8], left: usize, top: usize, right: usize, bottom: usize,
    source_height: usize, source_top: usize)
{
    let first = left / 8;
    let end = right.div_ceil(8);
    // A banded frame waits once at its first band.
    if source_height == abi::VIDEO_HEIGHT || top == 0 {
        for _ in 0..65536 {
            if input(0x3da) & 8 == 0 {
                break;
            }
        }
        for _ in 0..65536 {
            if input(0x3da) & 8 != 0 {
                break;
            }
        }
    }
    for plane in 0..4 {
        register(0x3c4, 0x3c5, 2, 1 << plane);
        for row in top..bottom {
            let offset = row * abi::VIDEO_STRIDE + first;
            unsafe {
                asm!("cld", "rep movsb",
                    inout("rsi") frame.as_ptr().add(plane * abi::VIDEO_STRIDE * source_height
                        + (row - source_top) * abi::VIDEO_STRIDE + first) => _,
                    inout("rdi") ptr::with_exposed_provenance_mut::<u8>(0xa0000 + offset) => _,
                    inout("rcx") (end - first) => _, options(nostack));
            }
        }
    }
}
