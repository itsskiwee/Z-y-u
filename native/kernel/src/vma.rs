//! Bounded virtual-region bookkeeping. Pages are committed separately on fault.
use crate::abi::{MAP_EXECUTE, MAP_READ, MAP_WRITE, REGION_END, REGION_START};

pub const MAX_REGIONS: usize = 64;
const PAGE: u64 = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Region {
    pub start: u64,
    pub pages: u64,
    pub flags: u64,
}
impl Region {
    fn end(self) -> u64 {
        self.start + self.pages * PAGE
    }
    fn contains(self, start: u64, end: u64) -> bool {
        self.pages != 0 && self.start <= start && end <= self.end()
    }
}

#[derive(Clone, Copy)]
pub struct Regions([Region; MAX_REGIONS], u64);
impl Regions {
    pub const fn new() -> Self {
        Self(
            [Region {
                start: 0,
                pages: 0,
                flags: 0,
            }; MAX_REGIONS], REGION_START,
        )
    }
    /// Choose an initial allocation hint within the first 256 MiB.
    pub fn randomized(pages: u64) -> Self {
        let mut regions = Self::new();
        regions.1 = REGION_START + (pages % 65_536) * PAGE;
        regions
    }
    fn valid_flags(flags: u64) -> bool {
        flags & MAP_READ != 0
            && flags & !(MAP_READ | MAP_WRITE | MAP_EXECUTE) == 0
            && flags & (MAP_WRITE | MAP_EXECUTE) != MAP_WRITE | MAP_EXECUTE
    }
    fn end(start: u64, pages: u64) -> Option<u64> {
        let end = start.checked_add(pages.checked_mul(PAGE)?)?;
        (pages != 0 && start % PAGE == 0 && start >= REGION_START && end <= REGION_END)
            .then_some(end)
    }
    /// Reserve an exact address, or the first available range when hint is zero.
    pub fn reserve(&mut self, hint: u64, pages: u64, flags: u64) -> Option<u64> {
        if !Self::valid_flags(flags) {
            return None;
        }
        let slot = self.0.iter().position(|r| r.pages == 0)?;
        let mut start = if hint == 0 { self.1 } else { hint };
        let mut wrapped = false;
        for _ in 0..=2 * MAX_REGIONS {
            let Some(end) = Self::end(start, pages) else {
                if hint == 0 && !wrapped && self.1 != REGION_START {
                    start = REGION_START;
                    wrapped = true;
                    continue;
                }
                return None;
            };
            if wrapped && end > self.1 { return None; }
            let conflict = self
                .0
                .iter()
                .find(|r| r.pages != 0 && r.start < end && start < r.end());
            if let Some(r) = conflict {
                if hint != 0 {
                    return None;
                }
                start = r.end();
            } else {
                self.0[slot] = Region {
                    start,
                    pages,
                    flags,
                };
                return Some(start);
            }
        }
        None
    }
    pub fn lookup(&self, address: u64) -> Option<Region> {
        self.0
            .iter()
            .copied()
            .find(|r| r.pages != 0 && r.start <= address && address < r.end())
    }
    /// Remove or change a subrange of one reservation. Changes are transactional
    /// when splitting would exceed the region table capacity.
    pub fn change(&mut self, start: u64, pages: u64, flags: Option<u64>) -> bool {
        let Some(end) = Self::end(start, pages) else {
            return false;
        };
        if flags.is_some_and(|f| !Self::valid_flags(f)) {
            return false;
        }
        let Some(index) = self.0.iter().position(|r| r.contains(start, end)) else {
            return false;
        };
        let old = self.0[index];
        let mut parts = [Region::default(); 3];
        let mut count = 0;
        if old.start < start {
            parts[count] = Region {
                start: old.start,
                pages: (start - old.start) / PAGE,
                flags: old.flags,
            };
            count += 1;
        }
        if let Some(flags) = flags {
            parts[count] = Region {
                start,
                pages,
                flags,
            };
            count += 1;
        }
        if end < old.end() {
            parts[count] = Region {
                start: end,
                pages: (old.end() - end) / PAGE,
                flags: old.flags,
            };
            count += 1;
        }
        if count > 1 + self.0.iter().filter(|r| r.pages == 0).count() {
            return false;
        }
        self.0[index] = if count == 0 {
            Region::default()
        } else {
            parts[0]
        };
        for part in &parts[1..count.max(1)] {
            let slot = self.0.iter_mut().find(|r| r.pages == 0).unwrap();
            *slot = *part;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserve_split_protect_and_reuse() {
        let mut regions = Regions::new();
        let base = regions.reserve(0, 8, MAP_READ | MAP_WRITE).unwrap();
        assert_eq!(base, REGION_START);
        assert!(regions.reserve(base, 1, MAP_READ).is_none());
        assert!(regions.change(base + PAGE, 2, Some(MAP_READ)));
        assert_eq!(regions.lookup(base + PAGE).unwrap().flags, MAP_READ);
        assert!(regions.change(base + 3 * PAGE, 2, None));
        assert!(regions.lookup(base + 3 * PAGE).is_none());
        assert_eq!(regions.reserve(0, 2, MAP_READ), Some(base + 3 * PAGE));
        assert!(!regions.change(base, 2, None)); // spans two reservations
    }
    #[test]
    fn rejects_overflow_alignment_and_writable_code() {
        let mut regions = Regions::new();
        assert!(regions.reserve(0, u64::MAX, MAP_READ).is_none());
        assert!(regions.reserve(REGION_START + 1, 1, MAP_READ).is_none());
        assert!(
            regions
                .reserve(0, 1, MAP_READ | MAP_WRITE | MAP_EXECUTE)
                .is_none()
        );
        assert!(regions.reserve(REGION_END, 1, MAP_READ).is_none());
        assert!(!regions.change(REGION_START, 1, None));
    }
    #[test]
    fn full_table_splits_fail_without_mutation() {
        let mut regions = Regions::new();
        let start = regions.reserve(0, 3, MAP_READ).unwrap();
        for _ in 1..MAX_REGIONS {
            assert!(regions.reserve(0, 1, MAP_READ).is_some());
        }
        assert!(!regions.change(start + PAGE, 1, None));
        assert_eq!(regions.lookup(start + PAGE).unwrap().pages, 3);
    }
}
