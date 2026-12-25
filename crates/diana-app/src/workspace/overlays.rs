use super::*;

#[derive(Default)]
pub(super) struct OverlayState {
    /// The right-click menu of a note and where it was opened.
    pub(super) menu: Option<(Note, Point<Pixels>)>,
    /// The right-click menu for multiple selected notes and where it was opened.
    pub(super) multi_menu: Option<(Vec<Note>, Point<Pixels>)>,
    pub(super) emoji_picker: Option<OpenPicker>,
    pub(super) search_panel: Option<OpenSearch>,
    pub(super) slash_menu: Option<OpenSlash>,
    pub(super) link_menu: Option<OpenLinkMenu>,
    pub(super) quick_insert_menu: Option<OpenQuickInsertMenu>,
    /// The slash menu's Emoji command ran: open the picker at the next frame (it needs the
    /// window, which the editor's events do not carry).
    pub(super) pending_emoji: bool,
    /// The slash menu's Drawing command ran: open a new canvas on the next frame.
    pub(super) pending_drawing: bool,
    /// An editable canvas SVG's Edit button was clicked: open it on the next frame.
    pub(super) pending_edit_drawing: Option<PathBuf>,
    pub(super) pending_callout_icon: Option<usize>,
    /// The note the user is asked to confirm moving to the trash.
    pub(super) delete: Option<Note>,
    /// Multiple selected notes the user is asked to confirm moving to the trash.
    pub(super) delete_notes: Option<Vec<Note>>,
    /// The right-click menu of a folder and where it was opened.
    pub(super) folder_menu: Option<(PathBuf, Point<Pixels>)>,
    /// Where the table menu is open (the caret is in the cell that was right-clicked).
    pub(super) table_menu: Option<Point<Pixels>>,
    pub(super) block_menu: Option<(usize, Point<Pixels>)>,
    pub(super) block_menu_page: BlockMenuPage,
    /// Highlighted row index inside the open block menu (for Up / Down / Enter navigation).
    pub(super) block_menu_selected: usize,
    /// Bumped each time `block_menu` opens so its pop-out animation replays cleanly.
    pub(super) block_menu_seq: usize,
    pub(super) table_handle_menu: Option<(usize, TableHandle, Point<Pixels>)>,
    /// The folder the user is asked to confirm moving to the trash.
    pub(super) delete_folder: Option<PathBuf>,
    pub(super) dialog: Option<ConflictDialog>,
    /// Open link graph overlay, if any.
    pub(super) graph: Option<OpenGraph>,
    /// Open vector drawing canvas overlay, if any.
    pub(super) canvas: Option<OpenCanvas>,
    /// A picture shown large over the note (clicked in the text), and whether it still has to
    /// take the focus (that needs the window, so it is done at the next frame).
    pub(super) lightbox: Option<Lightbox>,
    pub(super) pending_lightbox_focus: bool,
}

impl OverlayState {
    /// Whether a menu, picker or dialog is covering the window.
    pub(super) fn is_covering(&self) -> bool {
        self.menu.is_some()
            || self.multi_menu.is_some()
            || self.folder_menu.is_some()
            || self.table_menu.is_some()
            || self.block_menu.is_some()
            || self.table_handle_menu.is_some()
            || self.emoji_picker.is_some()
            || self.search_panel.is_some()
            || self.graph.is_some()
            || self.canvas.is_some()
            || self.delete.is_some()
            || self.delete_notes.is_some()
            || self.delete_folder.is_some()
            || self.lightbox.is_some()
            || self.dialog.is_some()
    }

    pub(super) fn dismiss_handle_menus(&mut self) {
        self.block_menu = None;
        self.table_handle_menu = None;
    }

    pub(super) fn dismiss_table_menus(&mut self) {
        self.table_menu = None;
        self.table_handle_menu = None;
    }

    pub(super) fn set_block_menu(&mut self, menu: Option<(usize, Point<Pixels>)>) {
        self.block_menu = menu;
        self.block_menu_page = BlockMenuPage::Actions;
        self.block_menu_selected = 0;
        if menu.is_some() {
            self.block_menu_seq = self.block_menu_seq.wrapping_add(1);
        }
    }
}
