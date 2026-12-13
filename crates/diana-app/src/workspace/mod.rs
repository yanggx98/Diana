mod animation;
mod attachments;
mod dialogs;
mod emoji;
mod file_ops;
mod header;
mod indexes;
mod lightbox;
mod menus;
mod navigation;
mod note_pane;
mod outline;
mod persistence;
mod properties;
mod search;
mod sidebar;
mod theme;
mod watching;

use lightbox::Lightbox;
#[cfg(test)]
use menus::{BlockMenuY, place_block_menu};
use sidebar::DraggedTreeItem;
pub(crate) use theme::editor_palette;

use crate::i18n::{self, message, tr};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    path::Path,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use diana_core::callout::{BUILTIN_TYPES, CalloutColor, CalloutFold, CalloutHeader, CalloutUpdate};
use diana_core::slash::SlashAction;
use diana_core::{
    Document, Folder, Format, Heading, Note, TreeRow, TreeRowKind, Vault, VaultDb, VaultError,
    attachment, filter_rows,
    frontmatter::{self, FrontMatter, Value},
    headings,
    table_edit::{ColumnAlign, TableOp},
    tags::{TagCount, TagIndex},
    top_level_folders, visible_rows,
    watch::{Changes, VaultWatcher},
};
use gpui::{
    Animation, AnimationExt, App, Context, DispatchPhase, ElementId, Entity, EntityId,
    ExternalPaths, FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, MouseDownEvent,
    MouseMoveEvent, PathPromptOptions, Pixels, Point, Render, ScrollEvent, ScrollHandle,
    SharedString, Subscription, Task, UniformListScrollHandle, Window, WindowControlArea, actions,
    canvas, div, ease_in_out, img, prelude::*, px, relative, uniform_list,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Selectable, Sizable, StyledExt, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

use crate::anim::Anim;
use crate::config::{self, Config};
use crate::editor::{BlockMenuKey, Editor, EditorEvent, Enlarged, Palette, SlashKey, TableHandle};
use crate::emoji_picker::{EmojiPicker, PickerEvent};
use crate::find_bar::{FindBar, FindBarEvent};
use crate::git_panel::{GitPanel, GitPanelEvent};
use crate::save::{AUTOSAVE_DELAY, ExternalAction, SaveState, external_action};
use crate::search_panel::{SearchEvent, SearchPanel};
use crate::slash_menu::{self, SlashMenu, SlashMenuEvent};

/// Width of the sidebar (the note list).
const SIDEBAR_WIDTH: f32 = 210.0;
/// How long the sidebar takes to slide away or back.
const SIDEBAR_SLIDE: Duration = Duration::from_millis(250);
/// Height of the status bar and of the sidebar's bottom row, so the two line up.
const STATUS_BAR_HEIGHT: f32 = 36.0;
/// How fast a mouse wheel scroll slows down, per second: the speed is multiplied by `e^-7` each
/// second, so a scroll glides for a good half second. A wheel step of `d` px always travels `d` px
/// in the end, whatever the frame rate.
const SCROLL_FRICTION: f32 = 7.0;
/// The fastest the note may be scrolled by the wheel, in px per second.
const SCROLL_MAX_SPEED: f32 = 15_000.0;
const OUTLINE_COLLAPSED: f32 = 26.0;
const OUTLINE_EXPANDED: f32 = 184.0;
const OUTLINE_ROW_HEIGHT: f32 = 26.0;
const OUTLINE_SECONDS: f32 = 0.22;
const TREE_ROW_HEIGHT: f32 = 28.0;
const TREE_ROW_PAD_Y: f32 = 1.0;
const TREE_ROW_STRIDE: f32 = TREE_ROW_HEIGHT + TREE_ROW_PAD_Y * 2.0;
const SIDEBAR_TAB_SECONDS: f32 = 0.20;
const SIDEBAR_TAB_WIDTH: f32 = 48.0;
/// Height of the title bar of the note pane. The peek over the note in minimal mode is the title
/// bar only.
const HEADER_HEIGHT: f32 = 34.0;
const PEEK_HEIGHT: f32 = HEADER_HEIGHT;
/// Default horizontal padding of the sidebar and note pane top bars.
const HEADER_PAD_X: f32 = 12.0;
/// Left clearance reserved for macOS traffic light window buttons (matches `gpui-component`'s
/// `TitleBar`).
const MACOS_TRAFFIC_LIGHTS_WIDTH: f32 = 80.0;
/// How far below the peek the mouse may go before it starts to close.
const PEEK_SLACK: f32 = 8.0;
/// The strip at the top edge that brings the peek in when the mouse is over it.
const PEEK_ZONE_HEIGHT: f32 = 6.0;
/// How long the peek waits after the mouse left it before it goes away.
const PEEK_CLOSE_DELAY: Duration = Duration::from_millis(300);
/// How often the changes the watcher collected are looked at: a burst (a Git pull) is one batch.
const WATCH_TICK: Duration = Duration::from_millis(400);
/// Seconds the transition into or out of minimal mode takes, and the one of the peek.
const MINIMAL_SECONDS: f32 = 0.22;
const PEEK_SECONDS: f32 = 0.16;
/// Space above the note's text (and the outline) in normal and in minimal mode; the latter
/// matches `HEADER_HEIGHT + NOTE_TOP` so the chrome collapse and top padding cancel out cleanly
/// while clearing the window buttons.
const NOTE_TOP: f32 = 16.0;
const NOTE_TOP_MINIMAL: f32 = HEADER_HEIGHT + NOTE_TOP;
/// Height of the note's name block in minimal mode (the name and the gap under it).
const TITLE_BLOCK_HEIGHT: f32 = 72.0;

actions!(
    workspace,
    [
        Save,
        OpenEmoji,
        FindInVault,
        FindInNote,
        ToggleMinimal,
        ToggleView,
        ToggleGraph,
        ZoomIn,
        ZoomOut,
        ZoomReset
    ]
);

/// The space above the note's text when the minimal transition is `m` of the way (0 to 1).
fn note_top_padding(m: f32) -> f32 {
    NOTE_TOP + (NOTE_TOP_MINIMAL - NOTE_TOP) * m
}

/// Left padding for a top bar whose left edge sits at `offset_x` from the window's left edge.
/// On macOS outside native fullscreen, keeps controls clear of the traffic light buttons.
fn top_bar_left_pad(macos: bool, fullscreen: bool, offset_x: f32) -> f32 {
    if macos && !fullscreen {
        (MACOS_TRAFFIC_LIGHTS_WIDTH - offset_x).max(HEADER_PAD_X)
    } else {
        HEADER_PAD_X
    }
}

/// Whether the first line of `text` that has anything on it is a level 1 heading with exactly the
/// note's name `title` (then showing the name above the text would say it twice).
fn duplicates_title(text: &str, title: &str) -> bool {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| l.trim_start().strip_prefix("# "))
        .is_some_and(|heading| heading.trim().trim_end_matches('#').trim() == title.trim())
}

