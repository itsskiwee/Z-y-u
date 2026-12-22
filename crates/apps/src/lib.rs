#![no_std]

pub mod file_store;
pub mod places;
pub mod archive;
pub mod environment;
pub mod fat32;
pub mod calendar;
pub mod text;
pub mod settings_data;
pub mod hardware;

/// Fixed-point arithmetic with three decimal places and checked results.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calculator {
    value: i32,
    left: i32,
    operation: u8,
    fraction: i8,
    fresh: bool,
    failed: bool,
}

impl Calculator {
    pub const fn new() -> Self {
        Self {
            value: 0,
            left: 0,
            operation: 0,
            fraction: -1,
            fresh: true,
            failed: false,
        }
    }
    pub fn value(&self) -> Option<i32> {
        (!self.failed).then_some(self.value)
    }
    pub fn input(&mut self, key: u8) {
        if key == b'C' || key == b'c' || key == 27 {
            *self = Self::new();
            return;
        }
        if self.failed && !self.fresh {
            return;
        }
        if key.is_ascii_digit() || key == b'.' {
            if self.fresh || self.failed {
                if self.failed {
                    *self = Self::new();
                }
                self.value = 0;
                self.fraction = -1;
                self.fresh = false;
                self.failed = false;
            }
            if key == b'.' {
                if self.fraction < 0 {
                    self.fraction = 0;
                }
            } else {
                let digit = i64::from(key - b'0');
                let v = i64::from(self.value);
                let next = if self.fraction < 0 {
                    v * 10 + digit * 1000
                } else if self.fraction < 3 {
                    self.fraction += 1;
                    v + digit * [1000, 100, 10, 1][self.fraction as usize]
                } else {
                    return;
                };
                if let Ok(next) = i32::try_from(next) {
                    self.value = next;
                } else {
                    self.failed = true;
                }
            }
            return;
        }
        if !matches!(key, b'+' | b'-' | b'*' | b'/' | b'=' | b'\n') || self.failed {
            return;
        }
        let equals = key == b'=' || key == b'\n';
        if self.operation != 0 && !self.fresh {
            let a = i64::from(self.left);
            let b = i64::from(self.value);
            let result = match self.operation {
                b'+' => a.checked_add(b),
                b'-' => a.checked_sub(b),
                b'*' => a.checked_mul(b).map(|v| v / 1000),
                b'/' => a.checked_mul(1000).and_then(|v| v.checked_div(b)),
                _ => None,
            }
            .and_then(|v| i32::try_from(v).ok());
            if let Some(v) = result {
                self.value = v;
            } else {
                self.failed = true;
                self.fresh = true;
                return;
            }
        }
        self.left = self.value;
        self.operation = if equals { 0 } else { key };
        self.fresh = true;
        self.fraction = -1;
    }

    pub fn format<'a>(&self, out: &'a mut [u8; 20]) -> &'a [u8] {
        if self.failed {
            out[..5].copy_from_slice(b"Error");
            return &out[..5];
        }
        let negative = self.value < 0;
        let n = i64::from(self.value).unsigned_abs();
        let mut whole = n / 1000;
        let mut rev = [0u8; 12];
        let mut count = 0;
        loop {
            rev[count] = b'0' + (whole % 10) as u8;
            count += 1;
            whole /= 10;
            if whole == 0 {
                break;
            }
        }
        let mut pos = 0;
        if negative {
            out[pos] = b'-';
            pos += 1;
        }
        for i in (0..count).rev() {
            out[pos] = rev[i];
            pos += 1;
        }
        let frac = n % 1000;
        if frac != 0 {
            out[pos] = b'.';
            pos += 1;
            for divisor in [100, 10, 1] {
                out[pos] = b'0' + ((frac / divisor) % 10) as u8;
                pos += 1;
            }
            while out[pos - 1] == b'0' {
                pos -= 1;
            }
        }
        &out[..pos]
    }
}

impl Default for Calculator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn calculate(input: &[u8]) -> ([u8; 20], usize) {
        let mut c = Calculator::new();
        for &key in input {
            c.input(key);
        }
        let mut out = [0; 20];
        let n = c.format(&mut out).len();
        (out, n)
    }
    fn check(input: &[u8], expected: &[u8]) {
        let (out, n) = calculate(input);
        assert_eq!(&out[..n], expected);
    }
    #[test]
    fn arithmetic() {
        check(b"12+34=", b"46");
        check(b"7-12=", b"-5");
        check(b"1.25*2=", b"2.5");
        check(b"1/8=", b"0.125");
        check(b"1/0=", b"Error");
        check(b"999999999999", b"Error");
        check(b"2+3*4=", b"20");
        check(b"1/0=7", b"7");
    }
}
