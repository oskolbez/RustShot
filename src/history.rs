/// Simple snapshot-based undo/redo history with a bounded depth.
///
/// Callers record the state *before* a change with [`History::record`], then use
/// [`History::undo`] / [`History::redo`] passing the current state. Each undo
/// moves the current state to the redo stack, so a subsequent edit clears it.
#[derive(Debug, Clone)]
pub struct History<T> {
    undo: Vec<T>,
    redo: Vec<T>,
    limit: usize,
}

impl<T> History<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Records a state that existed before an edit. Clears the redo stack.
    pub fn record(&mut self, before: T) {
        self.undo.push(before);
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Returns the previous state and stores `current` for a future redo.
    pub fn undo(&mut self, current: T) -> Option<T> {
        let previous = self.undo.pop()?;
        self.redo.push(current);
        Some(previous)
    }

    /// Returns the next state and stores `current` for a future undo.
    pub fn redo(&mut self, current: T) -> Option<T> {
        let next = self.redo.pop()?;
        self.undo.push(current);
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    #[cfg(test)]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    #[cfg(test)]
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_then_undo_and_redo() {
        let mut h: History<i32> = History::new(10);
        assert!(!h.can_undo());
        assert!(!h.can_redo());

        h.record(1);
        h.record(2);
        assert!(h.can_undo());
        assert_eq!(h.undo_len(), 2);

        assert_eq!(h.undo(3), Some(2));
        assert_eq!(h.undo(2), Some(1));
        assert_eq!(h.undo(1), None);
        assert!(!h.can_undo());
        assert_eq!(h.redo_len(), 2);

        assert_eq!(h.redo(1), Some(2));
        assert_eq!(h.redo(2), Some(3));
        assert_eq!(h.redo(3), None);
        assert!(!h.can_redo());
    }

    #[test]
    fn new_edit_clears_redo_stack() {
        let mut h: History<i32> = History::new(10);
        h.record(1);
        assert_eq!(h.undo(2), Some(1));
        assert!(h.can_redo());

        h.record(5);
        assert!(!h.can_redo());
        assert_eq!(h.redo(6), None);
    }

    #[test]
    fn depth_is_bounded_by_limit() {
        let mut h: History<i32> = History::new(3);
        for i in 0..10 {
            h.record(i);
        }
        assert_eq!(h.undo_len(), 3);

        // The oldest entries were dropped, the newest three remain (7, 8, 9).
        assert_eq!(h.undo(10), Some(9));
        assert_eq!(h.undo(9), Some(8));
        assert_eq!(h.undo(8), Some(7));
        assert_eq!(h.undo(7), None);
    }

    #[test]
    fn clear_drops_both_stacks() {
        let mut h: History<i32> = History::new(5);
        h.record(1);
        let _ = h.undo(2);
        h.clear();
        assert!(!h.can_undo());
        assert!(!h.can_redo());
    }
}
