mod animation;
mod attachments;
mod canvas;
mod dialogs;
mod emoji;
mod file_ops;
mod folder;
mod header;
mod indexes;
mod lightbox;
mod menus;
mod navigation;
mod note_pane;
mod outline;
mod overlays;
mod persistence;
mod properties;
mod search;
mod session;
mod sidebar;
mod theme;
mod watching;

use animation::WorkspaceAnimation;
use canvas::OpenCanvas;
use indexes::IndexState;
use lightbox::Lightbox;
#[cfg(test)]
use menus::{BlockMenuY, place_block_menu};
use overlays::OverlayState;
use session::{NoteSession, PendingTarget};
pub(crate) use sidebar::DraggedTreeItem;
use sidebar::{SidebarState, SidebarTab};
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
    tags::TagCount,
    visible_rows,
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
    scroll: ScrollHandle,
}

/// State of the floating quick-insert completion popup (`{query` or `｛query`).
struct OpenQuickInsertMenu {
    matches: Vec<diana_core::quick_insert::QuickInsertCandidate>,
    selected: usize,
}

/// Derives `(display_title, file_stem)` from a note for quick-insert `{title}` and `{filename}`.
fn note_meta(note: &Note) -> (Option<String>, Option<String>) {
    let (_, title) = diana_core::emoji::split_icon(&note.title);
    let title = (!title.is_empty()).then(|| title.to_owned());
    let filename = (!note.title.is_empty()).then(|| note.title.clone());
    (title, filename)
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
#[cfg(test)]
fn active_heading(headings: &[Heading], top_line: Option<usize>) -> usize {
    top_line.map_or(0, |line| {
        headings.iter().rposition(|h| h.line <= line).unwrap_or(0)
    })
}

/// The folder a new note goes in: the selected note's folder, else the vault root.
#[cfg(test)]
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
    overlays: OverlayState,
    animation: WorkspaceAnimation,
    find_bar: Option<OpenFind>,
    pending_properties: bool,
    pending_attachment: bool,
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
    vault: Option<Vault>,
    db: Option<VaultDb>,
    /// Note and folder icons keyed by full path, loaded from `<vault>/.diana/icons.toml`.
    note_icons: HashMap<PathBuf, String>,
    /// Current window DPI scale factor, updated each frame for crisp emoji rasterization.
    display_scale: f32,
    /// `None` until the first scan finishes.
    tree: Option<Folder>,
    sidebar: SidebarState,
    /// The outline and word count of the open note, for the text version they were made from.
    outline_cache: RefCell<Option<OutlineCache>>,
    /// Where the open folder and note are remembered; `None` remembers nothing (tests).
    config_path: Option<PathBuf>,
    /// A note to open as soon as the first scan has finished.
    restore: Option<PathBuf>,
    session: NoteSession,
    file_change: Option<file_ops::FileChange>,
    /// The speed of the smooth scroll started by the mouse wheel, in px per second (positive
    /// moves the note down the page's top), when it last advanced, and whether it is running.
    scroll_velocity: f32,
    scroll_last: Instant,
    scroll_animating: bool,
    /// Focus the editor as soon as it exists.
    pending_focus: bool,
    /// Start an inline rename for this newly created note on the next frame (needs the window).
    pending_rename: Option<Note>,
    /// Start an inline new-folder creation inside this parent on the next frame (needs the window).
    pending_new_folder: Option<PathBuf>,
    /// Open the folder emoji picker at this position on the next frame (needs the window).
    pending_folder_icon: Option<(PathBuf, Point<Pixels>)>,
    /// Default layout and sort order for folder overview pages (persisted in `config.toml`).
    folder_layout: diana_core::folder_view::FolderLayout,
    folder_sort: diana_core::folder_view::FolderSort,
    /// Monotonic token to drop stale background folder-metadata scans.
    folder_scan_seq: u64,
    _activation: Option<Subscription>,
    /// Keeps the window's shortcuts working when nothing else has the focus: actions only reach
    /// a view from the element that is focused (or one inside it).
    root_focus: FocusHandle,
    /// The last error to show to the user.
    status: Option<SharedString>,
    view: ViewMode,
    /// The properties block above the note is open (it shows a row of tags when closed).
    props_open: bool,
    /// Active inline edit inside the properties block, if any.
    prop_edit: Option<PropEdit>,
    indexes: IndexState,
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
        let sidebar = SidebarState::new(window, cx);
        let mut this = Self {
            overlays: OverlayState::default(),
            animation: WorkspaceAnimation::new(),
            find_bar: None,
            pending_properties: false,
            pending_attachment: false,
            card_cache_rev: crate::settings::card_cache_rev(cx),
            git_panel: None,
            git_open: false,
            git_toggled: false,
            pending_jump: None,
            pending_anchor: None,
            rename: None,
            vault: None,
            db: None,
            note_icons: HashMap::new(),
            display_scale: 1.0,
            tree: None,
            sidebar,
            outline_cache: RefCell::new(None),
            config_path: None,
            restore: None,
            session: NoteSession::default(),
            file_change: None,
            scroll_velocity: 0.0,
            scroll_last: Instant::now(),
            scroll_animating: false,
            pending_focus: false,
            pending_rename: None,
            pending_new_folder: None,
            pending_folder_icon: None,
            folder_layout: diana_core::folder_view::FolderLayout::default(),
            folder_sort: diana_core::folder_view::FolderSort::default(),
            folder_scan_seq: 0,
            _activation: None,
            root_focus: cx.focus_handle(),
            status: None,
            view: ViewMode::Live,
            props_open: false,
            prop_edit: None,
            indexes: IndexState::default(),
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
                if let Some(editor) = this.session.editor().cloned() {
                    editor.update(cx, |e, cx| {
                        e.close_slash(cx);
                        e.close_link_suggest(cx);
                        e.close_quick_insert(cx);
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

    /// Whether `note` is the one in the editor (or being loaded into it).
    fn is_open(&self, note: &Note) -> bool {
        self.session.selected().is_some_and(|n| n.path == note.path)
    }

    /// Gives the focus back to the editor, or to the window itself when no note is open.
    fn focus_editor_or_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.session.editor() {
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
        let Some(editor) = self.session.editor().cloned() else {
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
        self.overlays.dismiss_handle_menus();
        let handle = self.session.scroll.clone();
        let live = self.view == ViewMode::Live;
        let palette = editor_palette(cx);
        let base_dir = note.path.parent().map(Path::to_path_buf);
        let vault_root = self.vault.as_ref().map(|v| v.root().to_path_buf());
        let vault_db = self.db.clone();
        let card_fetch = crate::settings::card_fetch_enabled(cx);
        let (note_title, note_filename) = note_meta(&note);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(doc, cx);
            editor.set_conflict_operation(op, cx);
            editor.set_slash_matcher(crate::slash_menu::has_matches, cx);
            editor.set_note_meta(note_title, note_filename);
            cx.observe_global::<i18n::Language>(|editor, cx| editor.refresh_slash(cx))
                .detach();
            cx.observe_global::<crate::editor::QuickInsert>(|editor, cx| {
                editor.refresh_quick_insert(cx)
            })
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
        self.overlays.slash_menu = None;
        self.overlays.link_menu = None;
        self.overlays.quick_insert_menu = None;
        let subscription = cx.subscribe(&editor, |this, _, event: &EditorEvent, cx| match *event {
            EditorEvent::Changed { callout_settings } => {
                this.on_editor_changed(callout_settings, cx)
            }
            EditorEvent::Slash => this.on_slash_changed(cx),
            EditorEvent::SlashKey(key) => this.on_slash_key(key, cx),
            EditorEvent::LinkSuggest => this.on_link_suggest_changed(cx),
            EditorEvent::LinkSuggestKey(key) => this.on_link_suggest_key(key, cx),
            EditorEvent::QuickInsert => this.on_quick_insert_changed(cx),
            EditorEvent::QuickInsertKey(key) => this.on_quick_insert_key(key, cx),
            EditorEvent::NoteLink => this.open_note_link(cx),
            EditorEvent::TagClick => this.on_tag_click(cx),
            EditorEvent::Images => this.on_images(cx),
            EditorEvent::ImageClick => this.on_image_click(cx),
            EditorEvent::EditDrawing => {
                this.overlays.pending_edit_drawing = this
                    .session
                    .editor()
                    .and_then(|editor| editor.update(cx, |e, _| e.take_edit_drawing()));
                cx.notify();
            }
            EditorEvent::TableMenu => this.on_table_menu(cx),
            EditorEvent::TableHandleMenu => {
                this.overlays.table_handle_menu = this
                    .session
                    .editor()
                    .and_then(|editor| editor.update(cx, |e, _| e.take_table_handle_menu()));
                cx.notify();
            }
            EditorEvent::BlockMenu => {
                let menu = this
                    .session
                    .editor()
                    .and_then(|editor| editor.update(cx, |e, _| e.take_block_menu()));
                this.overlays.set_block_menu(menu);
                if let Some(editor) = this.session.editor() {
                    let highlighted = this.overlays.block_menu.map(|(i, _)| i);
                    editor.update(cx, |e, cx| e.set_highlighted_block(highlighted, cx));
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
                        this.overlays.block_menu = None;
                        if let Some(editor) = this.session.editor() {
                            editor.update(cx, |e, cx| e.set_highlighted_block(None, cx));
                        }
                        cx.notify();
                        return;
                    }
                };
                this.handle_block_menu_key(key_str, None, cx);
            }
            EditorEvent::CalloutIcon => {
                this.overlays.pending_callout_icon = this
                    .session
                    .editor()
                    .and_then(|editor| editor.update(cx, |e, _| e.take_callout_icon()));
                cx.notify();
            }
            EditorEvent::SelectionChanged => cx.notify(),
            EditorEvent::TypeSound(kind) => crate::sound::play(cx, kind),
        });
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
        self.remember(|c| c.last_note = Some(note.path.clone()));
        self.session.attach(note, editor, subscription);
        self.refresh_backlinks(cx);
    }

    // ---- slash menu --------------------------------------------------------------------

    fn on_editor_changed(&mut self, callout_settings: Option<usize>, cx: &mut Context<Self>) {
        let keep_settings_open = self.overlays.block_menu_page == BlockMenuPage::Callout
            && callout_settings.is_some_and(|start| {
                self.overlays
                    .block_menu
                    .and_then(|(index, _)| self.session.editor()?.read(cx).callout_for_block(index))
                    .is_some_and(|(current, _)| current == start)
            });
        if !keep_settings_open {
            self.overlays.block_menu = None;
        }
        self.overlays.table_handle_menu = None;
        self.session.save = self.session.save.after_change();
        self.session.close_warned = false;
        if let Some(fb) = &self.find_bar {
            fb.view.update(cx, |v, cx| v.refresh(false, cx));
        }
        if self.session.save == SaveState::Dirty {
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
        if let Some((note, editor)) = self.session.loaded() {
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
        let highlighted_block = self.overlays.block_menu.map(|(index, _)| index);
        if let Some(editor) = self.session.editor() {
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
        if self.overlays.pending_lightbox_focus {
            self.overlays.pending_lightbox_focus = false;
            if let Some(lightbox) = &self.overlays.lightbox {
                window.focus(&lightbox.focus, cx);
            }
        }
        if self.sidebar.apply_pending_tag() {
            // the sidebar is folded away in minimal mode: bring it back to show the tag
            if self.animation.minimal.target_on() {
                self.set_minimal(false, window, cx);
            }
        }
        self.display_scale = window.scale_factor();
        // the window (and its taskbar entry) is named after the open note or folder
        let window_title = self
            .session
            .selected()
            .map(|n| format!("{} — Diana", n.title))
            .or_else(|| {
                self.session
                    .folder_view()
                    .map(|f| format!("{} — Diana", f.read(cx).name()))
            })
            .unwrap_or_else(|| "Diana".to_owned());
        if window_title != self.window_title {
            window.set_window_title(&window_title);
            self.window_title = window_title;
        }
        if let Some(note) = self.pending_rename.take() {
            self.start_rename_new_note(note, window, cx);
        }
        if let Some(dir) = self.pending_new_folder.take() {
            self.start_new_folder(dir, window, cx);
        }
        if let Some((dir, at)) = self.pending_folder_icon.take() {
            self.open_emoji_picker_at(PickerTarget::FolderIcon(dir), Some(at), window, cx);
        }
        if self.pending_focus {
            if let Some(editor) = self.session.editor() {
                editor.read(cx).focus_handle(cx).focus(window, cx);
                self.pending_focus = false;
            } else if let Some(board) = self.session.board() {
                board.read(cx).focus_handle(cx).focus(window, cx);
                self.pending_focus = false;
            }
        }
        if self.overlays.pending_emoji {
            self.overlays.pending_emoji = false;
            self.open_emoji_picker(PickerTarget::Insert, window, cx);
        }
        if self.overlays.pending_drawing {
            self.overlays.pending_drawing = false;
            self.open_new_canvas(window, cx);
        }
        if let Some(path) = self.overlays.pending_edit_drawing.take() {
            self.open_existing_canvas(path, window, cx);
        }
        if self.pending_properties {
            self.pending_properties = false;
            self.open_quick_properties(window, cx);
        }
        if self.pending_attachment {
            self.pending_attachment = false;
            self.pick_attachments(window, cx);
        }
        if let Some(start) = self.overlays.pending_callout_icon.take() {
            self.open_emoji_picker(PickerTarget::CalloutIcon(start), window, cx);
        }
        // The sidebar keeps its width and is squeezed out by its slot, which narrows to nothing as
        // minimal mode comes in.
        let kept = 1.0 - self.animation.minimal.eased();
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
                    } else if this.overlays.block_menu.take().is_some()
                        || this.overlays.table_handle_menu.take().is_some()
                        || this.overlays.multi_menu.take().is_some()
                    {
                        cx.stop_propagation();
                        cx.notify();
                    } else if !this.sidebar.selected_notes.is_empty()
                        && !this.overlays.is_covering()
                    {
                        this.sidebar.selected_notes.clear();
                        cx.stop_propagation();
                        cx.notify();
                    }
                } else if this.rename.is_none()
                    && !e.keystroke.modifiers.control
                    && !e.keystroke.modifiers.alt
                    && !e.keystroke.modifiers.platform
                    && !e.keystroke.modifiers.shift
                    && !this
                        .session
                        .editor()
                        .is_some_and(|ed| ed.read(cx).focus_handle(cx).is_focused(window))
                    && this.handle_block_menu_key(e.keystroke.key.as_str(), Some(window), cx)
                {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &Save, _, cx| {
                if let Some(canvas) = &this.overlays.canvas {
                    canvas.view.update(cx, |v, cx| v.trigger_save(cx));
                } else {
                    this.flush_save(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenEmoji, window, cx| {
                if this.overlays.canvas.is_none() {
                    this.open_emoji_picker(PickerTarget::Insert, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindInVault, window, cx| {
                if this.overlays.canvas.is_none() {
                    this.toggle_search(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindInNote, window, cx| {
                if this.overlays.canvas.is_none() && !this.session.is_board() {
                    this.open_find(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleMinimal, window, cx| {
                if this.overlays.canvas.is_none() {
                    this.toggle_minimal(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleView, _, cx| {
                if this.overlays.canvas.is_none() && !this.session.is_board() {
                    this.toggle_view(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleGraph, window, cx| {
                if this.overlays.canvas.is_none() {
                    this.toggle_graph(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                if let Some(canvas) = &this.overlays.canvas {
                    canvas.view.update(cx, |v, cx| v.step_zoom(1.15, cx));
                } else if let Some(board) = this.session.board().cloned() {
                    board.update(cx, |v, cx| v.step_zoom(1.15, cx));
                } else {
                    crate::settings::step_font_size(1.0, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                if let Some(canvas) = &this.overlays.canvas {
                    canvas.view.update(cx, |v, cx| v.step_zoom(1.0 / 1.15, cx));
                } else if let Some(board) = this.session.board().cloned() {
                    board.update(cx, |v, cx| v.step_zoom(1.0 / 1.15, cx));
                } else {
                    crate::settings::step_font_size(-1.0, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                if let Some(canvas) = &this.overlays.canvas {
                    canvas.view.update(cx, |v, cx| v.reset_or_fit_zoom(cx));
                } else if let Some(board) = this.session.board().cloned() {
                    board.update(cx, |v, cx| v.reset_or_fit_zoom(cx));
                } else {
                    crate::settings::reset_font_size(cx);
                }
            }))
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
            .children(self.render_multi_menu(cx))
            .children(self.render_folder_menu(cx))
            .children(self.render_table_menu(cx))
            .children(self.render_block_menu(window, cx))
            .children(self.render_table_handle_menu(window, cx))
            .children(self.render_delete_folder(cx))
            .children(self.render_emoji_picker(window, cx))
            .children(self.render_search_panel(cx))
            .children(self.render_graph())
            .children(self.render_delete(cx))
            .children(self.render_delete_notes(cx))
            .children(self.render_slash_menu(window, cx))
            .children(self.render_link_menu(window, cx))
            .children(self.render_quick_insert_menu(window, cx))
            .children(self.render_selection_menu(window, cx))
            .children(self.render_canvas(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
