//! Save state of the open note and the decisions around saving, kept free of gpui so they can
//! be tested directly.

use std::time::Duration;

/// Wait after the last edit before saving by itself.
pub const AUTOSAVE_DELAY: Duration = Duration::from_millis(1000);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveState {
    /// What is on disk matches the editor.
    Saved,
    /// Edited; a save is scheduled.
    Dirty,
    /// A write is in flight.
    Saving,
    /// The last write failed (message); the next edit or save retries.
    Failed(String),
    /// The file changed on disk and the editor has unsaved edits: saving is paused until the
    /// user chooses.
    Conflict,
}

impl SaveState {
    pub fn label_key(&self) -> &'static str {
        match self {
            SaveState::Saved => "saved",
            SaveState::Dirty => "unsaved",
            SaveState::Saving => "saving",
            SaveState::Failed(_) => "save_failed",
            SaveState::Conflict => "file_changed",
        }
    }

    /// The state after the text was edited.
    pub fn after_change(&self) -> SaveState {
        match self {
            SaveState::Saving => SaveState::Saving,
            SaveState::Conflict => SaveState::Conflict,
            _ => SaveState::Dirty,
        }
    }

    /// The state after a write succeeded; `still_modified` is whether the text was edited
    /// again while the write was in flight.
    pub fn after_write(still_modified: bool) -> SaveState {
        if still_modified {
            SaveState::Dirty
        } else {
            SaveState::Saved
        }
    }

    /// Whether leaving the note would lose edits that cannot be saved right now.
    pub fn blocks_switching(&self) -> bool {
        matches!(self, SaveState::Failed(_) | SaveState::Conflict)
    }
}

/// What to do when the file on disk is not what the editor was loaded from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalAction {
    Nothing,
    /// No unsaved edits: load the new contents silently.
    Reload,
    /// Unsaved edits and a changed file: ask, never overwrite.
    Conflict,
    /// The file is gone.
    Missing,
}

pub fn external_action(modified: bool, disk_changed: bool, missing: bool) -> ExternalAction {
    if missing {
        ExternalAction::Missing
    } else if !disk_changed {
        ExternalAction::Nothing
    } else if modified {
        ExternalAction::Conflict
    } else {
        ExternalAction::Reload
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_while_saving_waits_for_the_write_then_ends_dirty() {
        assert_eq!(SaveState::Saving.after_change(), SaveState::Saving);
        assert_eq!(SaveState::after_write(true), SaveState::Dirty);
        assert_eq!(SaveState::after_write(false), SaveState::Saved);
    }

    #[test]
    fn conflict_is_sticky_until_resolved() {
        assert_eq!(SaveState::Conflict.after_change(), SaveState::Conflict);
        assert_eq!(
            SaveState::Failed("x".into()).after_change(),
            SaveState::Dirty
        );
    }

    #[test]
    fn only_unsavable_states_block_switching() {
        assert!(SaveState::Conflict.blocks_switching());
        assert!(SaveState::Failed("x".into()).blocks_switching());
        assert!(!SaveState::Dirty.blocks_switching());
        assert!(!SaveState::Saving.blocks_switching());
        assert!(!SaveState::Saved.blocks_switching());
    }

    #[test]
    fn external_action_covers_the_four_cases() {
        use ExternalAction::*;
        assert_eq!(external_action(false, false, false), Nothing);
        assert_eq!(external_action(true, false, false), Nothing);
        assert_eq!(external_action(false, true, false), Reload);
        assert_eq!(external_action(true, true, false), Conflict);
        assert_eq!(external_action(true, false, true), Missing);
        assert_eq!(external_action(false, false, true), Missing);
    }
}
