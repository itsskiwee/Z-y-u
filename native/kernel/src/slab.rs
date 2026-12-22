//! Bounded size-class allocator metadata. Pages are supplied by the caller.
const PAGE: u64 = 4096;
const MIN: usize = 16;
const MAX: usize = 2048;

#[derive(Clone, Copy)]
struct Page {
    base: u64,
    size: usize,
    used: usize,
    bits: [u64; 4],
}
const EMPTY: Page = Page {
    base: 0,
    size: 0,
    used: 0,
    bits: [0; 4],
};

pub struct Slab<const N: usize> {
    pages: [Page; N],
}

impl<const N: usize> Slab<N> {
    pub const fn new() -> Self {
        Self { pages: [EMPTY; N] }
    }

    /// Reserve an aligned object. The page callback must return a fresh,
    /// page-aligned, nonzero address.
    pub fn allocate(
        &mut self,
        size: usize,
        align: usize,
        mut page: impl FnMut() -> Option<u64>,
    ) -> Option<u64> {
        if !align.is_power_of_two() {
            return None;
        }
        let class = size.max(align).max(MIN).checked_next_power_of_two()?;
        if class > MAX {
            return None;
        }
        let index = self
            .pages
            .iter()
            .position(|p| p.size == class && p.used < PAGE as usize / class)
            .or_else(|| {
                let i = self.pages.iter().position(|p| p.size == 0)?;
                let base = page()?;
                if base == 0 || base % PAGE != 0 {
                    return None;
                }
                self.pages[i] = Page {
                    base,
                    size: class,
                    used: 0,
                    bits: [0; 4],
                };
                Some(i)
            })?;
        let p = &mut self.pages[index];
        let slots = PAGE as usize / class;
        let slot = (0..slots).find(|&i| p.bits[i / 64] & (1 << (i % 64)) == 0)?;
        p.bits[slot / 64] |= 1 << (slot % 64);
        p.used += 1;
        Some(p.base + (slot * class) as u64)
    }

    /// Free exactly one live object. Empty pages are returned to the caller.
    pub fn release(&mut self, address: u64, mut page: impl FnMut(u64) -> bool) -> bool {
        let Some(p) = self
            .pages
            .iter_mut()
            .find(|p| p.size != 0 && address >= p.base && address - p.base < PAGE)
        else {
            return false;
        };
        let offset = (address - p.base) as usize;
        if offset % p.size != 0 {
            return false;
        }
        let slot = offset / p.size;
        let bit = 1 << (slot % 64);
        if p.bits[slot / 64] & bit == 0 {
            return false;
        }
        p.bits[slot / 64] &= !bit;
        p.used -= 1;
        if p.used == 0 && page(p.base) {
            *p = EMPTY;
        }
        true
    }
}

impl<const N: usize> Default for Slab<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_classes_alignment_exhaustion_and_reuse() {
        let mut slab = Slab::<2>::new();
        let mut next = 0x100000;
        let mut page = || {
            let p = next;
            next += PAGE;
            Some(p)
        };
        let a = slab.allocate(17, 64, &mut page).unwrap();
        let b = slab.allocate(32, 32, &mut page).unwrap();
        let c = slab.allocate(64, 16, &mut page).unwrap();
        assert_eq!((a % 64, b % 32, c), (0, 0, a + 64));
        assert!(slab.allocate(2048, 8, &mut page).is_none());
        assert!(!slab.release(a + 1, |_| true));
        assert!(slab.release(a, |_| true));
        assert!(!slab.release(a, |_| true));
        assert!(slab.release(c, |p| p == a));
        assert!(slab.allocate(2048, 8, &mut page).is_some());
        assert!(slab.release(b, |_| true));
        assert!(slab.allocate(0, 3, &mut page).is_none());
        assert!(slab.allocate(4096, 1, &mut page).is_none());
    }
}
