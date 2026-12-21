//! Polled PS/2 auxiliary port. The foreground owns the controller.
use crate::{controller_write, inb};

struct Mouse {
    x: i16,
    y: i16,
    buttons: u8,
    packet: [u8; 3],
    used: usize,
}

static mut MOUSE: Mouse = Mouse {
    x: 320, y: 240, buttons: 0, packet: [0; 3], used: 0,
};

pub fn initialize() {
    if !controller_write(0x64, 0xa8) || !controller_write(0x64, 0xd4)
        || !controller_write(0x60, 0xf4) {
        return;
    }
    // Consume the device ACK before accepting movement packets.
    for _ in 0..65536 {
        let status = unsafe { inb(0x64) };
        if status & 0x21 == 0x21 {
            let _ = unsafe { inb(0x60) };
            return;
        }
    }
}

pub fn accept(byte: u8) {
    // Called only by the foreground input loop.
    let m = unsafe { &mut *core::ptr::addr_of_mut!(MOUSE) };
    if m.used == 0 && byte & 8 == 0 {
        return;
    }
    m.packet[m.used] = byte;
    m.used += 1;
    if m.used == 3 {
        m.used = 0;
        let [flags, dx, dy] = m.packet;
        m.buttons = flags & 7;
        if flags & 0xc0 == 0 {
            let dx = i16::from(dx) - if flags & 0x10 != 0 { 256 } else { 0 };
            let dy = i16::from(dy) - if flags & 0x20 != 0 { 256 } else { 0 };
            m.x = (m.x + dx).clamp(0, 639);
            m.y = (m.y - dy).clamp(0, 479);
        }
    }
}

pub fn pointer() -> u32 {
    for _ in 0..48 {
        let status = unsafe { inb(0x64) };
        if status == 0xff || status & 0x21 != 0x21 {
            break;
        }
        accept(unsafe { inb(0x60) });
    }
    let m = unsafe { &*core::ptr::addr_of!(MOUSE) };
    m.x as u32 | ((m.y as u32) << 10) | (u32::from(m.buttons) << 19)
}