/// A key binding string for `keys` with the platform's command key in front (Cmd on macOS,
/// Ctrl elsewhere); gpui 0.3 no longer has a `secondary` modifier in keystroke strings.
macro_rules! command {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

/// Registers the window-level key bindings.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(command!("s"), Save, None),
        KeyBinding::new(command!("shift-;"), OpenEmoji, None),
        KeyBinding::new("ctrl-space", FindInVault, None),
        KeyBinding::new(command!("shift-f"), FindInVault, None),
        KeyBinding::new(command!("p"), FindInVault, None),
        KeyBinding::new(command!("f"), FindInNote, None),
        KeyBinding::new(command!("shift-m"), ToggleMinimal, None),
        KeyBinding::new(command!("shift-g"), ToggleGraph, None),
        KeyBinding::new(command!("shift-l"), ToggleView, None),
        KeyBinding::new(command!("="), ZoomIn, None),
        KeyBinding::new(command!("+"), ZoomIn, None),
        KeyBinding::new(command!("-"), ZoomOut, None),
        KeyBinding::new(command!("0"), ZoomReset, None),
    ]);
}

/// Why the conflict dialog is showing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictDialog {
    /// The file changed on disk while the editor has unsaved edits.
    Changed,
    /// The file is gone.
    Removed,
}

/// What the sidebar lists.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Notes,
    Tags,
}

/// One candidate row in the floating note-link completion popup.
#[derive(Clone)]
enum LinkCandidate {
    /// Link to an existing note in the vault.
    Note(Note),
    /// Link to a heading inside the current note (`note: None`) or another note (`note: Some(_)`).
    Heading {
        note: Option<Note>,
        heading: String,
        slug: String,
    },
    /// Create a brand-new note in the current note's folder and insert a link to it.
    CreateNote { title: String },
}

/// State of the floating note-link completion popup (`[[query`, `【【query`, or `[label](query`).
struct OpenLinkMenu {
    matches: Vec<LinkCandidate>,
    selected: usize,
}

/// One row of the Tags tab.
#[derive(Clone)]
enum SideRow {
    Tag(TagCount),
    /// The way back from a tag's notes, with the tag and how many notes carry it.
    Back(String, usize),
    /// A note that carries the chosen tag, and the folder it is in.
    Note(Note, String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Source,
    Live,
}

/// Side of the square that holds an icon button.
const ICON_BUTTON_SIZE: f32 = 24.0;

/// An emoji icon from the active pack, or the system-font glyph when none is installed.
fn emoji_icon(emoji: String, scale: f32, cx: &App) -> gpui::AnyElement {
    emoji_icon_sized(emoji, 16.0, scale, cx)
}

/// [`emoji_icon`] drawn in a square of `size` px, rasterized/resized at `size * scale` physical
/// pixels so it stays crisp without GPU downsampling aliasing.
fn emoji_icon_sized(emoji: String, size: f32, scale: f32, cx: &App) -> gpui::AnyElement {
    match crate::emoji_packs::image_for_size(&emoji, size, scale, cx) {
        Some(image) => img(image)
            .size(px(size))
            .object_fit(gpui::ObjectFit::Contain)
            .flex_none()
            .into_any_element(),
        None => div()
            .w(px(size))
            .flex_none()
            .text_size(px(size - 2.0))
            .child(emoji)
            .into_any_element(),
    }
}

/// Every icon in the app is drawn at this size (the `size_3p5` step, 14 px). A button's own icon
/// slot follows the button's size step, so icons are put in as children to keep them at it.
fn icon(name: IconName) -> Icon {
    Icon::new(name).size_3p5()
}

/// A ghost icon button with a 14 px icon in a square of [`ICON_BUTTON_SIZE`].
fn icon_button(id: impl Into<ElementId>, name: IconName) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .w(px(ICON_BUTTON_SIZE))
        .h(px(ICON_BUTTON_SIZE))
        .px_0()
        .child(icon(name))
}

/// A 14 px icon followed by a label, for a button that has both.
fn icon_with_label(name: IconName, label: &'static str) -> impl IntoElement {
    h_flex()
        .gap_1()
        .items_center()
        .child(icon(name))
        .child(label)
}

/// The outline entry to highlight: the last heading at or above `top_line` (the line at the top
/// of the view), or the first one while the view is above all of them.
fn active_heading(headings: &[Heading], top_line: Option<usize>) -> usize {
    top_line.map_or(0, |line| {
        headings.iter().rposition(|h| h.line <= line).unwrap_or(0)
    })
}

/// The folder a new note goes in: the selected note's folder, else the vault root.
fn target_folder(selected: Option<&Note>, root: &Path) -> PathBuf {
    selected
        .and_then(|n| n.path.parent())
        .map_or_else(|| root.to_path_buf(), Path::to_path_buf)
}

