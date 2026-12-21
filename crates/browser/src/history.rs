//! Bounded navigation history. Failed loads leave the current entry unchanged.
extern crate alloc;
use alloc::{string::String, vec::Vec};

const LIMIT: usize = 16;

pub struct History {
    entries: Vec<String>,
    position: Option<usize>,
}

impl History {
    pub fn new() -> Self { Self { entries: Vec::new(), position: None } }

    pub fn record(&mut self, address: String) {
        if self.position.is_some_and(|i| self.entries[i] == address) { return; }
        self.entries.truncate(self.position.map_or(0, |i| i + 1));
        if self.entries.len() == LIMIT { self.entries.remove(0); }
        self.entries.push(address);
        self.position = Some(self.entries.len() - 1);
    }

    pub fn target(&self, forward: bool) -> Option<(usize, &str)> {
        let i = self.position?;
        let next = if forward { i.checked_add(1)? } else { i.checked_sub(1)? };
        Some((next, self.entries.get(next)?.as_str()))
    }

    pub fn current(&self) -> Option<(usize, &str)> {
        let i = self.position?;
        Some((i, self.entries[i].as_str()))
    }

    pub fn select(&mut self, index: usize, address: String) {
        if let Some(entry) = self.entries.get_mut(index) {
            *entry = address;
            self.position = Some(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn bounds_history_and_discards_forward_entries() {
        let mut history = History::new();
        for i in 0..20 { history.record(format!("https://example.com/{i}")); }
        assert_eq!(history.entries.len(), LIMIT);
        let (index, _) = history.target(false).unwrap();
        history.select(index, "https://example.com/18".into());
        assert!(history.target(true).is_some());
        history.record("https://example.com/new".into());
        assert!(history.target(true).is_none());
        history.record("https://example.com/new".into());
        assert_eq!(history.current().unwrap().1, "https://example.com/new");
        assert_eq!(history.entries.len(), LIMIT);
    }
}
