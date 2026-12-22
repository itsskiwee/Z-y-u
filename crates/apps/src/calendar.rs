//! Gregorian calendar calculations for the desktop clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

pub const MONTHS: [&[u8]; 12] = [
    b"January",
    b"February",
    b"March",
    b"April",
    b"May",
    b"June",
    b"July",
    b"August",
    b"September",
    b"October",
    b"November",
    b"December",
];

pub const fn leap(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}
pub fn month_days(year: u16, month: u8) -> u8 {
    match month {
        2 => {
            if leap(year) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    }
}

impl Date {
    pub fn from_epoch(seconds: u32) -> Self {
        let mut days = seconds / 86400;
        let mut year = 1970;
        loop {
            let length = if leap(year) { 366 } else { 365 };
            if days < length {
                break;
            }
            days -= length;
            year += 1;
        }
        let mut month = 1;
        while days >= u32::from(month_days(year, month)) {
            days -= u32::from(month_days(year, month));
            month += 1;
        }
        Self {
            year,
            month,
            day: days as u8 + 1,
        }
    }

    /// Sunday is zero and Saturday is six. Invalid dates return None.
    pub fn weekday(self) -> Option<u8> {
        if self.year == 0 || self.day == 0 || self.day > month_days(self.year, self.month) {
            return None;
        }
        let y = u32::from(self.year - 1);
        let mut ordinal = 365 * y + y / 4 - y / 100 + y / 400 + u32::from(self.day);
        for month in 1..self.month {
            ordinal += u32::from(month_days(self.year, month));
        }
        Some((ordinal % 7) as u8)
    }

    pub fn shift_month(self, delta: i8) -> Self {
        let n = ((i32::from(self.year) - 1) * 12 + i32::from(self.month) - 1 + i32::from(delta))
            .clamp(0, 9999 * 12 - 1);
        let year = (n / 12 + 1) as u16;
        let month = (n % 12 + 1) as u8;
        Self {
            year,
            month,
            day: self.day.max(1).min(month_days(year, month)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gregorian_dates() {
        assert_eq!(
            Date::from_epoch(0),
            Date {
                year: 1970,
                month: 1,
                day: 1
            }
        );
        assert_eq!(
            Date::from_epoch(951782400),
            Date {
                year: 2000,
                month: 2,
                day: 29
            }
        );
        assert_eq!(
            Date {
                year: 1970,
                month: 1,
                day: 1
            }
            .weekday(),
            Some(4)
        );
        assert_eq!(
            Date {
                year: 2000,
                month: 2,
                day: 29
            }
            .weekday(),
            Some(2)
        );
        assert_eq!(
            Date {
                year: 1900,
                month: 2,
                day: 29
            }
            .weekday(),
            None
        );
        assert_eq!(
            Date {
                year: 2024,
                month: 1,
                day: 31
            }
            .shift_month(1),
            Date {
                year: 2024,
                month: 2,
                day: 29
            }
        );
        assert_eq!(
            Date {
                year: 2024,
                month: 1,
                day: 1
            }
            .shift_month(-1),
            Date {
                year: 2023,
                month: 12,
                day: 1
            }
        );
    }
}