/// Where an inline "new folder" row goes in the flattened sidebar tree: `(index, depth)`.
fn new_folder_insert_pos(rows: &[TreeRow], parent: &Path, root: Option<&Path>) -> (usize, usize) {
    if root.is_some_and(|r| parent == r) {
        return (0, 0);
    }
    rows.iter()
        .position(|r| matches!(r.kind, TreeRowKind::Folder { .. }) && r.path == parent)
        .map_or((0, 0), |idx| (idx + 1, rows[idx].depth + 1))
}

#[derive(Clone)]
enum SidebarRow {
    Tree(TreeRow),
    NewFolder {
        depth: usize,
        input: Entity<InputState>,
    },
}

impl SidebarRow {
    fn depth(&self) -> usize {
        match self {
            SidebarRow::Tree(r) => r.depth,
            SidebarRow::NewFolder { depth, .. } => *depth,
        }
    }
}

/// Inclusive row range `(start, end)` of the active note's direct parent folder subtree in the
/// flattened sidebar list. Returns `None` for root-level notes; if the direct parent is hidden
/// inside a collapsed ancestor, falls back to the nearest visible ancestor folder.
fn active_folder_range(
    rows: &[SidebarRow],
    selected_note: &Path,
    vault_root: &Path,
) -> Option<(usize, usize)> {
    let mut dir = selected_note.parent();
    let mut start = None;
    while let Some(d) = dir.filter(|d| *d != vault_root) {
        if let Some(idx) = rows.iter().position(|r| {
            matches!(
                r,
                SidebarRow::Tree(tr)
                    if matches!(tr.kind, TreeRowKind::Folder { .. }) && tr.path == d
            )
        }) {
            start = Some(idx);
            break;
        }
        dir = d.parent();
    }
    let start = start?;
    let start_depth = rows[start].depth();
    let mut end = start;
    while end + 1 < rows.len() && rows[end + 1].depth() > start_depth {
        end += 1;
    }
    Some((start, end))
}

/// An open link graph overlay and its event subscription.
struct OpenGraph {
    view: Entity<crate::graph_view::GraphView>,
    _sub: Subscription,
}

/// The headings, word count, front matter and live outgoing links of a note's text, kept until
/// the text changes.
struct OutlineCache {
    editor: EntityId,
    version: u64,
    headings: Rc<Vec<Heading>>,
    words: usize,
    /// The note's front matter, when it has any keys.
    front: Option<Rc<FrontMatter>>,
    /// Live outgoing note links parsed from the open note's text.
    outgoing: Rc<Vec<diana_core::link::NoteLink>>,
}

/// What the inline name input in the sidebar is for.
#[derive(Clone)]
enum RenameTarget {
    Note(Note),
    Folder(PathBuf),
    /// A new folder, created inside this folder.
    NewFolder(PathBuf),
}

impl RenameTarget {
    fn is_note_path(&self, path: &Path) -> bool {
        matches!(self, RenameTarget::Note(n) if n.path == path)
    }

    fn is_folder_path(&self, path: &Path) -> bool {
        matches!(self, RenameTarget::Folder(p) if p == path)
    }

