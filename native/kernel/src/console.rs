//! Text rules for output that applications send to the serial console.

/// Replace anything a terminal could interpret as a control sequence. The
/// range from 0x80 includes C1 controls such as CSI.
pub fn printable(byte: u8) -> u8 {
    match byte {
        b'\n' | b'\t' | b' '..=b'~' => byte,
        _ => b'?',
    }
}

#[cfg(test)]
mod tests {
    use super::printable;

    #[test]
    fn only_text_reaches_the_terminal() {
        for byte in 0..=255u8 {
            let out = printable(byte);
            assert!(matches!(out, b'\n' | b'\t' | b' '..=b'~'));
            assert!(out == byte || matches!(byte, 0..=31 | 127..=255));
        }
        for control in [0x1b, b'\r', 8, 7, 0x7f, 0x9b, 0x90] {
            assert_eq!(printable(control), b'?');
        }
    }
}
