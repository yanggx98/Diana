use super::Editor;
use gpui::EventEmitter;

/// The acoustic category of a typing action in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeSoundKind {
    /// Regular character keystroke (including IME composition keystrokes).
    Key,
    /// Space bar, Tab, or IME candidate commit confirmation.
    Space,
    /// Enter / Return key.
    Enter,
    /// Backspace / Delete / word deletion.
    Backspace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed (not just the caret).
    Changed { callout_settings: Option<usize> },
    /// The slash menu is due, changed its query or is no longer due; read it with
    /// [`Editor::slash`].
    Slash,
    /// A key the open slash menu takes over (the editor does not act on it).
    SlashKey(SlashKey),
    /// The note-link completion trigger (`[[query` or `[label](query`) changed; read it with
    /// [`Editor::link_trigger`].
    LinkSuggest,
    /// A key the open note-link completion menu takes over.
    LinkSuggestKey(SlashKey),
    /// The quick-insert completion trigger (`{query` or `｛query`) changed; read it with
    /// [`Editor::quick_insert_trigger`].
    QuickInsert,
    /// A key the open quick-insert completion menu takes over.
    QuickInsertKey(SlashKey),
    /// A link to a note was Ctrl/Cmd-clicked; read its address with [`Editor::take_note_link`].
    NoteLink,
    /// A `#tag` was Ctrl/Cmd-clicked; read its name with [`Editor::take_tag`].
    TagClick,
    /// Images were pasted or dropped on the note; read them with [`Editor::take_images`]. The
    /// caret is where they should go.
    Images,
    /// A picture was clicked: read it with [`Editor::take_enlarged`] to show it larger.
    ImageClick,
    /// The user clicked "Edit drawing" on an editable Diana canvas SVG; read its path with
    /// [`Editor::take_edit_drawing`].
    EditDrawing,
    /// A table cell was right-clicked: read where with [`Editor::take_table_menu`] to show the
    /// table menu there. The caret is in that cell.
    TableMenu,
    /// A block handle requested its menu.
    BlockMenu,
    /// A navigation key pressed while a block menu is open (`highlighted_block.is_some()`).
    BlockMenuKey(BlockMenuKey),
    /// A table row or column handle requested its menu.
    TableHandleMenu,
    /// A callout's icon was clicked: open the emoji picker for it (`take_callout_icon`).
    CalloutIcon,
    /// The selection menu eligibility or range changed; query [`Editor::selection_anchor`].
    SelectionChanged,
    /// The user performed a typing keystroke that may play a sound effect.
    TypeSound(TypeSoundKind),
}

/// A key pressed while a block action menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockMenuKey {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Close,
}

/// A key pressed while the slash menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashKey {
    Up,
    Down,
    /// Enter or Tab: run the selected command.
    Accept,
    /// Escape: close the menu (it stays closed for this `/`).
    Close,
}

/// A table row (header is zero) or column (leftmost is zero).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableHandle {
    Row(usize),
    Column(usize),
}

impl EventEmitter<EditorEvent> for Editor {}
