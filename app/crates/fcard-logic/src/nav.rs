//! Back/forward navigation history.

const CAP: usize = 100;

/// Linear history with a cursor; pushing drops forward entries.
#[derive(Debug, Clone)]
pub struct History<T> {
    items: Vec<T>,
    cur: usize,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            cur: 0,
        }
    }
}

impl<T: Clone + PartialEq> History<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// No-op if equal to the current entry.
    pub fn push(&mut self, item: T) {
        if self.items.get(self.cur) == Some(&item) {
            return;
        }
        if !self.items.is_empty() {
            self.items.truncate(self.cur + 1);
        }
        self.items.push(item);
        if self.items.len() > CAP {
            self.items.remove(0);
        }
        self.cur = self.items.len() - 1;
    }

    pub fn back(&mut self) -> Option<T> {
        self.cur = self.cur.checked_sub(1)?;
        self.items.get(self.cur).cloned()
    }

    pub fn forward(&mut self) -> Option<T> {
        let item = self.items.get(self.cur + 1)?.clone();
        self.cur += 1;
        Some(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_forward_and_truncate() {
        let mut h = History::new();
        assert_eq!(h.back(), None);
        h.push(1);
        h.push(1);
        h.push(2);
        h.push(3);
        assert_eq!(h.back(), Some(2));
        assert_eq!(h.back(), Some(1));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some(2));
        h.push(9);
        assert_eq!(h.forward(), None);
        assert_eq!(h.back(), Some(2));
    }

    #[test]
    fn cap_100_drops_oldest() {
        let mut h = History::new();
        for i in 0..150 {
            h.push(i);
        }
        let mut n = 0;
        let mut last = None;
        while let Some(x) = h.back() {
            n += 1;
            last = Some(x);
        }
        assert_eq!(n, 99);
        assert_eq!(last, Some(50));
    }
}
