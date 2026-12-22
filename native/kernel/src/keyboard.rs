//! Translation of PS/2 set-1 scan codes into the native desktop key ABI.
use crate::abi;

#[derive(Default)]
pub struct Keyboard {
    shift: u8,
    control: bool,
    extended: bool,
}

impl Keyboard {
    pub const fn new() -> Self {
        Self {
            shift: 0,
            control: false,
            extended: false,
        }
    }

    pub fn accept(&mut self, scan: u8) -> Option<u8> {
        if scan == 0xe0 {
            self.extended = true;
            return None;
        }
        let extended = core::mem::replace(&mut self.extended, false);
        match (extended, scan) {
            (_, 0x1d) => {
                self.control = true;
                return None;
            }
            (_, 0x9d) => {
                self.control = false;
                return None;
            }
            (false, 0x2a) => {
                self.shift |= 1;
                return None;
            }
            (false, 0x36) => {
                self.shift |= 2;
                return None;
            }
            (false, 0xaa) => {
                self.shift &= !1;
                return None;
            }
            (false, 0xb6) => {
                self.shift &= !2;
                return None;
            }
            _ => {}
        }
        if scan & 0x80 != 0 {
            return None;
        }
        if extended {
            return match scan {
                0x48 => Some(abi::KEY_UP),
                0x50 => Some(abi::KEY_DOWN),
                0x4b => Some(abi::KEY_LEFT),
                0x4d => Some(abi::KEY_RIGHT),
                0x1c => Some(b'\n'),
                _ => None,
            };
        }
        match scan {
            0x01 => Some(27),
            0x0e => Some(8),
            0x0f => Some(b'\t'),
            0x1c => Some(b'\n'),
            0x3b..=0x41 => Some(abi::KEY_F1 + scan - 0x3b),
            _ => {
                const NORMAL: &[u8] =
                    b"1234567890-=\0\0qwertyuiop[]\0\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
                const SHIFT: &[u8] =
                    b"!@#$%^&*()_+\0\0QWERTYUIOP{}\0\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
                let byte = *(if self.shift != 0 { SHIFT } else { NORMAL })
                    .get(usize::from(scan.checked_sub(2)?))?;
                if byte == 0 {
                    None
                } else if self.control && byte.is_ascii_alphabetic() {
                    Some(byte.to_ascii_lowercase() - b'a' + 1)
                } else {
                    Some(byte)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_and_extended_keys() {
        let mut k = Keyboard::new();
        assert_eq!(k.accept(0x2a), None);
        assert_eq!(k.accept(0x1e), Some(b'A'));
        assert_eq!(k.accept(0xaa), None);
        assert_eq!(k.accept(0x1d), None);
        assert_eq!(k.accept(0x1f), Some(19));
        assert_eq!(k.accept(0x9d), None);
        assert_eq!(k.accept(0xe0), None);
        assert_eq!(k.accept(0x48), Some(abi::KEY_UP));
        assert_eq!(k.accept(0xe0), None);
        assert_eq!(k.accept(0xc8), None);
        assert_eq!(k.accept(0x41), Some(abi::KEY_F1 + 6));
    }
}
