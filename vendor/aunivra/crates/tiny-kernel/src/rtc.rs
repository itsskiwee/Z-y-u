//! Read the PC real-time clock without assuming BCD or 24-hour mode.
use crate::{inb, outb};

fn register(index: u8) -> u8 {
    unsafe {
        outb(0x70, index | 0x80);
        inb(0x71)
    }
}

pub fn time() -> u32 {
    let mut value = 0;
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
        let decode = |n: u8| if mode & 4 != 0 { n } else { (n >> 4) * 10 + (n & 15) };
        let mut h = decode(hour & 0x7f);
        if mode & 2 == 0 {
            h = h % 12 + if hour & 0x80 != 0 { 12 } else { 0 };
        }
        let m = decode(minute);
        let s = decode(second);
        if h < 24 && m < 60 && s < 60 {
            value = (u32::from(h) << 16) | (u32::from(m) << 8) | u32::from(s);
            break;
        }
    }
    unsafe { outb(0x70, 0x0d) }; // Re-enable NMI.
    value
}

/// Seconds since 1970. The firmware clock is expected to be set to UTC.
pub fn epoch() -> Option<u32> {
    let mut result = None;
    for _ in 0..128 {
        if register(0x0a) & 0x80 != 0 { continue; }
        let s = register(0); let m = register(2); let h = register(4);
        let day = register(7); let month = register(8); let year = register(9);
        let mode = register(0x0b);
        if s != register(0) { continue; }
        let decode = |n: u8| if mode & 4 != 0 { n } else { (n >> 4)*10+(n & 15) };
        let hour = if mode & 2 != 0 { decode(h & 0x7f) }
            else { decode(h & 0x7f)%12 + if h & 0x80 != 0 { 12 } else { 0 } };
        let (s,m,d,mo,yr) = (decode(s),decode(m),decode(day),decode(month),2000+u32::from(decode(year)));
        if s >= 60 || m >= 60 || hour >= 24 || !(1..=12).contains(&mo) || d == 0 || yr > 2099 { continue; }
        let leap = |y: u32| y%4 == 0 && (y%100 != 0 || y%400 == 0);
        let months = [31u32,if leap(yr) {29} else {28},31,30,31,30,31,31,30,31,30,31];
        if u32::from(d) > months[mo as usize-1] { continue; }
        let mut days = 0;
        for y in 1970..yr { days += if leap(y) { 366 } else { 365 }; }
        for &n in &months[..mo as usize-1] { days += n; }
        days += u32::from(d)-1;
        result = days.checked_mul(86400)
            .and_then(|n| n.checked_add(u32::from(hour)*3600+u32::from(m)*60+u32::from(s)));
        break;
    }
    unsafe { outb(0x70, 0x0d) };
    result
}
