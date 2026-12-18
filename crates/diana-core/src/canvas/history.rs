//! Bounded undo/redo stack with exact saved-revision dirty tracking for [`CanvasDoc`].

use super::CanvasDoc;

/// Default maximum number of undo snapshots retained in memory.
pub const DEFAULT_MAX_ENTRIES: usize = 100;

#[derive(Clone, Debug)]
struct HistoryEntry {
    doc: CanvasDoc,
    revision: u64,
}

/// Undo/redo stack for [`CanvasDoc`].
///
/// Typical usage:
/// 1. Before mutating `doc`, call `history.push(doc.clone())`.
/// 2. Mutate `doc`.
/// 3. Undo via `history.undo(&mut doc)` and redo via `history.redo(&mut doc)`.
/// 4. Call `history.mark_saved()` after persisting `doc` to disk; undoing back to that exact
///    revision clears `is_dirty()`.
#[derive(Clone, Debug)]
pub struct CanvasHistory {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    max_entries: usize,
    current_rev: u64,
    saved_rev: Option<u64>,
    next_rev: u64,
}

impl Default for CanvasHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasHistory {
    pub fn new() -> Self {
        Self::with_max_entries(DEFAULT_MAX_ENTRIES)
    }

    pub fn with_max_entries(max_entries: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_entries: max_entries.max(1),
            current_rev: 0,
            saved_rev: Some(0),
            next_rev: 1,
        }
    }

    /// Monotonic revision identifier of the current document state (changes on every push/undo/redo).
    pub fn revision(&self) -> u64 {
        self.current_rev
    }

    /// Records the state `snapshot` (captured just before an edit) and clears the redo branch.
    pub fn push(&mut self, snapshot: CanvasDoc) {
        self.redo_stack.clear();
        if self.undo_stack.len() >= self.max_entries {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(HistoryEntry {
            doc: snapshot,
            revision: self.current_rev,
        });
        self.current_rev = self.next_rev;
        self.next_rev = self.next_rev.saturating_add(1);
    }

    /// Reverts `doc` to the previous snapshot. Returns `true` if an undo step was applied.
    pub fn undo(&mut self, doc: &mut CanvasDoc) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let current_snapshot = std::mem::replace(doc, prev.doc);
        self.redo_stack.push(HistoryEntry {
            doc: current_snapshot,
            revision: self.current_rev,
        });
        self.current_rev = prev.revision;
        true
    }

    /// Re-applies the most recently undone snapshot. Returns `true` if a redo step was applied.
    pub fn redo(&mut self, doc: &mut CanvasDoc) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current_snapshot = std::mem::replace(doc, next.doc);
        self.undo_stack.push(HistoryEntry {
            doc: current_snapshot,
            revision: self.current_rev,
        });
        self.current_rev = next.revision;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Returns `true` when the current document revision differs from the last saved revision.
    pub fn is_dirty(&self) -> bool {
        self.saved_rev != Some(self.current_rev)
    }

    /// Marks the current document revision as saved on disk.
    pub fn mark_saved(&mut self) {
        self.saved_rev = Some(self.current_rev);
    }

    /// Forces the history into a dirty state until [`Self::mark_saved`] is called.
    pub fn mark_dirty(&mut self) {
        self.saved_rev = None;
    }

    /// Clears all undo/redo history and resets the saved state to clean.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.current_rev = 0;
        self.saved_rev = Some(0);
        self.next_rev = 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{CornerRadius, ElementKind, ElementStyle, Vec2};

    fn add_rect(doc: &mut CanvasDoc, x: f32) {
        doc.push(
            ElementKind::Rect {
                origin: Vec2::new(x, 0.0),
                size: Vec2::new(20.0, 20.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
    }

    #[test]
    fn undo_redo_and_dirty_tracking_handle_branch_truncation() {
        let mut doc = CanvasDoc::default();
        let mut history = CanvasHistory::new();
        assert!(!history.is_dirty());
        assert!(!history.can_undo());
        assert!(!history.can_redo());

        // Edit 1
        history.push(doc.clone());
        add_rect(&mut doc, 10.0);
        assert!(history.is_dirty());
        assert!(history.can_undo());
        assert_eq!(doc.elements.len(), 1);

        // Undo back to initial saved state clears dirty flag
        assert!(history.undo(&mut doc));
        assert!(!history.is_dirty());
        assert!(history.can_redo());
        assert_eq!(doc.elements.len(), 0);

        // Redo restores edit 1 and dirty flag
        assert!(history.redo(&mut doc));
        assert!(history.is_dirty());
        assert_eq!(doc.elements.len(), 1);

        // Mark saved at edit 1
        history.mark_saved();
        assert!(!history.is_dirty());

        // Undo past saved point -> dirty
        assert!(history.undo(&mut doc));
        assert!(history.is_dirty());

        // New branch clears redo stack (saved state is now unreachable)
        history.push(doc.clone());
        add_rect(&mut doc, 99.0);
        assert!(!history.can_redo());
        assert!(history.is_dirty());
        assert!(history.undo(&mut doc));
        assert!(history.is_dirty());
    }

    #[test]
    fn history_respects_capacity_limit() {
        let mut doc = CanvasDoc::default();
        let mut history = CanvasHistory::with_max_entries(3);
        for i in 0..5 {
            history.push(doc.clone());
            add_rect(&mut doc, i as f32 * 10.0);
        }
        assert_eq!(history.undo_len(), 3);
        let mut undone = 0;
        while history.undo(&mut doc) {
            undone += 1;
        }
        assert_eq!(undone, 3);
        assert_eq!(doc.elements.len(), 2);
        // Saved state was evicted so still dirty
        assert!(history.is_dirty());
    }
}
