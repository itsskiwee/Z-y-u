//! Bounded, persistent file history and directory bookmarks.
use crate::file_store::Name;

const RECENT: usize = 6;
const BOOKMARKS: usize = 4;
pub const BYTES: usize = 1 + (RECENT + BOOKMARKS) * 33;

#[derive(Clone, Copy)]
pub struct Places {
    pub recent: [Name; RECENT],
    pub bookmarks: [Name; BOOKMARKS],
}

impl Places {
    pub const fn new() -> Self {
        Self { recent: [Name::EMPTY; RECENT], bookmarks: [Name::EMPTY; BOOKMARKS] }
    }

    pub fn encode(self) -> [u8; BYTES] {
        let mut bytes = [0; BYTES];
        bytes[0] = 1;
        for (name, row) in self.recent.iter().chain(self.bookmarks.iter()).zip(bytes[1..].chunks_exact_mut(33)) {
            row[0] = name.bytes().len() as u8;
            row[1..1 + name.bytes().len()].copy_from_slice(name.bytes());
        }
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != BYTES || bytes[0] != 1 { return None; }
        let mut result = Self::new();
        for (name, row) in result.recent.iter_mut().chain(result.bookmarks.iter_mut()).zip(bytes[1..].chunks_exact(33)) {
            let n = usize::from(row[0]);
            if n > 32 || row[1+n..].iter().any(|&b| b != 0) { return None; }
            if n != 0 { *name = Name::from_path(&row[1..1+n]).filter(|n| !n.reserved())?; }
        }
        Some(result)
    }

    pub fn accessed(&mut self, name: Name) -> bool {
        if name.empty() || name.reserved() || self.recent[0] == name { return false; }
        let index = self.recent.iter().position(|n| *n == name).unwrap_or(RECENT - 1);
        self.recent.copy_within(0..index, 1);
        self.recent[0] = name;
        true
    }

    pub fn bookmark(&mut self, name: Name) -> Result<(), &'static [u8]> {
        if name.empty() || name.reserved() { return Err(b"Choose a subfolder first"); }
        if self.bookmarks.contains(&name) { return Err(b"Folder already bookmarked"); }
        let Some(slot) = self.bookmarks.iter_mut().find(|n| n.empty()) else { return Err(b"Bookmarks are full"); };
        *slot = name;
        Ok(())
    }

    pub fn remove(&mut self, bookmark: bool, index: usize) {
        let list: &mut [Name] = if bookmark { &mut self.bookmarks } else { &mut self.recent };
        if index < list.len() {
            list.copy_within(index+1.., index);
            let last = list.len() - 1;
            list[last] = Name::EMPTY;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_and_bookmarks_roundtrip() {
        let mut places = Places::new();
        let a = Name::from_path(b"work/a").unwrap();
        let b = Name::from_path(b"work/b").unwrap();
        assert!(places.accessed(a));
        assert!(places.accessed(b));
        assert!(places.accessed(a));
        assert!(!places.accessed(a));
        assert_eq!(places.recent[..2], [a, b]);
        places.bookmark(Name::new(b"work").unwrap()).unwrap();
        assert!(places.bookmark(Name::new(b"work").unwrap()).is_err());
        let decoded = Places::decode(&places.encode()).unwrap();
        assert_eq!(decoded.recent, places.recent);
        assert_eq!(decoded.bookmarks, places.bookmarks);
        places.remove(false, 0);
        assert_eq!(places.recent[0], b);
        let mut corrupt = places.encode(); corrupt[1] = 33;
        assert!(Places::decode(&corrupt).is_none());
    }
}