    fn original_name(&self) -> String {
        match self {
            RenameTarget::Note(n) => n.title.clone(),
            RenameTarget::Folder(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            RenameTarget::NewFolder(_) => String::new(),
        }
    }
}

/// Active inline rename or new-folder input in the sidebar.
struct Rename {
    target: RenameTarget,
    input: Entity<InputState>,
    /// Why the last attempt failed.
    error: Option<SharedString>,
    /// Move focus to the editor once this rename finishes or is cancelled (e.g. a new note).
    focus_editor_after: bool,
    _sub: Subscription,
}

/// What the inline properties editor above the note is currently editing.
enum PropEditKind {
    /// Editing an existing property's value (lists are comma-separated).
    Value { key: String, is_list: bool },
    /// Adding a tag to `tags`/`tag`.
    AddTag,
    /// Adding a new `key: value` property.
    AddProperty {
        value_input: Entity<InputState>,
        _value_sub: Subscription,
    },
}

/// Active inline edit inside the Live-mode properties block.
struct PropEdit {
    kind: PropEditKind,
    input: Entity<InputState>,
    _sub: Subscription,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BlockMenuPage {
    #[default]
    Actions,
    Convert,
    Callout,
    CalloutType,
    CalloutFold,
    CardStyle,
}

/// What a chosen emoji is for.
enum PickerTarget {
    /// Insert it into the open note.
    Insert,
    /// Make it the icon of this note (stored in the vault database).
    Icon(Note),
    /// Make it the icon of this folder (stored in the vault database).
    FolderIcon(PathBuf),
    /// Set or clear `icon=...` on the callout header at this byte offset.
    CalloutIcon(usize),
}

/// The open emoji picker.
struct OpenPicker {
    view: Entity<EmojiPicker>,
    target: PickerTarget,
    /// Anchor bounds in window coordinates (caret or trigger point); `None` centres it.
    anchor: Option<gpui::Bounds<Pixels>>,
    _sub: Subscription,
}

/// The open vault search panel.
struct OpenSearch {
    view: Entity<SearchPanel>,
    _sub: Subscription,
}

/// The open in-note find bar.
struct OpenFind {
    view: Entity<FindBar>,
    _sub: Subscription,
}

/// The open slash menu.
struct OpenSlash {
    view: Entity<SlashMenu>,
    _sub: Subscription,
}

/// The open right-side Git panel.
struct OpenGit {
    view: Entity<GitPanel>,
    _sub: Subscription,
    _status: Subscription,
}

/// What the user is told when a name was refused.
fn rename_error(e: &VaultError) -> SharedString {
    match e {
        VaultError::InvalidName(_) => tr("invalid_name").into(),
        VaultError::Exists(_) => tr("name_exists").into(),
        e => e.to_string().into(),
    }
}

/// The main window: the note list in a sidebar and the selected note.
pub struct Workspace {
    /// The right-click menu of a note and where it was opened.
    menu: Option<(Note, Point<Pixels>)>,
    emoji_picker: Option<OpenPicker>,
    search_panel: Option<OpenSearch>,
    find_bar: Option<OpenFind>,
    slash_menu: Option<OpenSlash>,
    link_menu: Option<OpenLinkMenu>,
    /// The slash menu's Emoji command ran: open the picker at the next frame (it needs the
    /// window, which the editor's events do not carry).
    pending_emoji: bool,
    pending_properties: bool,
    pending_attachment: bool,
    pending_callout_icon: Option<usize>,
    /// Last seen `settings::card_cache_rev` so clearing cache in Settings resets the open editor.
    card_cache_rev: u64,
    git_panel: Option<OpenGit>,
    git_open: bool,
    git_toggled: bool,
    /// A note to open and the text to select in it, once it has loaded (a search result).
    pending_jump: Option<(PathBuf, Range<usize>)>,
    /// A heading anchor to jump to once a linked note finishes loading.
    pending_anchor: Option<(PathBuf, String)>,
    rename: Option<Rename>,
    /// The note the user is asked to confirm moving to the trash.
    delete: Option<Note>,
    /// The right-click menu of a folder and where it was opened.
    folder_menu: Option<(PathBuf, Point<Pixels>)>,
    /// Where the table menu is open (the caret is in the cell that was right-clicked).
    table_menu: Option<Point<Pixels>>,
    block_menu: Option<(usize, Point<Pixels>)>,
    block_menu_page: BlockMenuPage,
    /// Highlighted row index inside the open block menu (for Up / Down / Enter navigation).
    block_menu_selected: usize,
    /// Bumped each time `block_menu` opens so its pop-out animation replays cleanly.
    block_menu_seq: usize,
    table_handle_menu: Option<(usize, TableHandle, Point<Pixels>)>,
    /// The folder the user is asked to confirm moving to the trash.
    delete_folder: Option<PathBuf>,
    vault: Option<Vault>,
    db: Option<VaultDb>,
    /// Note and folder icons keyed by full path, loaded from `<vault>/.diana/icons.toml`.
    note_icons: HashMap<PathBuf, String>,
    /// Current window DPI scale factor, updated each frame for crisp emoji rasterization.
    display_scale: f32,
    /// `None` until the first scan finishes.
    tree: Option<Folder>,
    /// Folders the user has opened.
    expanded: HashSet<PathBuf>,
    /// The outline and word count of the open note, for the text version they were made from.
    outline_cache: RefCell<Option<OutlineCache>>,
    /// Where the open folder and note are remembered; `None` remembers nothing (tests).
    config_path: Option<PathBuf>,
    /// A note to open as soon as the first scan has finished.
    restore: Option<PathBuf>,
    /// The search box and what is typed in it.
    search: Entity<InputState>,
    query: String,
    /// Folders closed by hand while a search is showing.
    search_collapsed: HashSet<PathBuf>,
    _search_sub: Subscription,
    selected: Option<Note>,
    /// The editor for the selected note, once it has been read.
    editor: Option<Entity<Editor>>,
    /// The note the editor was loaded from (differs from `selected` while loading).
    editor_note: Option<Note>,
    editor_sub: Option<Subscription>,
    /// The note area's scroll container, which the editor keeps the caret inside.
    note_scroll: ScrollHandle,
    /// The speed of the smooth scroll started by the mouse wheel, in px per second (positive
    /// moves the note down the page's top), when it last advanced, and whether it is running.
    scroll_velocity: f32,
    scroll_last: Instant,
    scroll_animating: bool,
    save: SaveState,
    /// Pending autosave; dropping it cancels the wait.
    save_timer: Option<Task<()>>,
    /// A note to open once the current one has been saved.
    pending_select: Option<Note>,
    dialog: Option<ConflictDialog>,
    /// A close was refused because saving failed; a second close discards the edits.
    close_warned: bool,
    /// Focus the editor as soon as it exists.
    pending_focus: bool,
    /// Start an inline rename for this newly created note on the next frame (needs the window).
    pending_rename: Option<Note>,
    _activation: Option<Subscription>,
    /// Keeps the window's shortcuts working when nothing else has the focus: actions only reach
    /// a view from the element that is focused (or one inside it).
    root_focus: FocusHandle,
    /// The last error to show to the user.
    status: Option<SharedString>,
    view: ViewMode,
    /// Bumped each time `view` changes so the Source/Live segmented pill slides smoothly.
    view_seq: usize,
    /// Outline expand/collapse transition (1 = expanded, 0 = collapsed).
    outline_anim: Anim,
    /// Smoothed vertical offset (in px) of the active-heading indicator bar in the outline.
    outline_indicator_y: Option<f32>,
    outline_indicator_target: f32,
    /// The properties block above the note is open (it shows a row of tags when closed).
    props_open: bool,
    /// Active inline edit inside the properties block, if any.
    prop_edit: Option<PropEdit>,
    /// The tags of every note, kept up to date (see `refresh_tag_index`).
    tag_index: TagIndex,
    /// Cached incoming links for the open note.
    backlinks: Vec<diana_core::link::Backlink>,
    backlink_query: Option<gpui::Task<()>>,
    graph_load: Option<gpui::Task<()>>,
    /// Open link graph overlay, if any.
    graph: Option<OpenGraph>,
    /// What the tag index still has to read (see `queue_tags`), and the task doing it.
    tag_sync: bool,
    tag_files: std::collections::BTreeSet<PathBuf>,
    tag_task: Option<Task<()>>,
    /// What the sidebar lists: the notes of the vault, or its tags.
    sidebar_tab: SidebarTab,
    /// Sliding indicator for the Notes / Tags segmented tab control (0 = Notes, 1 = Tags).
    sidebar_tab_anim: Anim,
    /// Scroll handle for the sidebar note tree, used to lock the sliding selection pill on scroll.
    tree_scroll: UniformListScrollHandle,
    /// Scroll handle for the Tags overview list so switching tabs preserves scroll position.
    tag_scroll: UniformListScrollHandle,
    /// Scroll handle for the selected tag's notes list.
    tag_notes_scroll: UniformListScrollHandle,
    /// Smoothed row index of the selected note highlight pill (multiplied by `uniform_list`'s
    /// actual measured row height at paint time so DPI rounding never causes vertical drift).
    tree_sel_idx: Option<f32>,
    tree_sel_target: f32,
    tree_sel_row_count: usize,
    /// The tag whose notes the Tags tab lists.
    selected_tag: Option<String>,
    /// Retained during the Pop transition back to the tag list so the outgoing detail view stays visible.
    last_selected_tag: Option<String>,
    /// Push/Pop slide inside the Tags tab (0 = tag list, 1 = selected tag's notes).
    tag_drill_anim: Anim,
    /// A tag was clicked in the text; the sidebar shows it on the next frame (it needs the window).
    pending_tag: Option<String>,
    /// A picture shown large over the note (clicked in the text), and whether it still has to
    /// take the focus (that needs the window, so it is done at the next frame).
    lightbox: Option<Lightbox>,
    pending_lightbox_focus: bool,
    /// Minimal mode: 1 is on. The title bar, toolbar, status bar, sidebar and Git panel fold away
    /// with it (see `set_minimal`).
    minimal: Anim,
    /// The title bar, toolbar and status shown over the note while minimal.
    peek: Anim,
    /// Waiting to hide the peek after the mouse left it.
    peek_close: Option<Task<()>>,
    /// The frame loop of the transitions is running, and when it last stepped.
    animating: bool,
    animation_last: Instant,
    /// The window title last set (the open note's name).
    window_title: String,
    /// Watching the vault folder for outside changes (off in tests, see `enable_watching`).
    watching: bool,
    watcher: Option<VaultWatcher>,
    /// Collects what the watcher saw every `WATCH_TICK` and acts on it.
    watch_task: Option<Task<()>>,
    /// Desktop pet (Gemini) floating in the bottom-right corner of the note pane.
    pet: Entity<crate::pet::PetView>,
    /// Weather canvas painted behind the note text.
    weather: Entity<crate::weather::WeatherView>,
}

impl Workspace {
    pub fn new(
        vault: Option<anyhow::Result<Vault>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // load the syntax definitions off the UI thread, so the first code block shows at once
        cx.background_executor()
            .spawn(async { diana_core::highlight::warm_up() })
            .detach();
        let search = i18n::input("search_notes", window, cx);
        let search_sub = cx.subscribe(&search, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = state.read(cx).value().to_string();
                this.search_collapsed.clear();
                cx.notify();
            }
        });
        let mut this = Self {
            menu: None,
            emoji_picker: None,
            search_panel: None,
            find_bar: None,
            slash_menu: None,
            link_menu: None,
            pending_emoji: false,
            pending_properties: false,
            pending_attachment: false,
            pending_callout_icon: None,
            card_cache_rev: crate::settings::card_cache_rev(cx),
            git_panel: None,
            git_open: false,
            git_toggled: false,
            pending_jump: None,
            pending_anchor: None,
            rename: None,
            delete: None,
            folder_menu: None,
            table_menu: None,
            block_menu: None,
            block_menu_page: BlockMenuPage::Actions,
            block_menu_selected: 0,
            block_menu_seq: 0,
            table_handle_menu: None,
            delete_folder: None,
            vault: None,
            db: None,
            note_icons: HashMap::new(),
            display_scale: 1.0,
            tree: None,
            expanded: HashSet::new(),
            outline_cache: RefCell::new(None),
            config_path: None,
            restore: None,
            search,
            query: String::new(),
            search_collapsed: HashSet::new(),
            _search_sub: search_sub,
            selected: None,
            editor: None,
            editor_note: None,
            editor_sub: None,
            note_scroll: ScrollHandle::new(),
            scroll_velocity: 0.0,
            scroll_last: Instant::now(),
            scroll_animating: false,
            save: SaveState::Saved,
            save_timer: None,
            pending_select: None,
            dialog: None,
            close_warned: false,
            pending_focus: false,
            pending_rename: None,
            _activation: None,
            root_focus: cx.focus_handle(),
            status: None,
            view: ViewMode::Live,
            view_seq: 0,
            outline_anim: {
                let mut a = Anim::new(OUTLINE_SECONDS);
                a.snap(true);
                a
            },
            outline_indicator_y: None,
            outline_indicator_target: 0.0,
            props_open: false,
            prop_edit: None,
            tag_index: TagIndex::default(),
            backlinks: Vec::new(),
            backlink_query: None,
            graph_load: None,
            graph: None,
            tag_sync: false,
            tag_files: Default::default(),
            tag_task: None,
            sidebar_tab: SidebarTab::Notes,
            sidebar_tab_anim: Anim::new(SIDEBAR_TAB_SECONDS),
            tree_scroll: UniformListScrollHandle::new(),
            tag_scroll: UniformListScrollHandle::new(),
            tag_notes_scroll: UniformListScrollHandle::new(),
            tree_sel_idx: None,
            tree_sel_target: 0.0,
            tree_sel_row_count: 0,
            selected_tag: None,
            last_selected_tag: None,
            tag_drill_anim: Anim::new(SIDEBAR_TAB_SECONDS),
            pending_tag: None,
            lightbox: None,
            pending_lightbox_focus: false,
            minimal: Anim::new(MINIMAL_SECONDS),
            peek: Anim::new(PEEK_SECONDS),
            peek_close: None,
            animating: false,
            animation_last: Instant::now(),
            window_title: String::new(),
            watching: false,
            watcher: None,
            watch_task: None,
            pet: cx.new(crate::pet::PetView::new),
            weather: cx.new(crate::weather::WeatherView::new),
        };
        match vault {
            Some(Ok(vault)) => {
                this.vault = Some(vault);
                this.reload(cx);
            }
            Some(Err(e)) => this.status = Some(format!("{e:#}").into()),
            None => {}
        }
        // save when the window loses focus; look for outside changes when it gets it back
        window.focus(&this.root_focus, cx);
        this._activation = Some(cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.pet.update(cx, |p, cx| p.set_window_active(active, cx));
            this.weather
                .update(cx, |w, cx| w.set_window_active(active, cx));
            if active {
                this.check_external(cx);
            } else {
                // a menu left open would still be there, floating, when the user comes back
                if let Some(editor) = this.editor.clone() {
                    editor.update(cx, |e, cx| {
                        e.close_slash(cx);
                        e.close_link_suggest(cx);
                        e.cancel_block_drag(cx);
                    });
                }
                this.flush_save(cx);
            }
        }));
        let me = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            me.update(cx, |this, cx| this.can_close(cx)).unwrap_or(true)
        });
        this
    }

    /// Whether a menu, picker or dialog is covering the window.
    fn overlay_open(&self) -> bool {
        self.menu.is_some()
            || self.folder_menu.is_some()
            || self.table_menu.is_some()
            || self.block_menu.is_some()
            || self.table_handle_menu.is_some()
            || self.emoji_picker.is_some()
            || self.search_panel.is_some()
            || self.graph.is_some()
            || self.delete.is_some()
            || self.delete_folder.is_some()
            || self.lightbox.is_some()
            || self.dialog.is_some()
    }

    /// Whether `note` is the one in the editor (or being loaded into it).
    fn is_open(&self, note: &Note) -> bool {
        self.selected.as_ref().is_some_and(|n| n.path == note.path)
    }

    /// Gives the focus back to the editor, or to the window itself when no note is open.
    fn focus_editor_or_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.editor {
            Some(editor) => editor.read(cx).focus_handle(cx).focus(window, cx),
            None => self.root_focus.focus(window, cx),
        }
    }

    fn toggle_git_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git_open {
            self.git_open = false;
            self.git_toggled = true;
            cx.notify();
            return;
        }
        if let Some(gp) = &self.git_panel {
            gp.view.update(cx, |v, cx| v.refresh(cx));
            self.git_open = true;
            self.git_toggled = true;
            cx.notify();
            return;
        }
        let Some(vault) = &self.vault else {
            return;
        };
        let view = cx.new(|cx| GitPanel::new(vault.root().to_path_buf(), window, cx));
        let sub = cx.subscribe(&view, |this, _, event: &GitPanelEvent, cx| match event {
            GitPanelEvent::FlushSave => {
                this.flush_save(cx);
                this.resume_git(cx);
            }
            GitPanelEvent::VaultChanged => {
                this.reload(cx);
                this.check_external(cx);
            }
            GitPanelEvent::OpenFile(rel) => this.open_relative_note(rel, cx),
            GitPanelEvent::Closed => {
                this.git_open = false;
                this.git_toggled = true;
                cx.notify();
            }
        });
        let status = cx.observe(&view, |_, _, cx| cx.notify());
        self.git_panel = Some(OpenGit {
            view,
            _sub: sub,
            _status: status,
        });
        self.git_open = true;
        self.git_toggled = true;
        cx.notify();
    }

    /// Applies a toolbar format to the open note and puts the focus back in the editor.
    fn apply_format(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        editor.update(cx, |e, cx| e.apply_format(format, cx));
        editor.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn open_editor(
        &mut self,
        note: Note,
        doc: Document,
        op: Option<diana_core::conflict::Operation>,
        cx: &mut Context<Self>,
    ) {
        self.block_menu = None;
        self.table_handle_menu = None;
        let handle = self.note_scroll.clone();
        let live = self.view == ViewMode::Live;
        let palette = editor_palette(cx);
        let base_dir = note.path.parent().map(Path::to_path_buf);
        let vault_root = self.vault.as_ref().map(|v| v.root().to_path_buf());
        let vault_db = self.db.clone();
        let card_fetch = crate::settings::card_fetch_enabled(cx);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(doc, cx);
            editor.set_conflict_operation(op, cx);
            editor.set_slash_matcher(crate::slash_menu::has_matches, cx);
            cx.observe_global::<i18n::Language>(|editor, cx| editor.refresh_slash(cx))
                .detach();
            editor.set_base_dir(base_dir, cx);
            editor.set_scroll_handle(handle);
            editor.set_live(live, cx);
            editor.set_palette(palette, cx);
            editor.set_typography(crate::settings::typography(cx), cx);
            editor.set_mono_font(crate::settings::editor_code_font(cx), cx);
            editor.set_card_fetch_enabled(card_fetch, cx);
            editor.set_card_vault(vault_root, vault_db, cx);
            editor
        });
        self.slash_menu = None;
        self.link_menu = None;
        self.editor_sub =
            Some(
                cx.subscribe(&editor, |this, _, event: &EditorEvent, cx| match *event {
                    EditorEvent::Changed { callout_settings } => {
                        this.on_editor_changed(callout_settings, cx)
                    }
                    EditorEvent::Slash => this.on_slash_changed(cx),
                    EditorEvent::SlashKey(key) => this.on_slash_key(key, cx),
                    EditorEvent::LinkSuggest => this.on_link_suggest_changed(cx),
                    EditorEvent::LinkSuggestKey(key) => this.on_link_suggest_key(key, cx),
                    EditorEvent::NoteLink => this.open_note_link(cx),
                    EditorEvent::TagClick => this.on_tag_click(cx),
                    EditorEvent::Images => this.on_images(cx),
                    EditorEvent::ImageClick => this.on_image_click(cx),
                    EditorEvent::TableMenu => this.on_table_menu(cx),
                    EditorEvent::TableHandleMenu => {
                        this.table_handle_menu = this.editor.as_ref().and_then(|editor| {
                            editor.update(cx, |e, _| e.take_table_handle_menu())
                        });
                        cx.notify();
                    }
                    EditorEvent::BlockMenu => {
                        this.block_menu = this
                            .editor
                            .as_ref()
                            .and_then(|editor| editor.update(cx, |e, _| e.take_block_menu()));
                        this.block_menu_page = BlockMenuPage::Actions;
                        this.block_menu_selected = 0;
                        if let Some(editor) = this.editor.as_ref() {
                            let highlighted = this.block_menu.map(|(i, _)| i);
                            editor.update(cx, |e, cx| e.set_highlighted_block(highlighted, cx));
                        }
                        if this.block_menu.is_some() {
                            this.block_menu_seq = this.block_menu_seq.wrapping_add(1);
                        }
                        cx.notify();
                    }
                    EditorEvent::BlockMenuKey(key) => {
                        let key_str = match key {
                            BlockMenuKey::Up => "up",
                            BlockMenuKey::Down => "down",
                            BlockMenuKey::Left => "left",
                            BlockMenuKey::Right => "right",
                            BlockMenuKey::Accept => "enter",
                            BlockMenuKey::Close => {
                                this.block_menu = None;
                                if let Some(editor) = this.editor.as_ref() {
                                    editor.update(cx, |e, cx| e.set_highlighted_block(None, cx));
                                }
                                cx.notify();
                                return;
                            }
                        };
                        this.handle_block_menu_key(key_str, None, cx);
                    }
                    EditorEvent::CalloutIcon => {
                        this.pending_callout_icon = this
                            .editor
                            .as_ref()
                            .and_then(|editor| editor.update(cx, |e, _| e.take_callout_icon()));
                        cx.notify();
                    }
                    EditorEvent::SelectionChanged => cx.notify(),
                    EditorEvent::TypeSound(kind) => crate::sound::play(cx, kind),
                }),
            );
        // a search result was chosen: show the match
        if let Some((path, range)) = self.pending_jump.take()
            && path == note.path
        {
            editor.update(cx, |e, cx| e.select_range(range, cx));
        } else if let Some((path, anchor)) = self.pending_anchor.take()
            && path == note.path
            && let Some(line) =
                diana_core::link::find_heading_line(editor.read(cx).doc.text(), &anchor)
        {
            editor.update(cx, |e, cx| e.go_to_line(line, cx));
        }
        if let Some(fb) = &self.find_bar {
            fb.view.update(cx, |v, cx| v.set_editor(editor.clone(), cx));
        }
        self.editor = Some(editor);
        self.remember(|c| c.last_note = Some(note.path.clone()));
        self.editor_note = Some(note);
        self.save = SaveState::Saved;
        self.refresh_backlinks(cx);
    }

    // ---- slash menu --------------------------------------------------------------------

    fn on_editor_changed(&mut self, callout_settings: Option<usize>, cx: &mut Context<Self>) {
        let keep_settings_open = self.block_menu_page == BlockMenuPage::Callout
            && callout_settings.is_some_and(|start| {
                self.block_menu
                    .and_then(|(index, _)| self.editor.as_ref()?.read(cx).callout_for_block(index))
                    .is_some_and(|(current, _)| current == start)
            });
        if !keep_settings_open {
            self.block_menu = None;
        }
        self.table_handle_menu = None;
        self.save = self.save.after_change();
        self.close_warned = false;
        if let Some(fb) = &self.find_bar {
            fb.view.update(cx, |v, cx| v.refresh(false, cx));
        }
        if self.save != SaveState::Conflict {
            self.schedule_save(cx);
        }
        self.pet.update(cx, |p, cx| p.on_typing(cx));
        cx.notify();
    }

    /// Publishes the active vault root and any unsaved open note text to settings (used by
    /// Settings > Attachments to scan unused images safely).
    fn sync_settings_vault(&self, cx: &mut Context<Self>) {
        let root = self.vault.as_ref().map(|v| v.root().to_path_buf());
        let mut unsaved = std::collections::HashMap::new();
        if let (Some(note), Some(editor)) = (&self.editor_note, &self.editor) {
            unsaved.insert(note.path.clone(), editor.read(cx).doc.text().to_owned());
        }
        crate::settings::set_active_vault(root, unsaved, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.vault.is_none() {
            return self.render_welcome(cx).into_any_element();
        }
        let palette = editor_palette(cx);
        let highlighted_block = self.block_menu.map(|(index, _)| index);
        if let Some(editor) = &self.editor {
            let typography = crate::settings::typography(cx);
            let mono_font = crate::settings::editor_code_font(cx);
            let card_fetch = crate::settings::card_fetch_enabled(cx);
            let cache_rev = crate::settings::card_cache_rev(cx);
            let cache_cleared = cache_rev != self.card_cache_rev;
            if cache_cleared {
                self.card_cache_rev = cache_rev;
            }
            editor.update(cx, |e, cx| {
                e.set_palette(palette, cx);
                e.set_typography(typography, cx);
                e.set_mono_font(mono_font, cx);
                e.set_highlighted_block(highlighted_block, cx);
                e.set_card_fetch_enabled(card_fetch, cx);
                if cache_cleared {
                    e.clear_card_cache(cx);
                }
            });
        }
        if self.pending_lightbox_focus {
            self.pending_lightbox_focus = false;
            if let Some(lightbox) = &self.lightbox {
                window.focus(&lightbox.focus, cx);
            }
        }
        if let Some(tag) = self.pending_tag.take() {
            self.sidebar_tab = SidebarTab::Tags;
            self.last_selected_tag = Some(tag.clone());
            self.selected_tag = Some(tag);
            // Jump straight to the tag's notes so only the primary Notes -> Tags slide plays.
            self.tag_drill_anim.snap(true);
            // the sidebar is folded away in minimal mode: bring it back to show the tag
            if self.minimal.target_on() {
                self.set_minimal(false, window, cx);
            }
        }
        self.display_scale = window.scale_factor();
        // the window (and its taskbar entry) is named after the note, whatever is on screen
        let window_title = self
            .selected
            .as_ref()
            .map_or_else(|| "Diana".to_owned(), |n| format!("{} — Diana", n.title));
        if window_title != self.window_title {
            window.set_window_title(&window_title);
            self.window_title = window_title;
        }
        if let Some(note) = self.pending_rename.take() {
            self.start_rename_new_note(note, window, cx);
        }
        if self.pending_focus
            && let Some(editor) = &self.editor
        {
            editor.read(cx).focus_handle(cx).focus(window, cx);
            self.pending_focus = false;
        }
        if self.pending_emoji {
            self.pending_emoji = false;
            self.open_emoji_picker(PickerTarget::Insert, window, cx);
        }
        if self.pending_properties {
            self.pending_properties = false;
            self.open_quick_properties(window, cx);
        }
        if self.pending_attachment {
            self.pending_attachment = false;
            self.pick_attachments(window, cx);
        }
        if let Some(start) = self.pending_callout_icon.take() {
            self.open_emoji_picker(PickerTarget::CalloutIcon(start), window, cx);
        }
        // The sidebar keeps its width and is squeezed out by its slot, which narrows to nothing as
        // minimal mode comes in.
        let kept = 1.0 - self.minimal.eased();
        let sidebar = div()
            .h_full()
            .flex_none()
            .overflow_hidden()
            .w(px(SIDEBAR_WIDTH * kept))
            .child(self.render_sidebar(window, cx));
        let note = self.render_note_pane(window, cx);
        let git_col = self.git_panel.as_ref().map(|gp| {
            let closing = !self.git_open;
            let slot = div()
                .h_full()
                .flex_none()
                .overflow_hidden()
                .child(gp.view.clone());
            if self.git_toggled {
                slot.with_animation(
                    ("git-slide", usize::from(closing)),
                    Animation::new(SIDEBAR_SLIDE).with_easing(ease_in_out),
                    move |slot, delta| {
                        let open = if closing { 1.0 - delta } else { delta };
                        slot.w(px(crate::git_panel::WIDTH * open * kept))
                    },
                )
                .into_any_element()
            } else {
                slot.w(px(if closing {
                    0.0
                } else {
                    crate::git_panel::WIDTH * kept
                }))
                .into_any_element()
            }
        });
        let t = cx.theme();

        h_flex()
            .relative()
            .size_full()
            .items_stretch()
            .track_focus(&self.root_focus)
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    if this.rename.take().is_some() {
                        this.focus_editor_or_root(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.block_menu.take().is_some()
                        || this.table_handle_menu.take().is_some()
                    {
                        cx.stop_propagation();
                        cx.notify();
                    }
                } else if this.rename.is_none()
                    && !e.keystroke.modifiers.control
                    && !e.keystroke.modifiers.alt
                    && !e.keystroke.modifiers.platform
                    && !e.keystroke.modifiers.shift
                    && !this
                        .editor
                        .as_ref()
                        .is_some_and(|ed| ed.read(cx).focus_handle(cx).is_focused(window))
                    && this.handle_block_menu_key(e.keystroke.key.as_str(), Some(window), cx)
                {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &Save, _, cx| this.flush_save(cx)))
            .on_action(cx.listener(|this, _: &OpenEmoji, window, cx| {
                this.open_emoji_picker(PickerTarget::Insert, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &FindInVault, window, cx| this.toggle_search(window, cx)),
            )
            .on_action(cx.listener(|this, _: &FindInNote, window, cx| this.open_find(window, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleMinimal, window, cx| this.toggle_minimal(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleView, _, cx| this.toggle_view(cx)))
            .on_action(
                cx.listener(|this, _: &ToggleGraph, window, cx| this.toggle_graph(window, cx)),
            )
            .on_action(cx.listener(|_, _: &ZoomIn, _, cx| crate::settings::step_font_size(1.0, cx)))
            .on_action(
                cx.listener(|_, _: &ZoomOut, _, cx| crate::settings::step_font_size(-1.0, cx)),
            )
            .on_action(cx.listener(|_, _: &ZoomReset, _, cx| crate::settings::reset_font_size(cx)))
            .bg(t.background)
            .text_color(t.foreground)
            .child(sidebar)
            .child(note)
            .children(git_col)
            .when(!cfg!(target_os = "macos"), |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .w(px(116.0))
                        .h(px(34.0))
                        .child(
                            TitleBar::new()
                                .pl_0()
                                .bg(gpui::transparent_black())
                                .border_b_0(),
                        ),
                )
            })
            .children(self.render_dialog(cx))
            .children(self.render_lightbox(window, cx))
            .children(self.render_menu(cx))
            .children(self.render_folder_menu(cx))
            .children(self.render_table_menu(cx))
            .children(self.render_block_menu(window, cx))
            .children(self.render_table_handle_menu(window, cx))
            .children(self.render_delete_folder(cx))
            .children(self.render_emoji_picker(window, cx))
            .children(self.render_search_panel(cx))
            .children(self.render_graph())
            .children(self.render_delete(cx))
            .children(self.render_slash_menu(window, cx))
            .children(self.render_link_menu(window, cx))
            .children(self.render_selection_menu(window, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
