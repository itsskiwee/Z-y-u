//! Physical frame accounting for the early, single-CPU kernel.
const PAGE: u64 = 4096;

pub struct Frames<const WORDS: usize> {
    usable: [u64; WORDS],
    allocated: [u64; WORDS],
    free: usize,
    peak: usize,
    live: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    pub free: usize,
    pub allocated: usize,
    pub peak_allocated: usize,
    pub largest_free_run: usize,
}

impl<const N: usize> Frames<N> {
    pub fn free_pages(&self) -> usize {
        self.free
    }
    pub const fn new() -> Self {
        Self {
            usable: [0; N],
            allocated: [0; N],
            free: 0,
            peak: 0,
            live: 0,
        }
    }

    /// Add complete frames from a firmware conventional-memory range.
    /// Duplicate or overlapping ranges never count a frame twice.
    pub fn add_region(&mut self, start: u64, bytes: u64) {
        let first = start.div_ceil(PAGE).max(256); // keep the first MiB reserved
        let end = start.saturating_add(bytes) / PAGE;
        for frame in first..end.min((N as u64) * 64) {
            let (word, bit) = (frame as usize / 64, 1u64 << (frame % 64));
            if self.usable[word] & bit == 0 {
                self.usable[word] |= bit;
                self.free += 1;
            }
        }
    }

    /// Allocate contiguous frames with a power-of-two alignment in pages.
    pub fn allocate(&mut self, pages: usize, alignment: usize) -> Option<u64> {
        if pages == 0 || pages > self.free || !alignment.is_power_of_two() {
            return None;
        }
        let limit = N.checked_mul(64)?;
        let mut first = 256usize;
        while first.checked_add(pages)? <= limit {
            first = first.checked_add(alignment - 1)? & !(alignment - 1);
            if first.checked_add(pages)? > limit {
                return None;
            }
            let mut count = 0;
            while count < pages && self.available(first + count) {
                count += 1;
            }
            if count == pages {
                for frame in first..first + pages {
                    self.allocated[frame / 64] |= 1 << (frame % 64);
                }
                self.free -= pages;
                self.live += pages;
                self.peak = self.peak.max(self.live);
                return Some((first as u64) * PAGE);
            }
            first = first.checked_add(count + 1)?;
        }
        None
    }

    fn available(&self, frame: usize) -> bool {
        let bit = 1 << (frame % 64);
        self.usable[frame / 64] & bit != 0 && self.allocated[frame / 64] & bit == 0
    }

    /// Free only a range currently owned by this allocator. Invalid requests
    /// leave the entire allocation map unchanged.
    pub fn release(&mut self, address: u64, pages: usize) -> bool {
        if address % PAGE != 0 || pages == 0 {
            return false;
        }
        let Ok(first) = usize::try_from(address / PAGE) else {
            return false;
        };
        let Some(end) = first.checked_add(pages) else {
            return false;
        };
        if end > N * 64
            || (first..end).any(|i| {
                let bit = 1 << (i % 64);
                self.usable[i / 64] & bit == 0 || self.allocated[i / 64] & bit == 0
            })
        {
            return false;
        }
        for i in first..end {
            self.allocated[i / 64] &= !(1 << (i % 64));
        }
        self.free += pages;
        self.live -= pages;
        true
    }

    pub fn stats(&self) -> Stats {
        let (mut run, mut largest) = (0, 0);
        for i in 0..N * 64 {
            if self.available(i) {
                run += 1;
                largest = largest.max(run);
            } else {
                run = 0;
            }
        }
        Stats {
            free: self.free,
            allocated: self.live,
            peak_allocated: self.peak,
            largest_free_run: largest,
        }
    }
}

impl<const N: usize> Default for Frames<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_alignment_and_reclamation() {
        let mut frames = Frames::<8>::new();
        frames.add_region(0x100000, 64 * PAGE);
        frames.add_region(0x100000 + PAGE / 2, 64 * PAGE);
        assert_eq!(frames.stats().free, 64);
        let a = frames.allocate(3, 8).unwrap();
        let b = frames.allocate(2, 8).unwrap();
        assert_eq!(a, 0x100000);
        assert_eq!(b, 0x108000);
        assert!(!frames.release(a, 4));
        assert!(!frames.release(a + 1, 3));
        assert!(frames.release(a, 3));
        assert!(!frames.release(a, 3));
        assert!(frames.release(b, 2));
        assert_eq!(frames.stats().largest_free_run, 64);
        assert_eq!(frames.stats().peak_allocated, 5);
        assert!(frames.allocate(0, 1).is_none());
        assert!(frames.allocate(1, 3).is_none());
    }

    #[test]
    fn exhaustion_fragmentation_and_invalid_releases() {
        let mut frames = Frames::<8>::new();
        frames.add_region(0x100000, 32 * PAGE);
        let mut pages = [0; 32];
        for page in &mut pages {
            *page = frames.allocate(1, 1).unwrap();
        }
        assert!(frames.allocate(1, 1).is_none());
        for &page in pages.iter().step_by(2) {
            assert!(frames.release(page, 1));
        }
        let fragmented = frames.stats();
        assert_eq!((fragmented.free, fragmented.largest_free_run), (16, 1));
        assert!(frames.allocate(2, 1).is_none());
        assert!(!frames.release(u64::MAX - PAGE + 1, usize::MAX));
        assert_eq!(frames.stats(), fragmented);
        for &page in pages.iter().skip(1).step_by(2) {
            assert!(frames.release(page, 1));
        }
        assert_eq!(frames.allocate(32, 1), Some(pages[0]));
        assert!(frames.release(pages[0], 32));
    }
}
