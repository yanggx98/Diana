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

/// A picture (or gallery of pictures) of the note shown large over the window. It takes the focus,
/// so Escape, arrow keys and zoom shortcuts work directly.
struct Lightbox {
    images: Vec<Enlarged>,
    index: usize,
    /// Target zoom factor relative to fit-to-window size (`1.0` = fit).
    zoom: f32,
    /// Smoothed zoom factor actually painted.
    zoom_visual: f32,
    /// Target pan offset in logical pixels relative to center.
    pan: (f32, f32),
    /// Smoothed pan offset actually painted (locked 1:1 to `pan` while dragging).
    pan_visual: (f32, f32),
    /// Bumped on prev/next image switch so the slide+fade transition replays.
    switch_seq: usize,
    /// Direction of the last switch (`+1.0` = next, `-1.0` = prev).
    switch_dir: f32,
    /// Active drag state: `(mouse_start, pan_start)`.
    drag: Option<(Point<Pixels>, (f32, f32))>,
    focus: FocusHandle,
}

impl Lightbox {
    const MIN_ZOOM: f32 = 0.25;
    const MAX_ZOOM: f32 = 5.0;

    fn current(&self) -> &Enlarged {
        &self.images[self.index]
    }

    fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.drag = None;
    }

    fn step(&mut self, delta: isize) {
        let len = self.images.len();
        if len <= 1 {
            return;
        }
        self.index = (self.index as isize + delta).rem_euclid(len as isize) as usize;
        self.reset_view();
        self.zoom_visual = 1.0;
        self.pan_visual = (0.0, 0.0);
        self.switch_seq = self.switch_seq.wrapping_add(1);
        self.switch_dir = if delta >= 0 { 1.0 } else { -1.0 };
    }

    fn zoom_by(&mut self, factor: f32) {
        let next = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        self.zoom = next;
        if next <= 1.0 {
            self.pan = (0.0, 0.0);
        }
    }

    /// Advances smooth zoom and pan interpolation. Returns whether motion is still active.
    fn advance(&mut self, dt: f32) -> bool {
        let factor = 1.0 - (-20.0 * dt).exp();
        let mut moving = false;
        let dz = self.zoom - self.zoom_visual;
        if dz.abs() < 0.002 {
            self.zoom_visual = self.zoom;
        } else {
            self.zoom_visual += dz * factor;
            moving = true;
        }
        if self.drag.is_some() {
            self.pan_visual = self.pan;
        } else {
            let dx = self.pan.0 - self.pan_visual.0;
            let dy = self.pan.1 - self.pan_visual.1;
            if dx.abs() < 0.25 && dy.abs() < 0.25 {
                self.pan_visual = self.pan;
            } else {
                self.pan_visual.0 += dx * factor;
                self.pan_visual.1 += dy * factor;
                moving = true;
            }
        }
        moving
    }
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

/// The editor's colors from the app theme. This is the only place the editor meets the UI
/// component library's theme.
pub(crate) fn editor_palette(cx: &App) -> Palette {
    let t = cx.theme();
    // a code block is a faint veil of the text color over the page, so it shows on any theme
    let veil = if t.is_dark() { 0.07 } else { 0.045 };
    Palette {
        dark: t.is_dark(),
        background: t.background,
        block_control_background: t.background,
        highlight_style: crate::settings::highlight_style(cx),
        highlight_color: crate::settings::highlight_color(cx),
        card_style: crate::settings::card_style(cx),
        link: t.link,
        code_background: t.muted,
        marker: t.muted_foreground,
        caret: t.primary,
        handle: t.muted_foreground,
        drag_background: t.background.opacity(0.94),
        drag_shadow: gpui::black().opacity(0.22),
        handle_hover: t.foreground,
        selection: t.selection,
        search_match: t.yellow.opacity(0.28),
        search_active_match: t.yellow.opacity(0.58),
        quote_bar: t.border,
        code_block_background: t.foreground.opacity(veil),
        code_block_border: t.border,
        // the theme's link color is its (near black) primary, which would not set a tag apart
        tag: t.blue,
        tag_background: t.blue.opacity(0.12),
        rule: t.border,
        table_border: t.border,
        table_header_background: t.muted,
        image_border: t.border,
        image_placeholder: t.muted_foreground,
        checkbox: t.primary,
        checkbox_check: t.primary_foreground,
        // replaced by the code theme just below
        ..Palette::default()
    }
    .with_syntax(t.is_dark())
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

/// An item being dragged in the sidebar file tree to move into another folder.
#[derive(Clone, Debug)]
enum DraggedTreeItem {
    Note(Note),
    Folder { path: PathBuf, name: String },
}

impl DraggedTreeItem {
    fn can_move_to(&self, dest_folder: &Path) -> bool {
        match self {
            Self::Note(note) => note.path.parent() != Some(dest_folder),
            Self::Folder { path, .. } => {
                path.parent() != Some(dest_folder)
                    && path != dest_folder
                    && !dest_folder.starts_with(path)
            }
        }
    }

    fn label(&self) -> &str {
        match self {
            Self::Note(note) => &note.title,
            Self::Folder { name, .. } => name,
        }
    }

    fn is_folder(&self) -> bool {
        matches!(self, Self::Folder { .. })
    }
}

/// Floating preview pill rendered under the cursor while dragging a sidebar tree item.
struct TreeDragPreview {
    label: String,
    is_folder: bool,
}

impl Render for TreeDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        h_flex()
            .px_2p5()
            .py_1()
            .gap_1p5()
            .items_center()
            .rounded(t.radius)
            .bg(t.popover)
            .border_1()
            .border_color(t.primary)
            .text_xs()
            .text_color(t.foreground)
            .opacity(0.92)
            .child(
                Icon::new(if self.is_folder {
                    IconName::Folder
                } else {
                    IconName::FileText
                })
                .xsmall()
                .text_color(t.primary),
            )
            .child(self.label.clone())
    }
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

fn card_style_label(style: Option<diana_core::card::CardStyle>) -> &'static str {
    match style {
        None => "card_menu_style_default",
        Some(diana_core::card::CardStyle::Classic) => "card_style_classic",
        Some(diana_core::card::CardStyle::Compact) => "card_style_compact",
        Some(diana_core::card::CardStyle::Banner) => "card_style_banner",
        Some(diana_core::card::CardStyle::Media) => "card_style_media",
        Some(diana_core::card::CardStyle::Minimal) => "card_style_minimal",
    }
}

fn callout_fold_label(fold: CalloutFold) -> &'static str {
    match fold {
        CalloutFold::None => "callout_fold_none",
        CalloutFold::Expanded => "callout_fold_expanded",
        CalloutFold::Collapsed => "callout_fold_collapsed",
    }
}

fn callout_kind_label(kind: &str) -> SharedString {
    let key = format!("callout_kind.{}", kind.to_ascii_lowercase());
    i18n::translation(&key).map_or_else(|| kind.to_owned().into(), SharedString::from)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BlockMenuY {
    Top(Pixels),
    Bottom(Pixels),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BlockMenuPlacement {
    x: Pixels,
    y: BlockMenuY,
    max_height: Pixels,
    slide_x: Pixels,
    slide_y: Pixels,
}

fn place_block_menu(
    at: Point<Pixels>,
    block_bounds: Option<(Pixels, Pixels)>,
    view: gpui::Size<Pixels>,
    width: Pixels,
) -> BlockMenuPlacement {
    let margin = px(8.0);
    let side_gap = px(16.0);
    let block_gap = px(6.0);
    let max_window_h = (view.height - margin * 2.0).max(px(0.0));
    let preferred_h = px(240.0).min(max_window_h);
    let min_usable_h = px(140.0).min(max_window_h);

    // Pop out to the left of the handle with comfortable breathing room so it doesn't touch
    // the handle pill or cover the highlighted block; fall back above/below the block if narrow.
    if at.x >= width + side_gap + margin {
        let x = at.x - width - side_gap;
        let top = at.y.max(margin);
        let space_below = (view.height - top - margin).max(px(0.0));
        let (y, max_height) = if space_below >= preferred_h {
            (BlockMenuY::Top(top), space_below)
        } else {
            // Anchor to the bottom edge so shorter menus sit near the handle instead of floating high.
            (BlockMenuY::Bottom(margin), max_window_h)
        };
        return BlockMenuPlacement {
            x,
            y,
            max_height,
            slide_x: px(12.0),
            slide_y: px(0.0),
        };
    }

    let x =
        at.x.min((view.width - width - margin).max(margin))
            .max(margin);
    let (block_top, block_bottom) = block_bounds.unwrap_or((at.y, at.y + px(28.0)));
    let below_top = (block_bottom + block_gap).max(margin);
    let space_below = (view.height - below_top - margin).max(px(0.0));
    let above_bottom = (block_top - block_gap).min(view.height - margin);
    let space_above = (above_bottom - margin).max(px(0.0));
    let bottom_anchor = (view.height - above_bottom).max(margin);

    if space_below >= preferred_h {
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Top(below_top),
            max_height: space_below,
            slide_x: px(0.0),
            slide_y: px(-8.0),
        }
    } else if space_above >= preferred_h {
        // Anchor the menu's bottom edge to `block_top - block_gap` so it sits flush above the
        // block regardless of the active page's actual height.
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Bottom(bottom_anchor),
            max_height: space_above,
            slide_x: px(0.0),
            slide_y: px(8.0),
        }
    } else if space_below.max(space_above) < min_usable_h {
        let top = at.y.max(margin);
        let space_from_click = (view.height - top - margin).max(px(0.0));
        let (y, max_height, slide_y) = if space_from_click >= min_usable_h {
            (BlockMenuY::Top(top), space_from_click, px(-8.0))
        } else {
            (BlockMenuY::Bottom(margin), max_window_h, px(8.0))
        };
        BlockMenuPlacement {
            x,
            y,
            max_height,
            slide_x: px(0.0),
            slide_y,
        }
    } else if space_below >= space_above {
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Top(below_top),
            max_height: space_below,
            slide_x: px(0.0),
            slide_y: px(-8.0),
        }
    } else {
        BlockMenuPlacement {
            x,
            y: BlockMenuY::Bottom(bottom_anchor),
            max_height: space_above,
            slide_x: px(0.0),
            slide_y: px(8.0),
        }
    }
}

/// One keyboard-selectable row inside the open block menu.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BlockMenuItem {
    CardOpen(String),
    CardCopy(String),
    CardEdit(usize),
    CardRefresh(usize),
    CardStyleMenu,
    CardToLink(usize),
    CalloutSettings,
    TurnIntoMenu,
    MoveUp(usize),
    MoveDown(usize),
    CopyBlock(usize),
    DeleteBlock(usize),
    Back(BlockMenuPage),
    TurnInto(usize, diana_core::block_edit::TurnInto),
    SetCardStyle(usize, Option<diana_core::card::CardStyle>),
}

const CARD_STYLE_CHOICES: [Option<diana_core::card::CardStyle>; 6] = [
    None,
    Some(diana_core::card::CardStyle::Classic),
    Some(diana_core::card::CardStyle::Compact),
    Some(diana_core::card::CardStyle::Banner),
    Some(diana_core::card::CardStyle::Media),
    Some(diana_core::card::CardStyle::Minimal),
];

const TURN_INTO_TARGETS: [(&str, IconName, &str, diana_core::block_edit::TurnInto); 10] = [
    (
        "turn-p",
        IconName::Pilcrow,
        "turn_paragraph",
        diana_core::block_edit::TurnInto::Paragraph,
    ),
    (
        "turn-h1",
        IconName::Heading1,
        "slash.h1",
        diana_core::block_edit::TurnInto::Heading(1),
    ),
    (
        "turn-h2",
        IconName::Heading2,
        "slash.h2",
        diana_core::block_edit::TurnInto::Heading(2),
    ),
    (
        "turn-h3",
        IconName::Heading3,
        "slash.h3",
        diana_core::block_edit::TurnInto::Heading(3),
    ),
    (
        "turn-ul",
        IconName::List,
        "slash.bullet",
        diana_core::block_edit::TurnInto::Bullet,
    ),
    (
        "turn-ol",
        IconName::ListOrdered,
        "slash.numbered",
        diana_core::block_edit::TurnInto::Numbered,
    ),
    (
        "turn-task",
        IconName::ListChecks,
        "slash.task",
        diana_core::block_edit::TurnInto::Task,
    ),
    (
        "turn-quote",
        IconName::Quote,
        "slash.quote",
        diana_core::block_edit::TurnInto::Quote,
    ),
    (
        "turn-callout",
        IconName::Info,
        "slash.callout",
        diana_core::block_edit::TurnInto::Callout,
    ),
    (
        "turn-code",
        IconName::Code,
        "slash.code",
        diana_core::block_edit::TurnInto::CodeBlock,
    ),
];

fn block_menu_row(
    id: impl Into<ElementId>,
    icon_name: IconName,
    label: impl Into<SharedString>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = cx.theme();
    let hover = t.list_hover;
    h_flex()
        .id(id)
        .w_full()
        .h(px(28.0))
        .px_2()
        .gap_2()
        .items_center()
        .rounded(t.radius)
        .cursor_pointer()
        .text_sm()
        .hover(move |d| d.bg(hover))
        .child(icon(icon_name))
        .child(div().flex_1().min_w(px(0.0)).truncate().child(label.into()))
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

    /// Turns on remembering the open folder and note in the config file, and reopens `note` once
    /// the vault has been scanned. Also restores minimal mode if it was enabled last run.
    pub fn remember_in_config(&mut self, note: Option<PathBuf>) {
        self.config_path = config::default_path();
        self.restore = note;
        if let Some(path) = &self.config_path
            && Config::load_from(path).minimal_mode.unwrap_or(false)
        {
            self.minimal.snap(true);
        }
    }

    /// Changes the remembered settings, if remembering is on.
    fn remember(&mut self, change: impl FnOnce(&mut Config)) {
        let Some(path) = &self.config_path else {
            return;
        };
        let mut config = Config::load_from(path);
        change(&mut config);
        if let Err(e) = config.save_to(path) {
            self.status = Some(message("save_settings_failed", &[("error", &e)]).into());
        }
    }

    /// Opens the note (and optional `#heading` anchor) that a clicked link points to, or jumps to
    /// an in-note `#heading` anchor. Missing targets are reported in the status line.
    fn open_note_link(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        let Some(address) = editor.update(cx, |e, _| e.take_note_link()) else {
            return;
        };
        let target = note.path.parent().and_then(|dir| {
            diana_core::link::resolve_note_link_target(vault.root(), dir, &address)
        });
        match target {
            Some(diana_core::link::NoteLinkTarget {
                path: None,
                anchor: Some(anchor),
            }) => {
                let line = diana_core::link::find_heading_line(editor.read(cx).doc.text(), &anchor);
                if let Some(line) = line {
                    self.scroll_velocity = 0.0;
                    editor.update(cx, |e, cx| e.go_to_line(line, cx));
                    cx.notify();
                } else {
                    self.status = Some(message("link_missing", &[("address", &address)]).into());
                    cx.notify();
                }
            }
            Some(diana_core::link::NoteLinkTarget {
                path: Some(path),
                anchor,
            }) if self
                .tree
                .as_ref()
                .is_some_and(|t| t.find_note(&path).is_some()) =>
            {
                if path == note.path {
                    if let Some(anchor) = anchor {
                        if let Some(line) =
                            diana_core::link::find_heading_line(editor.read(cx).doc.text(), &anchor)
                        {
                            self.scroll_velocity = 0.0;
                            editor.update(cx, |e, cx| e.go_to_line(line, cx));
                            cx.notify();
                        } else {
                            self.status =
                                Some(message("link_missing", &[("address", &address)]).into());
                            cx.notify();
                        }
                    }
                    return;
                }
                self.pending_anchor = anchor.map(|a| (path.clone(), a));
                self.restore_note(&path, cx);
            }
            _ => {
                if let Some(path) = note
                    .path
                    .parent()
                    .and_then(|dir| {
                        diana_core::link::resolve_local_file(vault.root(), dir, &address)
                    })
                    .filter(|p| p.is_file())
                {
                    if let Err(err) = open_local_file(&path) {
                        self.status = Some(err.into());
                        cx.notify();
                    }
                    return;
                }
                self.status = Some(message("link_missing", &[("address", &address)]).into());
                cx.notify();
            }
        }
    }

    /// Opens the note at `path` (and unfolds the folders above it) if the tree has it.
    fn restore_note(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(note) = self
            .tree
            .as_ref()
            .and_then(|tree| tree.find_note(path))
            .cloned()
        else {
            return;
        };
        for dir in path.ancestors().skip(1) {
            self.expanded.insert(dir.to_path_buf());
        }
        self.select_note(note, cx);
    }

    /// Scans the vault on a background thread and shows the result when it is ready.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let root = vault.root().to_path_buf();
        let existing_db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let tree = vault.tree().map_err(|e| e.to_string())?;
                    let db = match existing_db {
                        Some(db) => db,
                        None => VaultDb::open(vault.root()).map_err(|e| e.to_string())?,
                    };
                    let icons = db.load_icons().map(|icons| {
                        icons
                            .into_iter()
                            .map(|(rel, icon)| (vault.root().join(rel), icon))
                            .collect()
                    });
                    Ok::<_, String>((tree, db, icons))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.vault.as_ref().map(Vault::root) != Some(root.as_path()) {
                    return;
                }
                match result {
                    Ok((tree, db, icons)) => {
                        if this.tree.is_none() {
                            this.expanded = top_level_folders(&tree);
                        }
                        this.tree = Some(tree);
                        this.db = Some(db);
                        match icons {
                            Ok(icons) => {
                                this.note_icons = icons;
                                this.status = None;
                            }
                            Err(error) => this.status = Some(error.to_string().into()),
                        }
                        this.refresh_backlinks(cx);
                        this.refresh_tag_index(cx);
                        if let Some(path) = this.restore.take() {
                            this.restore_note(&path, cx);
                        }
                    }
                    Err(e) => this.status = Some(e.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn toggle_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        // while searching, folders open and close on their own list so the normal one is kept
        let set = if self.query.trim().is_empty() {
            &mut self.expanded
        } else {
            &mut self.search_collapsed
        };
        if !set.remove(path) {
            set.insert(path.to_path_buf());
        }
        cx.notify();
    }

    fn select_note(&mut self, note: Note, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&note) && self.editor.is_some() {
            return;
        }
        if let Some(editor) = &self.editor
            && editor.read(cx).doc().is_modified()
        {
            if self.save.blocks_switching() {
                self.status = Some(tr("unsaved_switch").into());
                cx.notify();
                return;
            }
            // save first; the switch happens when the write has finished
            self.pending_select = Some(note);
            self.flush_save(cx);
            return;
        }
        self.pending_select = None;
        self.selected = Some(note.clone());
        self.editor = None;
        self.editor_note = None;
        self.backlinks.clear();
        self.backlink_query = None;
        self.editor_sub = None;
        self.save = SaveState::Saved;
        self.save_timer = None;
        self.dialog = None;
        self.close_warned = false;
        self.outline_indicator_y = None;
        cx.notify();
        let Some(vault) = self.vault.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.read_bytes(&target).map(|bytes| {
                        let op =
                            diana_core::git::conflict_operation(vault.root(), &target.path, &bytes);
                        (bytes, op)
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                // The user may have clicked another note while this one was loading.
                if this.selected.as_ref() != Some(&note) {
                    return;
                }
                match result {
                    Ok((bytes, op)) => match Document::from_bytes(&bytes) {
                        Ok(doc) => {
                            this.open_editor(note, doc, op, cx);
                            this.status = None;
                        }
                        Err(e) => this.status = Some(format!("{}: {e}", note.title).into()),
                    },
                    Err(e) => this.status = Some(e.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Creates an empty note next to the selected one and opens it.
    fn new_note(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let folder = target_folder(self.selected.as_ref(), vault.root());
        self.create_note_in(folder, cx);
    }

    /// Creates an empty note in `folder` and opens it.
    fn create_note_in(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.folder_menu = None;
        cx.spawn(async move |this, cx| {
            let (v, f) = (vault.clone(), folder.clone());
            let result = cx
                .background_executor()
                .spawn(async move { v.create_note(&f) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(note) => {
                    // show the new note: open its folder and the folders above it
                    let mut dir = Some(folder.as_path());
                    while let Some(d) = dir.filter(|d| *d != vault.root()) {
                        this.expanded.insert(d.to_path_buf());
                        dir = d.parent();
                    }
                    this.sidebar_tab = SidebarTab::Notes;
                    this.reload(cx);
                    this.pending_rename = Some(note.clone());
                    this.select_note(note, cx);
                }
                Err(e) => {
                    this.status = Some(e.to_string().into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- renaming and deleting ---------------------------------------------------------

    fn open_menu(&mut self, note: Note, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some((note, at));
        cx.notify();
    }

    fn expand_ancestors(&mut self, path: &Path) {
        let Some(vault) = self.vault.as_ref() else {
            return;
        };
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != vault.root()) {
            self.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
    }

    fn start_rename(&mut self, note: Note, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Notes;
        self.expand_ancestors(&note.path);
        let name = note.title.clone();
        self.open_name_dialog(RenameTarget::Note(note), name, false, window, cx);
    }

    fn start_rename_new_note(&mut self, note: Note, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Notes;
        self.expand_ancestors(&note.path);
        let name = note.title.clone();
        self.open_name_dialog(RenameTarget::Note(note), name, true, window, cx);
    }

    fn start_rename_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Notes;
        self.expand_ancestors(&folder);
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.open_name_dialog(RenameTarget::Folder(folder), name, false, window, cx);
    }

    /// Opens an inline name input in the sidebar to create a new folder inside `parent`.
    fn start_new_folder(&mut self, parent: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Notes;
        self.query.clear();
        if self.vault.as_ref().is_some_and(|v| parent != v.root()) {
            self.expanded.insert(parent.clone());
            self.expand_ancestors(&parent);
        }
        let scroll_idx = self.tree.as_ref().map(|tree| {
            let rows = visible_rows(tree, &self.expanded);
            new_folder_insert_pos(&rows, &parent, self.vault.as_ref().map(Vault::root)).0
        });
        self.open_name_dialog(
            RenameTarget::NewFolder(parent),
            String::new(),
            false,
            window,
            cx,
        );
        if let Some(idx) = scroll_idx {
            self.tree_scroll
                .scroll_to_item(idx, gpui::ScrollStrategy::Nearest);
        }
    }

    fn open_name_dialog(
        &mut self,
        target: RenameTarget,
        name: String,
        focus_editor_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.folder_menu = None;
        let is_new_folder = matches!(target, RenameTarget::NewFolder(_));
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx);
            if is_new_folder {
                state.placeholder(tr("new_folder"))
            } else {
                state
            }
        });
        input.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_rename(cx),
            InputEvent::Blur => this.on_rename_blur(cx),
            _ => {}
        });
        self.rename = Some(Rename {
            target,
            input,
            error: None,
            focus_editor_after,
            _sub: sub,
        });
        cx.notify();
    }

    /// Clicking outside an inline rename commits a changed name, or cancels if empty/unchanged.
    fn on_rename_blur(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.as_ref() else {
            return;
        };
        let value = rename.input.read(cx).value().to_string();
        let trimmed = value.trim();
        if trimmed.is_empty() || trimmed == rename.target.original_name() {
            self.rename = None;
            cx.notify();
        } else {
            self.commit_rename(cx);
        }
    }

    fn toggle_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.graph_load.take().is_some() {
            return;
        }
        if self.graph.take().is_some() {
            self.focus_editor_or_root(window, cx);
            cx.notify();
            return;
        }
        let (Some(vault), Some(db)) = (self.vault.as_ref(), self.db.clone()) else {
            return;
        };
        let root = vault.root().to_path_buf();
        let notes = self
            .tree
            .as_ref()
            .map(Folder::all_notes)
            .unwrap_or_default();
        let current = self.editor_note.as_ref().map(|n| n.path.clone());
        let live_text = self
            .editor
            .as_ref()
            .map(|editor| editor.read(cx).doc().text().to_owned());
        self.graph_load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut index = db.link_graph_snapshot(&notes)?;
                    if let (Some(path), Some(text)) = (&current, live_text) {
                        index.set(&root, path.clone(), &text);
                    }
                    Ok::<_, diana_core::DbError>((index, notes, current))
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.graph_load = None;
                match result {
                    Ok((index, notes, current)) => {
                        this.open_graph(index, notes, current, window, cx)
                    }
                    Err(e) => {
                        this.status = Some(e.to_string().into());
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }

    fn open_graph(
        &mut self,
        index: diana_core::link::LinkIndex,
        notes: Vec<Note>,
        current: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| crate::graph_view::GraphView::new(index, notes, current, cx));
        view.read(cx).focus_handle(cx).focus(window, cx);
        let sub = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            crate::graph_view::GraphEvent::OpenNote(path) => {
                this.graph = None;
                this.restore_note(path, cx);
                cx.notify();
            }
            crate::graph_view::GraphEvent::Close => {
                this.graph = None;
                this.focus_editor_or_root(window, cx);
                cx.notify();
            }
        });
        self.graph = Some(OpenGraph { view, _sub: sub });
        cx.notify();
    }

    fn render_graph(&self) -> Option<impl IntoElement + use<>> {
        self.graph.as_ref().map(|g| g.view.clone())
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

    fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.as_ref() else {
            return;
        };
        let target = rename.target.clone();
        let name = rename.input.read(cx).value().to_string();
        match target {
            RenameTarget::Note(note) => self.perform_rename(note, name, cx),
            RenameTarget::Folder(folder) => self.perform_rename_folder(folder, name, cx),
            RenameTarget::NewFolder(parent) => self.perform_create_folder(parent, name, cx),
        }
    }

    /// Creates the folder `name` inside `parent` and shows it in the tree. A failure is shown in
    /// the dialog.
    fn perform_create_folder(&mut self, parent: PathBuf, name: String, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let (v, p) = (vault.clone(), parent.clone());
            let result = cx
                .background_executor()
                .spawn(async move { v.create_folder(&p, &name) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(created) => {
                    this.rename = None;
                    // show the new folder: open its parents (it is empty, so not itself)
                    this.expand_ancestors(&created);
                    this.reload(cx);
                    cx.notify();
                }
                Err(e) => this.fail_rename(rename_error(&e), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Renames `folder` to `name`. When the open note is inside it, that note is saved first and
    /// reopened at its new place. A failure is shown in the dialog.
    fn perform_rename_folder(&mut self, folder: PathBuf, name: String, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let current = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.trim() == current {
            self.rename = None;
            cx.notify();
            return;
        }
        let open = self
            .selected
            .clone()
            .filter(|n| n.path.starts_with(&folder));
        if open.is_some() && self.save == SaveState::Saving {
            self.fail_rename(tr("saving_retry").into(), cx);
            return;
        }
        if open.is_some() && !self.can_close(cx) {
            self.close_warned = false;
            self.fail_rename(tr("save_before_action").into(), cx);
            return;
        }
        self.save_timer = None;
        let db = self.db.clone();
        let old_notes_in_folder: Vec<PathBuf> = self
            .tree
            .as_ref()
            .map(Folder::all_notes)
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.path.starts_with(&folder))
            .map(|n| n.path)
            .collect();
        let open_other_path = self
            .editor_note
            .as_ref()
            .filter(|n| !n.path.starts_with(&folder))
            .map(|n| n.path.clone());
        cx.spawn(async move |this, cx| {
            let target = folder.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let renamed = vault.rename_folder(&target, &name)?;
                    if let (Some(db), Some(old_rel), Some(new_rel)) = (
                        db,
                        VaultDb::rel_key(vault.root(), &target),
                        VaultDb::rel_key(vault.root(), &renamed),
                    ) {
                        let _ = db.rename_folder(&old_rel, &new_rel);
                    }
                    let renames: Vec<(PathBuf, PathBuf)> = old_notes_in_folder
                        .into_iter()
                        .filter_map(|old_p| {
                            let rest = old_p.strip_prefix(&target).ok()?;
                            Some((old_p.clone(), renamed.join(rest)))
                        })
                        .collect();
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_other_path.as_deref());
                    Ok::<_, VaultError>((renamed, renames, files_updated, links_updated))
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok((renamed, renames, mut files_updated, mut links_updated)) => {
                    this.rename = None;
                    // everything that remembered a path inside the folder follows it
                    let moved =
                        |p: &Path| p.strip_prefix(&folder).ok().map(|rest| renamed.join(rest));
                    this.expanded = this
                        .expanded
                        .drain()
                        .map(|p| moved(&p).unwrap_or(p))
                        .collect();
                    this.note_icons = this
                        .note_icons
                        .drain()
                        .map(|(p, icon)| (moved(&p).unwrap_or(p), icon))
                        .collect();
                    this.search_collapsed.clear();
                    if open.is_none() {
                        let (ef, el) = this.rewrite_open_editor_links(&renames, cx);
                        files_updated += ef;
                        links_updated += el;
                    }
                    if links_updated > 0 {
                        this.status = Some(
                            message(
                                "links_updated",
                                &[
                                    ("links", &links_updated.to_string()),
                                    ("files", &files_updated.to_string()),
                                ],
                            )
                            .into(),
                        );
                    }
                    match open.and_then(|n| moved(&n.path).map(|path| Note { path, ..n })) {
                        Some(note) => {
                            this.close_note(cx);
                            this.select_note(note, cx);
                        }
                        None => this.reload(cx),
                    }
                    cx.notify();
                }
                Err(e) => this.fail_rename(rename_error(&e), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Moves the confirmed folder to the system trash; the open note, if inside it, is closed.
    fn commit_delete_folder(&mut self, cx: &mut Context<Self>) {
        let (Some(vault), Some(folder)) = (self.vault.clone(), self.delete_folder.take()) else {
            return;
        };
        let open = self
            .selected
            .as_ref()
            .is_some_and(|n| n.path.starts_with(&folder));
        if open && self.save == SaveState::Saving {
            self.status = Some(tr("saving_delete").into());
            cx.notify();
            return;
        }
        // an autosave must not recreate the folder's files while it is being removed
        self.save_timer = None;
        let db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let target = folder.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.trash_folder(&target)?;
                    if let (Some(db), Some(rel)) = (db, VaultDb::rel_key(vault.root(), &target)) {
                        let _ = db.remove_folder(&rel);
                    }
                    Ok::<_, VaultError>(())
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.expanded.retain(|p| !p.starts_with(&folder));
                        this.note_icons.retain(|p, _| !p.starts_with(&folder));
                        this.search_collapsed.clear();
                        if open {
                            this.close_note(cx);
                        } else {
                            this.reload(cx);
                        }
                    }
                    Err(e) => {
                        this.status = Some(message("trash_folder_failed", &[("error", &e)]).into());
                        if open
                            && this
                                .editor
                                .as_ref()
                                .is_some_and(|e| e.read(cx).doc().is_modified())
                        {
                            this.schedule_save(cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Renames `note` to `title`. A failure is shown in the rename dialog when it is open, else in
    /// the status line.
    fn perform_rename(&mut self, note: Note, title: String, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        if title.trim() == note.title {
            let focus = self.rename.take().is_some_and(|r| r.focus_editor_after);
            if focus {
                self.pending_focus = true;
            }
            cx.notify();
            return;
        }
        let open = self.is_open(&note);
        if open && self.save == SaveState::Saving {
            self.fail_rename(tr("saving_retry").into(), cx);
            return;
        }
        // the open note is written first, so the rename carries every edit with it
        if open && !self.can_close(cx) {
            self.close_warned = false;
            self.fail_rename(tr("save_before_action").into(), cx);
            return;
        }
        self.save_timer = None;
        let db = self.db.clone();
        let open_other_path = self
            .editor_note
            .as_ref()
            .filter(|n| n.path != note.path)
            .map(|n| n.path.clone());
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let renamed = vault.rename_note(&target, &title)?;
                    if let (Some(db), Some(old_rel), Some(new_rel)) = (
                        db,
                        VaultDb::rel_key(vault.root(), &target.path),
                        VaultDb::rel_key(vault.root(), &renamed.path),
                    ) {
                        let _ = db.rename_note(&old_rel, &new_rel);
                    }
                    let renames = vec![(target.path.clone(), renamed.path.clone())];
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_other_path.as_deref());
                    Ok::<_, VaultError>((renamed, renames, files_updated, links_updated))
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok((renamed, renames, mut files_updated, mut links_updated)) => {
                    let focus = this.rename.take().is_some_and(|r| r.focus_editor_after);
                    if let Some(icon) = this.note_icons.remove(&note.path) {
                        this.note_icons.insert(renamed.path.clone(), icon);
                    }
                    if !open {
                        let (ef, el) = this.rewrite_open_editor_links(&renames, cx);
                        files_updated += ef;
                        links_updated += el;
                    }
                    if links_updated > 0 {
                        this.status = Some(
                            message(
                                "links_updated",
                                &[
                                    ("links", &links_updated.to_string()),
                                    ("files", &files_updated.to_string()),
                                ],
                            )
                            .into(),
                        );
                    }
                    if open {
                        if focus {
                            this.pending_focus = true;
                        }
                        this.close_note(cx);
                        this.select_note(renamed, cx);
                    } else {
                        this.reload(cx);
                    }
                    cx.notify();
                }
                Err(e) => this.fail_rename(rename_error(&e), cx),
            })
            .ok();
        })
        .detach();
    }

    fn rewrite_open_editor_links(
        &mut self,
        renames: &[(PathBuf, PathBuf)],
        cx: &mut Context<Self>,
    ) -> (usize, usize) {
        let (Some(vault), Some(editor), Some(note)) = (
            self.vault.as_ref(),
            self.editor.clone(),
            self.editor_note.as_ref(),
        ) else {
            return (0, 0);
        };
        let rewrites = diana_core::link::rewrite_links_in_text(
            vault.root(),
            &note.path,
            &note.path,
            editor.read(cx).doc().text(),
            renames,
        );
        if rewrites.is_empty() {
            return (0, 0);
        }
        let count = rewrites.len();
        editor.update(cx, |e, cx| {
            e.apply_link_rewrites(&rewrites, cx);
        });
        (1, count)
    }

    fn perform_move_tree_item(
        &mut self,
        item: DraggedTreeItem,
        dest_folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !item.can_move_to(&dest_folder) {
            return;
        }
        match item {
            DraggedTreeItem::Note(note) => self.perform_move_note(note, dest_folder, cx),
            DraggedTreeItem::Folder { path, .. } => self.perform_move_folder(path, dest_folder, cx),
        }
    }

    fn perform_move_note(&mut self, note: Note, dest_folder: PathBuf, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let open = self.is_open(&note);
        if open && self.save == SaveState::Saving {
            self.status = Some(tr("saving_retry").into());
            cx.notify();
            return;
        }
        if open && !self.can_close(cx) {
            self.close_warned = false;
            self.status = Some(tr("save_before_action").into());
            cx.notify();
            return;
        }
        self.save_timer = None;
        let db = self.db.clone();
        let open_other_path = self
            .editor_note
            .as_ref()
            .filter(|n| n.path != note.path)
            .map(|n| n.path.clone());
        let dest = dest_folder.clone();
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let moved = vault.move_note(&target, &dest)?;
                    if let (Some(db), Some(old_rel), Some(new_rel)) = (
                        db,
                        VaultDb::rel_key(vault.root(), &target.path),
                        VaultDb::rel_key(vault.root(), &moved.path),
                    ) {
                        let _ = db.rename_note(&old_rel, &new_rel);
                    }
                    let renames = vec![(target.path.clone(), moved.path.clone())];
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_other_path.as_deref());
                    Ok::<_, VaultError>((moved, renames, files_updated, links_updated))
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok((moved, renames, mut files_updated, mut links_updated)) => {
                    if let Some(icon) = this.note_icons.remove(&note.path) {
                        this.note_icons.insert(moved.path.clone(), icon);
                    }
                    if this.vault.as_ref().is_some_and(|v| dest_folder != v.root()) {
                        this.expanded.insert(dest_folder);
                    }
                    if !open {
                        let (ef, el) = this.rewrite_open_editor_links(&renames, cx);
                        files_updated += ef;
                        links_updated += el;
                    }
                    if links_updated > 0 {
                        this.status = Some(
                            message(
                                "links_updated",
                                &[
                                    ("links", &links_updated.to_string()),
                                    ("files", &files_updated.to_string()),
                                ],
                            )
                            .into(),
                        );
                    }
                    if open {
                        this.close_note(cx);
                        this.select_note(moved, cx);
                    } else {
                        this.reload(cx);
                    }
                    cx.notify();
                }
                Err(e) => {
                    this.status = Some(rename_error(&e));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn perform_move_folder(
        &mut self,
        folder: PathBuf,
        dest_parent: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let open = self
            .selected
            .clone()
            .filter(|n| n.path.starts_with(&folder));
        if open.is_some() && self.save == SaveState::Saving {
            self.status = Some(tr("saving_retry").into());
            cx.notify();
            return;
        }
        if open.is_some() && !self.can_close(cx) {
            self.close_warned = false;
            self.status = Some(tr("save_before_action").into());
            cx.notify();
            return;
        }
        self.save_timer = None;
        let db = self.db.clone();
        let old_notes_in_folder: Vec<PathBuf> = self
            .tree
            .as_ref()
            .map(Folder::all_notes)
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.path.starts_with(&folder))
            .map(|n| n.path)
            .collect();
        let open_other_path = self
            .editor_note
            .as_ref()
            .filter(|n| !n.path.starts_with(&folder))
            .map(|n| n.path.clone());
        let dest = dest_parent.clone();
        cx.spawn(async move |this, cx| {
            let target = folder.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let moved = vault.move_folder(&target, &dest)?;
                    if let (Some(db), Some(old_rel), Some(new_rel)) = (
                        db,
                        VaultDb::rel_key(vault.root(), &target),
                        VaultDb::rel_key(vault.root(), &moved),
                    ) {
                        let _ = db.rename_folder(&old_rel, &new_rel);
                    }
                    let renames: Vec<(PathBuf, PathBuf)> = old_notes_in_folder
                        .into_iter()
                        .filter_map(|old_p| {
                            let rest = old_p.strip_prefix(&target).ok()?;
                            Some((old_p.clone(), moved.join(rest)))
                        })
                        .collect();
                    let (files_updated, links_updated) =
                        rewrite_vault_links(&vault, &renames, open_other_path.as_deref());
                    Ok::<_, VaultError>((moved, renames, files_updated, links_updated))
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok((moved_dir, renames, mut files_updated, mut links_updated)) => {
                    let remap = |p: &Path| {
                        p.strip_prefix(&folder)
                            .ok()
                            .map(|rest| moved_dir.join(rest))
                    };
                    this.expanded = this
                        .expanded
                        .drain()
                        .map(|p| remap(&p).unwrap_or(p))
                        .collect();
                    if this.vault.as_ref().is_some_and(|v| dest_parent != v.root()) {
                        this.expanded.insert(dest_parent);
                    }
                    this.note_icons = this
                        .note_icons
                        .drain()
                        .map(|(p, icon)| (remap(&p).unwrap_or(p), icon))
                        .collect();
                    this.search_collapsed.clear();
                    if open.is_none() {
                        let (ef, el) = this.rewrite_open_editor_links(&renames, cx);
                        files_updated += ef;
                        links_updated += el;
                    }
                    if links_updated > 0 {
                        this.status = Some(
                            message(
                                "links_updated",
                                &[
                                    ("links", &links_updated.to_string()),
                                    ("files", &files_updated.to_string()),
                                ],
                            )
                            .into(),
                        );
                    }
                    match open.and_then(|n| remap(&n.path).map(|path| Note { path, ..n })) {
                        Some(note) => {
                            this.close_note(cx);
                            this.select_note(note, cx);
                        }
                        None => this.reload(cx),
                    }
                    cx.notify();
                }
                Err(e) => {
                    this.status = Some(rename_error(&e));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn fail_rename(&mut self, error: SharedString, cx: &mut Context<Self>) {
        match &mut self.rename {
            Some(rename) => rename.error = Some(error),
            None => self.status = Some(error),
        }
        cx.notify();
    }

    // ---- searching the vault -----------------------------------------------------------

    /// Gives the focus back to the editor, or to the window itself when no note is open.
    fn focus_editor_or_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.editor {
            Some(editor) => editor.read(cx).focus_handle(cx).focus(window, cx),
            None => self.root_focus.focus(window, cx),
        }
    }

    /// Opens the search panel, or closes it when it is already open (the shortcut toggles).
    fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_panel.take().is_some() {
            self.focus_editor_or_root(window, cx);
            cx.notify();
        } else {
            self.open_search(window, cx);
        }
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.menu = None;
        self.folder_menu = None;
        self.emoji_picker = None;
        // an open note with edits that are not on disk yet is searched as it is in the editor
        let mut unsaved = HashMap::new();
        if let (Some(editor), Some(note)) = (&self.editor, &self.editor_note) {
            let doc = editor.read(cx).doc();
            if doc.is_modified() {
                unsaved.insert(note.path.clone(), doc.text().to_owned());
            }
        }
        let view = cx.new(|cx| SearchPanel::new(vault, unsaved, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, event: &SearchEvent, window, cx| {
            this.on_search_event(event, window, cx)
        });
        self.search_panel = Some(OpenSearch { view, _sub: sub });
        cx.notify();
    }

    fn on_search_event(
        &mut self,
        event: &SearchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_panel = None;
        match event {
            SearchEvent::Open { note, range } => self.jump_to(note.clone(), range.clone(), cx),
            SearchEvent::Closed => self.focus_editor_or_root(window, cx),
        }
        cx.notify();
    }

    /// Opens `note` and selects `range` in it.
    fn jump_to(&mut self, note: Note, range: Range<usize>, cx: &mut Context<Self>) {
        // folders above the note are opened so it shows in the sidebar
        for dir in note.path.ancestors().skip(1) {
            self.expanded.insert(dir.to_path_buf());
        }
        if self
            .editor_note
            .as_ref()
            .is_some_and(|n| n.path == note.path)
            && let Some(editor) = self.editor.clone()
        {
            editor.update(cx, |e, cx| e.select_range(range, cx));
            self.pending_focus = true;
            return;
        }
        self.pending_jump = Some((note.path.clone(), range));
        self.pending_focus = true;
        self.select_note(note, cx);
    }

    fn jump_to_backlink(
        &mut self,
        source: Note,
        entry: diana_core::link::Backlink,
        cx: &mut Context<Self>,
    ) {
        let (Some(vault), Some(target), Some(editor)) =
            (&self.vault, &self.editor_note, self.editor.clone())
        else {
            return;
        };
        let root = vault.root().to_path_buf();
        let target = target.path.clone();
        let old_range = entry.range.clone();
        cx.spawn(async move |this, cx| {
            let range = cx
                .background_executor()
                .spawn(async move { entry.current_range(&root, &target) })
                .await;
            this.update(cx, |this, cx| {
                if this.editor.as_ref() != Some(&editor) {
                    return;
                }
                if range.as_ref() != Some(&old_range) {
                    this.refresh_tags_of(vec![source.path.clone()], cx);
                }
                if let Some(range) = range {
                    this.jump_to(source, range, cx);
                } else {
                    this.select_note(source, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn render_search_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let panel = self.search_panel.as_ref()?;
        Some(crate::popover::backdrop_fade_in(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_center()
                .pt(px(64.0))
                // a click outside the panel closes it
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.search_panel = None;
                        cx.notify();
                    }),
                )
                .child(crate::popover::pop_in_offset(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(panel.view.clone()),
                    "search-panel-pop",
                    -10.0,
                    crate::popover::DIALOG_DURATION,
                )),
            "search-backdrop-fade",
            0.25,
        ))
    }

    // ---- finding in the open note ------------------------------------------------------

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if let Some(fb) = &self.find_bar {
            fb.view.update(cx, |v, cx| v.focus_input(window, cx));
            return;
        }
        let initial = editor
            .read(cx)
            .selected_text()
            .filter(|s| !s.contains('\n'))
            .map(str::to_owned);
        let view = cx.new(|cx| FindBar::new(editor, initial.as_deref(), window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &FindBarEvent, window, cx| match event {
                FindBarEvent::Closed => this.close_find(window, cx),
            },
        );
        self.find_bar = Some(OpenFind { view, _sub: sub });
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_bar.take().is_some() {
            if let Some(editor) = &self.editor {
                editor.update(cx, |e, cx| e.clear_search_matches(cx));
            }
            self.focus_editor_or_root(window, cx);
            cx.notify();
        }
    }

    // ---- git panel ---------------------------------------------------------------------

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

    fn open_relative_note(&mut self, rel: &Path, cx: &mut Context<Self>) {
        let Some(vault) = &self.vault else {
            return;
        };
        let full = vault.root().join(rel);
        if let Ok(notes) = vault.list_notes()
            && let Some(note) = notes.into_iter().find(|n| n.path == full)
        {
            self.select_note(note, cx);
        }
    }

    // ---- emoji -------------------------------------------------------------------------

    /// Opens the emoji picker for `target`, anchored at `at` (or the editor caret when inserting).
    fn open_emoji_picker(
        &mut self,
        target: PickerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_emoji_picker_at(target, None, window, cx);
    }

    fn open_emoji_picker_at(
        &mut self,
        target: PickerTarget,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(target, PickerTarget::Insert) && self.editor.is_none() {
            return;
        }
        let anchor = at
            .map(|p| gpui::Bounds::new(p, gpui::size(px(1.0), px(1.0))))
            .or_else(|| {
                self.menu
                    .as_ref()
                    .map(|(_, p)| gpui::Bounds::new(*p, gpui::size(px(1.0), px(1.0))))
            })
            .or_else(|| {
                self.folder_menu
                    .as_ref()
                    .map(|(_, p)| gpui::Bounds::new(*p, gpui::size(px(1.0), px(1.0))))
            })
            .or_else(|| self.editor.as_ref().and_then(|e| e.read(cx).caret_anchor()));
        self.menu = None;
        self.folder_menu = None;
        let recent = self
            .config_path
            .as_deref()
            .map(|p| Config::load_from(p).recent_emoji)
            .unwrap_or_default();
        let has_icon = match &target {
            PickerTarget::Icon(note) => self.note_icons.contains_key(&note.path),
            PickerTarget::FolderIcon(folder) => self.note_icons.contains_key(folder),
            PickerTarget::CalloutIcon(start) => self
                .editor
                .as_ref()
                .and_then(|e| e.read(cx).callout_header_at(*start))
                .is_some_and(|h| h.icon.is_some()),
            PickerTarget::Insert => false,
        };
        let view = cx.new(|cx| EmojiPicker::new(recent, has_icon, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, event: &PickerEvent, window, cx| {
            this.on_picker_event(event, window, cx)
        });
        self.emoji_picker = Some(OpenPicker {
            view,
            target,
            anchor,
            _sub: sub,
        });
        cx.notify();
    }

    fn on_picker_event(
        &mut self,
        event: &PickerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.emoji_picker.take() else {
            return;
        };
        let chosen = match event {
            PickerEvent::Picked(emoji) => Some(Some(emoji.clone())),
            PickerEvent::Removed => Some(None),
            PickerEvent::Closed => None,
        };
        match (picker.target, chosen) {
            (PickerTarget::Insert, Some(Some(emoji))) => {
                self.remember(|c| c.push_recent_emoji(&emoji));
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.insert_text(&emoji, cx));
                }
            }
            (PickerTarget::Icon(note), Some(icon)) => {
                if let Some(emoji) = &icon {
                    self.remember(|c| c.push_recent_emoji(emoji));
                }
                self.set_path_icon(note.path, icon, cx);
            }
            (PickerTarget::FolderIcon(folder), Some(icon)) => {
                if let Some(emoji) = &icon {
                    self.remember(|c| c.push_recent_emoji(emoji));
                }
                self.set_path_icon(folder, icon, cx);
            }
            (PickerTarget::CalloutIcon(start), Some(icon)) => {
                if let Some(emoji) = &icon {
                    self.remember(|c| c.push_recent_emoji(emoji));
                }
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| {
                        e.update_callout(
                            start,
                            diana_core::callout::CalloutUpdate {
                                icon: Some(icon),
                                ..Default::default()
                            },
                            cx,
                        );
                    });
                }
            }
            _ => {}
        }
        // the focus goes back to the note
        if let Some(editor) = &self.editor {
            editor.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn set_path_icon(&mut self, path: PathBuf, icon: Option<String>, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let Some(rel) = VaultDb::rel_key(vault.root(), &path) else {
            return;
        };
        let db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let db = match db {
                        Some(db) => db,
                        None => VaultDb::open(vault.root())?,
                    };
                    db.set_icon(&rel, icon.as_deref())?;
                    Ok::<_, diana_core::DbError>((db, icon))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((db, icon)) => {
                        this.db = Some(db);
                        match icon {
                            Some(icon) => {
                                this.note_icons.insert(path, icon);
                            }
                            None => {
                                this.note_icons.remove(&path);
                            }
                        }
                    }
                    Err(e) => {
                        this.status = Some(message("save_icon_failed", &[("error", &e)]).into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_emoji_picker(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const GAP: f32 = 4.0;
        const MARGIN: f32 = 8.0;
        let picker = self.emoji_picker.as_ref()?;
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let (x, y, dy) = if let Some(anchor) = picker.anchor {
            let (top, bottom) = (f32::from(anchor.top()), f32::from(anchor.bottom()));
            let below = bottom + GAP;
            let (y, dy) = if below + crate::emoji_picker::HEIGHT + MARGIN > view_h
                && top - GAP - crate::emoji_picker::HEIGHT >= MARGIN
            {
                (top - GAP - crate::emoji_picker::HEIGHT, 6.0)
            } else {
                (
                    below.min((view_h - crate::emoji_picker::HEIGHT - MARGIN).max(MARGIN)),
                    -6.0,
                )
            };
            let x = f32::from(anchor.left())
                .min((view_w - crate::emoji_picker::WIDTH - MARGIN).max(MARGIN))
                .max(MARGIN);
            (x, y, dy)
        } else {
            (
                ((view_w - crate::emoji_picker::WIDTH) * 0.5).max(MARGIN),
                ((view_h - crate::emoji_picker::HEIGHT) * 0.5).max(MARGIN),
                6.0,
            )
        };
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.emoji_picker = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                // transparent backdrop consistent with other menus: clicking outside closes it
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(picker.view.clone()),
                    "emoji-picker-pop",
                    px(x),
                    px(y),
                    px(0.0),
                    px(dy),
                )),
        )
    }

    fn commit_delete(&mut self, cx: &mut Context<Self>) {
        let (Some(vault), Some(note)) = (self.vault.clone(), self.delete.take()) else {
            return;
        };
        let open = self.is_open(&note);
        if open && self.save == SaveState::Saving {
            self.status = Some(tr("saving_delete").into());
            cx.notify();
            return;
        }
        // an autosave must not recreate or trip over the file while it is being removed
        self.save_timer = None;
        let db = self.db.clone();
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.trash_note(&target)?;
                    if let (Some(db), Some(rel)) =
                        (db, VaultDb::rel_key(vault.root(), &target.path))
                    {
                        let _ = db.remove_note(&rel);
                    }
                    Ok::<_, VaultError>(())
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.note_icons.remove(&note.path);
                        if open {
                            this.close_note(cx);
                        } else {
                            this.reload(cx);
                        }
                    }
                    Err(e) => {
                        this.status = Some(
                            message("trash_note_failed", &[("name", &note.title), ("error", &e)])
                                .into(),
                        );
                        if open
                            && this
                                .editor
                                .as_ref()
                                .is_some_and(|e| e.read(cx).doc().is_modified())
                        {
                            this.schedule_save(cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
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

    fn on_link_suggest_changed(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            self.link_menu = None;
            return;
        };
        let trigger = editor.read(cx).link_trigger().cloned();
        let Some(trigger) = trigger else {
            self.link_menu = None;
            editor.update(cx, |e, _| e.set_link_suggest_active(false));
            cx.notify();
            return;
        };
        let (note_q_raw, anchor_q_raw, _) = trigger.parsed_query();
        let note_q = note_q_raw.trim().to_lowercase();
        let anchor_q = anchor_q_raw.map(|a| a.trim().to_lowercase());
        let current_path = self.editor_note.as_ref().map(|n| n.path.as_path());
        let root = self.vault.as_ref().map(|v| v.root());
        let notes = self
            .tree
            .as_ref()
            .map(diana_core::Folder::all_notes)
            .unwrap_or_default();

        let matches: Vec<LinkCandidate> = if let Some(aq) = anchor_q {
            if note_q.is_empty() {
                // `[[#heading` — complete headings in the currently open note.
                let text = editor.read(cx).doc().text();
                headings(text)
                    .into_iter()
                    .filter(|h| aq.is_empty() || h.text.to_lowercase().contains(&aq))
                    .take(10)
                    .map(|h| LinkCandidate::Heading {
                        note: None,
                        slug: diana_core::link::heading_slug(&h.text),
                        heading: h.text,
                    })
                    .collect()
            } else {
                // `[[note#heading` — find best matching note and complete its headings.
                let matched_note = notes
                    .iter()
                    .filter(|n| current_path.is_none_or(|p| p != n.path))
                    .find(|n| n.title.to_lowercase() == note_q)
                    .or_else(|| {
                        notes
                            .iter()
                            .filter(|n| current_path.is_none_or(|p| p != n.path))
                            .find(|n| n.title.to_lowercase().starts_with(&note_q))
                    })
                    .or_else(|| {
                        notes
                            .iter()
                            .filter(|n| current_path.is_none_or(|p| p != n.path))
                            .find(|n| n.title.to_lowercase().contains(&note_q))
                    })
                    .cloned();
                if let Some(target_note) = matched_note {
                    let text =
                        diana_core::search::read_note_text(&target_note.path).unwrap_or_default();
                    headings(&text)
                        .into_iter()
                        .filter(|h| aq.is_empty() || h.text.to_lowercase().contains(&aq))
                        .take(10)
                        .map(|h| LinkCandidate::Heading {
                            note: Some(target_note.clone()),
                            slug: diana_core::link::heading_slug(&h.text),
                            heading: h.text,
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            }
        } else {
            let mut ranked: Vec<(u8, Note)> = Vec::new();
            let mut exact_title_exists = false;
            for note in notes {
                if current_path.is_some_and(|p| p == note.path) {
                    continue;
                }
                let rel = root
                    .and_then(|r| note.path.strip_prefix(r).ok())
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| note.title.clone());
                let title_lower = note.title.to_lowercase();
                let rel_lower = rel.to_lowercase();
                if !note_q.is_empty() && title_lower == note_q {
                    exact_title_exists = true;
                }
                let rank = if note_q.is_empty() || title_lower.starts_with(&note_q) {
                    0
                } else if title_lower.contains(&note_q) {
                    1
                } else if rel_lower.contains(&note_q) {
                    2
                } else {
                    continue;
                };
                ranked.push((rank, note.clone()));
            }
            ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.title.cmp(&b.1.title)));
            let mut out: Vec<LinkCandidate> = ranked
                .into_iter()
                .take(10)
                .map(|(_, n)| LinkCandidate::Note(n))
                .collect();
            let raw_title = note_q_raw.trim();
            if trigger.kind == diana_core::link::LinkTriggerKind::DoubleBracket
                && !raw_title.is_empty()
                && !exact_title_exists
                && !raw_title.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            {
                out.push(LinkCandidate::CreateNote {
                    title: raw_title.to_owned(),
                });
            }
            out
        };

        if matches.is_empty() {
            self.link_menu = None;
            editor.update(cx, |e, _| e.set_link_suggest_active(false));
        } else {
            let selected = self
                .link_menu
                .as_ref()
                .map_or(0, |m| m.selected.min(matches.len() - 1));
            self.link_menu = Some(OpenLinkMenu { matches, selected });
            editor.update(cx, |e, _| e.set_link_suggest_active(true));
        }
        cx.notify();
    }

    fn on_link_suggest_key(&mut self, key: SlashKey, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.link_menu else {
            return;
        };
        if menu.matches.is_empty() {
            return;
        }
        let len = menu.matches.len();
        match key {
            SlashKey::Up => {
                menu.selected = if menu.selected == 0 {
                    len - 1
                } else {
                    menu.selected - 1
                };
                cx.notify();
            }
            SlashKey::Down => {
                menu.selected = (menu.selected + 1) % len;
                cx.notify();
            }
            SlashKey::Accept => {
                let idx = menu.selected;
                self.accept_link_completion(idx, cx);
            }
            SlashKey::Close => {
                self.link_menu = None;
                cx.notify();
            }
        }
    }

    fn accept_link_completion(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(candidate) = self
            .link_menu
            .as_ref()
            .and_then(|m| m.matches.get(index))
            .cloned()
        else {
            return;
        };
        let (Some(editor), Some(current)) = (self.editor.clone(), self.editor_note.clone()) else {
            return;
        };
        let Some(from_dir) = current.path.parent() else {
            return;
        };
        self.link_menu = None;
        match candidate {
            LinkCandidate::Note(target) => {
                let Some(rel_path) = diana_core::link::relative_note_link(from_dir, &target.path)
                else {
                    return;
                };
                editor.update(cx, |e, cx| {
                    e.apply_link_completion(&target.title, &rel_path, cx);
                });
            }
            LinkCandidate::Heading {
                note,
                heading,
                slug,
            } => {
                let rel_path = match note {
                    Some(target) => {
                        let Some(rel) =
                            diana_core::link::relative_note_link(from_dir, &target.path)
                        else {
                            return;
                        };
                        rel
                    }
                    None => String::new(),
                };
                editor.update(cx, |e, cx| {
                    e.apply_link_completion_with_anchor(&heading, &rel_path, Some(&slug), cx);
                });
            }
            LinkCandidate::CreateNote { title } => {
                let Some(vault) = self.vault.clone() else {
                    return;
                };
                let new_path = from_dir.join(format!("{title}.md"));
                let content = format!("# {title}\n\n");
                let new_note = Note {
                    path: new_path.clone(),
                    title: title.clone(),
                };
                if vault.write(&new_note, &content).is_ok()
                    && let Some(rel_path) =
                        diana_core::link::relative_note_link(from_dir, &new_path)
                {
                    editor.update(cx, |e, cx| {
                        e.apply_link_completion(&title, &rel_path, cx);
                    });
                    self.reload(cx);
                }
            }
        }
        cx.notify();
    }

    fn render_link_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const WIDTH: f32 = 280.0;
        const ROW_H: f32 = 34.0;
        const GAP: f32 = 4.0;
        const MARGIN: f32 = 8.0;

        let menu = self.link_menu.as_ref()?;
        if menu.matches.is_empty() || self.overlay_open() {
            return None;
        }
        let editor = self.editor.as_ref()?;
        if !editor.read(cx).focus_handle(cx).is_focused(window) {
            return None;
        }
        let anchor = editor.read(cx).link_anchor()?;
        let height = (menu.matches.len() as f32 * ROW_H + 12.0).min(280.0);
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let below = f32::from(anchor.bottom()) + GAP;
        let above = f32::from(anchor.top()) - GAP - height;
        let (y, dy) = if below + height + MARGIN <= view_h || above < MARGIN {
            (below.min(view_h - height - MARGIN).max(MARGIN), -5.0)
        } else {
            (above, 5.0)
        };
        let x = f32::from(anchor.left())
            .min(view_w - WIDTH - MARGIN)
            .max(MARGIN);

        let t = cx.theme();
        let (hover, radius, fg, muted) = (t.list_hover, t.radius, t.foreground, t.muted_foreground);
        let root = self.vault.as_ref().map(|v| v.root().to_path_buf());
        let selected = menu.selected;

        let rows = menu.matches.iter().enumerate().map(|(ix, candidate)| {
            let is_sel = ix == selected;
            let (row_icon, primary_text, subtitle): (gpui::AnyElement, String, Option<String>) =
                match candidate {
                    LinkCandidate::Note(note) => {
                        let folder_hint = root
                            .as_ref()
                            .and_then(|r| note.path.parent()?.strip_prefix(r).ok())
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .filter(|s| !s.is_empty());
                        let row_icon = match self.note_icons.get(&note.path).cloned() {
                            Some(emoji) => emoji_icon_sized(emoji, 14.0, window.scale_factor(), cx),
                            None => Icon::new(IconName::FileText)
                                .size_3p5()
                                .text_color(muted)
                                .into_any_element(),
                        };
                        (row_icon, note.title.clone(), folder_hint)
                    }
                    LinkCandidate::Heading { note, heading, .. } => {
                        let sub = note.as_ref().map(|n| n.title.clone());
                        let row_icon = Icon::new(IconName::Heading)
                            .size_3p5()
                            .text_color(muted)
                            .into_any_element();
                        (row_icon, heading.clone(), sub)
                    }
                    LinkCandidate::CreateNote { title } => {
                        let row_icon = Icon::new(IconName::Plus)
                            .size_3p5()
                            .text_color(t.primary)
                            .into_any_element();
                        (
                            row_icon,
                            message("link_create_note", &[("title", title)]),
                            None,
                        )
                    }
                };
            h_flex()
                .id(("link-suggest-row", ix))
                .h(px(ROW_H))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(radius)
                .cursor_pointer()
                .when(is_sel, |d| d.bg(hover))
                .hover(move |d| d.bg(hover))
                .child(row_icon)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(fg)
                                .child(primary_text),
                        )
                        .when_some(subtitle, |d, sub| {
                            d.child(div().truncate().text_xs().text_color(muted).child(sub))
                        }),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.accept_link_completion(ix, cx);
                }))
        });

        Some(crate::popover::pop_in_at(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(WIDTH))
                .max_h(px(280.0))
                .child(crate::popover::surface(v_flex().p_1p5().children(rows), cx)),
            "link-menu-pop",
            px(x),
            px(y),
            px(0.0),
            px(dy),
        ))
    }

    /// The editor says the menu opened, changed its query or closed.
    fn on_slash_changed(&mut self, cx: &mut Context<Self>) {
        let state = self
            .editor
            .as_ref()
            .and_then(|e| e.read(cx).slash().cloned());
        let Some(state) = state else {
            self.slash_menu = None;
            cx.notify();
            return;
        };
        if self.slash_menu.is_none()
            && let Some(editor) = &self.editor
        {
            let focus = editor.focus_handle(cx);
            let view = cx.new(|cx| SlashMenu::new(focus, cx));
            let sub = cx.subscribe(&view, |this, _, event: &SlashMenuEvent, cx| {
                let SlashMenuEvent::Picked(action) = event;
                this.on_slash_picked(*action, cx)
            });
            self.slash_menu = Some(OpenSlash { view, _sub: sub });
        }
        if let Some(menu) = &self.slash_menu {
            menu.view.update(cx, |v, cx| v.set(&state, cx));
        }
        cx.notify();
    }

    /// A key the open menu took from the editor.
    fn on_slash_key(&mut self, key: SlashKey, cx: &mut Context<Self>) {
        let Some(menu) = &self.slash_menu else {
            return;
        };
        match key {
            SlashKey::Up => menu.view.update(cx, |v, cx| v.step(false, cx)),
            SlashKey::Down => menu.view.update(cx, |v, cx| v.step(true, cx)),
            SlashKey::Accept => menu.view.update(cx, |v, cx| v.accept(cx)),
            // the editor has closed it already and told us
            SlashKey::Close => {}
        }
    }

    fn on_slash_picked(&mut self, action: SlashAction, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let done = editor.update(cx, |e, cx| e.run_slash(action, cx));
        if done {
            match action {
                SlashAction::Emoji => self.pending_emoji = true,
                SlashAction::Properties => self.pending_properties = true,
                SlashAction::Attachment => self.pending_attachment = true,
                _ => {}
            }
        }
        cx.notify();
    }

    /// The menu under the `/`, flipped above it near the bottom of the window and kept inside
    /// the window at the sides. Hidden while something covers the note or the note has lost the
    /// focus (it shows again if the focus returns while the `/` is still there).
    fn render_slash_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const GAP: f32 = 4.0;
        const MARGIN: f32 = 8.0;
        let open = self.slash_menu.as_ref()?;
        let editor = self.editor.as_ref()?;
        if self.overlay_open() || !editor.focus_handle(cx).is_focused(window) {
            return None;
        }
        let anchor = editor.read(cx).slash_anchor()?;
        let height = {
            let menu = open.view.read(cx);
            if menu.is_empty() {
                return None;
            }
            menu.height()
        };
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let (top, bottom) = (f32::from(anchor.top()), f32::from(anchor.bottom()));
        let below = bottom + GAP;
        let (y, dy) = if below + height + MARGIN > view_h && top - GAP - height >= MARGIN {
            (top - GAP - height, 5.0)
        } else {
            (below, -5.0)
        };
        let x = f32::from(anchor.left())
            .min(view_w - slash_menu::WIDTH - MARGIN)
            .max(MARGIN);
        Some(crate::popover::pop_in_at(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .child(open.view.clone()),
            "slash-menu-pop",
            px(x),
            px(y),
            px(0.0),
            px(dy),
        ))
    }

    /// Notion-style horizontal formatting menu anchored above (or below near the top edge) a
    /// non-empty Live-mode selection. Never steals focus from the editor.
    fn render_selection_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const MENU_HEIGHT: f32 = 36.0;
        const MENU_EST_WIDTH: f32 = 312.0;
        const GAP: f32 = 8.0;
        const MARGIN: f32 = 8.0;
        let editor = self.editor.as_ref()?;
        if self.view != ViewMode::Live
            || self.overlay_open()
            || self.slash_menu.is_some()
            || !editor.focus_handle(cx).is_focused(window)
        {
            return None;
        }
        let anchor = editor.read(cx).selection_anchor()?;
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let top_min = HEADER_HEIGHT + MARGIN;
        let above = f32::from(anchor.top()) - GAP - MENU_HEIGHT;
        let below = f32::from(anchor.bottom()) + GAP;
        let (y, dy) = if above >= top_min {
            (above, 5.0)
        } else if below + MENU_HEIGHT + MARGIN <= view_h {
            (below, -5.0)
        } else {
            (top_min, -5.0)
        };
        let center_x = f32::from(anchor.left()) + f32::from(anchor.size.width) * 0.5;
        let x = (center_x - MENU_EST_WIDTH * 0.5)
            .min(view_w - MENU_EST_WIDTH - MARGIN)
            .max(MARGIN);

        let t = cx.theme();
        let hover_bg = t.list_hover;
        let sep_color = t.border;
        let fmt_item = |id: &'static str, icon_name: IconName, format: Format| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.0))
                .h(px(26.0))
                .rounded(px(crate::popover::ITEM_RADIUS))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(icon(icon_name))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.apply_format(format, window, cx);
                    }),
                )
        };
        let divider = || div().w(px(1.0)).h(px(16.0)).mx_1().bg(sep_color);

        let bar = crate::popover::surface(
            h_flex()
                .id("selection-menu")
                .h(px(MENU_HEIGHT))
                .px_1()
                .gap_0p5()
                .items_center()
                .occlude(),
            cx,
        )
        .child(fmt_item("sel-bold", IconName::Bold, Format::Bold))
        .child(fmt_item("sel-italic", IconName::Italic, Format::Italic))
        .child(fmt_item(
            "sel-strike",
            IconName::Strikethrough,
            Format::Strike,
        ))
        .child(fmt_item(
            "sel-highlight",
            IconName::Highlighter,
            Format::Highlight,
        ))
        .child(fmt_item("sel-code", IconName::Code, Format::Code))
        .child(fmt_item("sel-link", IconName::Link, Format::Link))
        .child(divider())
        .child(fmt_item("sel-heading", IconName::Heading, Format::Heading))
        .child(fmt_item("sel-list", IconName::List, Format::List))
        .child(fmt_item("sel-task", IconName::ListChecks, Format::Task));

        Some(crate::popover::pop_in_at(
            div().absolute().left(px(x)).top(px(y)).child(bar),
            "selection-menu-pop",
            px(x),
            px(y),
            px(0.0),
            px(dy),
        ))
    }

    // ---- saving ------------------------------------------------------------------------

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

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
    }

    /// Saves now instead of waiting for the autosave delay.
    fn flush_save(&mut self, cx: &mut Context<Self>) {
        self.save_timer = None;
        self.save_now(cx);
    }

    fn resume_git(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &self.git_panel
            && self.save != SaveState::Saving
        {
            let ok = self.save == SaveState::Saved
                && self
                    .editor
                    .as_ref()
                    .is_none_or(|e| !e.read(cx).doc().is_modified());
            panel.view.update(cx, |panel, cx| panel.saved(ok, cx));
        }
    }

    fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save_timer = None;
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        if matches!(self.save, SaveState::Saving | SaveState::Conflict) {
            return;
        }
        let (text, bytes, hash) = {
            let doc = editor.read(cx).doc();
            if !doc.is_modified() {
                self.save = SaveState::Saved;
                cx.notify();
                return;
            }
            (doc.text().to_owned(), doc.to_bytes(), doc.disk_hash())
        };
        self.save = SaveState::Saving;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (written, target) = (bytes.clone(), note.clone());
            let result = cx
                .background_executor()
                .spawn(async move { vault.write_checked(&target, &written, hash) })
                .await;
            this.update(cx, |this, cx| {
                this.finish_save(editor, note, text, bytes, result, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_save(
        &mut self,
        editor: Entity<Editor>,
        note: Note,
        text: String,
        bytes: Vec<u8>,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        let current = self.editor.as_ref() == Some(&editor);
        match result {
            Ok(hash) => {
                self.refresh_tags_of(vec![note.path.clone()], cx);
                editor.update(cx, |e, _| e.doc_mut().mark_saved(text, &bytes, hash));
                self.close_warned = false;
                self.pet.update(cx, |p, cx| p.on_celebrate(cx));
                if current {
                    let modified = editor.read(cx).doc().is_modified();
                    self.save = SaveState::after_write(modified);
                    if modified {
                        self.schedule_save(cx);
                    }
                }
                if let Some(next) = self.pending_select.take() {
                    self.select_note(next, cx);
                }
            }
            Err(VaultError::Conflict(_)) => {
                self.pending_select = None;
                if current {
                    self.save = SaveState::Conflict;
                    self.dialog = Some(ConflictDialog::Changed);
                }
            }
            Err(e) => {
                self.pending_select = None;
                let message = message("save_note_failed", &[("name", &note.title), ("error", &e)]);
                if current {
                    self.save = SaveState::Failed(message.clone());
                }
                self.status = Some(message.into());
            }
        }
        self.resume_git(cx);
        cx.notify();
    }

    /// Called when the window is asked to close. Saves first (a single small write on the UI
    /// thread is acceptable while quitting). When that fails the first close is refused with a
    /// message; closing again discards the edits.
    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return true;
        };
        let (bytes, hash) = {
            let doc = editor.read(cx).doc();
            if !doc.is_modified() {
                return true;
            }
            (doc.to_bytes(), doc.disk_hash())
        };
        if self.close_warned {
            return true;
        }
        if self.save == SaveState::Saving {
            // the autosave in flight changes the file under our feet; a second write now would
            // look like an outside change. It finishes in moments: close again then.
            self.status = Some(tr("saving_close").into());
            cx.notify();
            return false;
        }
        match vault.write_checked(&note, &bytes, hash) {
            Ok(_) => true,
            Err(e) => {
                self.close_warned = true;
                self.save = match e {
                    VaultError::Conflict(_) => {
                        self.dialog = Some(ConflictDialog::Changed);
                        SaveState::Conflict
                    }
                    _ => SaveState::Failed(e.to_string()),
                };
                self.status = Some(message("close_unsaved", &[("name", &note.title)]).into());
                cx.notify();
                false
            }
        }
    }

    // ---- changes made outside Diana ----------------------------------------------------

    /// Compares the file on disk with what the editor was loaded from.
    /// Starts reacting to changes made outside the app (from now on, and for every vault opened
    /// later). Tests leave it off: there is no point in a real file watcher there.
    pub fn enable_watching(&mut self, cx: &mut Context<Self>) {
        self.watching = true;
        self.start_watching(cx);
    }

    /// Watches the vault's folder (replacing a watch on the previous one).
    fn start_watching(&mut self, cx: &mut Context<Self>) {
        self.watch_task = None;
        self.watcher = None;
        let Some(vault) = &self.vault else {
            return;
        };
        match VaultWatcher::start(vault.root()) {
            Ok(watcher) => self.watcher = Some(watcher),
            Err(e) => {
                self.status = Some(message("watch_failed", &[("error", &e)]).into());
                return;
            }
        }
        self.watch_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH_TICK).await;
                let alive = this.update(cx, |this, cx| {
                    if let Some(changes) = this.watcher.as_ref().and_then(VaultWatcher::take) {
                        this.apply_changes(changes, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    // ---- tags --------------------------------------------------------------------------

    /// Brings the tag index in line with the notes in the tree: the notes it has not read yet are
    /// read (off the UI thread), the ones that are gone are forgotten.
    fn refresh_tag_index(&mut self, cx: &mut Context<Self>) {
        self.queue_tags(true, Vec::new(), cx);
    }

    /// Reads the notes at `paths` again for the tag index (they were saved or changed outside).
    fn refresh_tags_of(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.queue_tags(false, paths, cx);
    }

    fn refresh_backlinks(&mut self, cx: &mut Context<Self>) {
        let (Some(db), Some(note)) = (self.db.clone(), self.editor_note.as_ref()) else {
            return;
        };
        let path = note.path.clone();
        self.backlink_query = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { db.backlinks_for(&path) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(entries) => this.backlinks = entries,
                    Err(error) => this.status = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Asks for the tag index to be brought up to date: `sync` lists the tree's notes again,
    /// `files` are read again. One background task does the work, in batches, so two requests
    /// never overwrite each other's result.
    fn queue_tags(&mut self, sync: bool, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.tag_sync |= sync;
        self.tag_files.extend(files);
        if self.tag_task.is_some() {
            return;
        }
        self.tag_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let work = this.update(cx, |this, _| {
                    let sync = std::mem::take(&mut this.tag_sync);
                    let files = std::mem::take(&mut this.tag_files);
                    if !sync && files.is_empty() {
                        this.tag_task = None;
                        return None;
                    }
                    let notes = sync
                        .then(|| this.tree.as_ref().map(Folder::all_notes))
                        .flatten();
                    let root = this.vault.as_ref().map(|v| v.root().to_path_buf());
                    let files: Vec<_> = files.into_iter().collect();
                    Some((this.tag_index.clone(), this.db.clone(), root, notes, files))
                });
                let Ok(Some((mut index, db, root, notes, files))) = work else {
                    break;
                };
                let (index, link_result) = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(notes) = &notes {
                            index.sync(notes);
                        }
                        for file in &files {
                            index.refresh_file(file);
                        }
                        let link_result = (|| {
                            if let Some(db) = db {
                                if let Some(notes) = notes {
                                    db.sync_note_links(&notes)?;
                                }
                                db.refresh_note_links(&files)?;
                            }
                            Ok::<_, diana_core::DbError>(())
                        })();
                        (index, link_result)
                    })
                    .await;
                let applied = this.update(cx, |this, cx| {
                    if this.vault.as_ref().map(Vault::root) != root.as_deref() {
                        return;
                    }
                    this.tag_index = index;
                    if let Err(error) = link_result {
                        this.status = Some(error.to_string().into());
                    }
                    this.refresh_backlinks(cx);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        }));
    }

    /// Images or attachments were pasted or dropped on the open note: store them in the `assets`
    /// folder next to it (off the UI thread) and insert their Markdown at the caret.
    fn on_images(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let sources = editor.update(cx, |e, _| e.take_images());
        self.store_and_insert_attachments(sources, cx);
    }

    fn store_and_insert_attachments(
        &mut self,
        sources: Vec<attachment::ImageSource>,
        cx: &mut Context<Self>,
    ) {
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        let Some(dir) = note.path.parent().map(Path::to_path_buf) else {
            return;
        };
        if sources.is_empty() {
            return;
        }
        let root = vault.root().to_path_buf();
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { attachment::store_all(&root, &dir, &sources) })
                .await;
            this.update(cx, |this, cx| {
                let mut lines = Vec::new();
                let mut problems = Vec::new();
                for result in results {
                    match result {
                        Ok(stored) => lines.push(stored.markdown()),
                        Err(e) => problems.push(e.to_string()),
                    }
                }
                if !lines.is_empty() {
                    if this.editor.as_ref() == Some(&editor) {
                        editor.update(cx, |e, cx| e.insert_attachments(&lines, cx));
                    } else {
                        problems.push(tr("note_closed_before_insert").to_owned());
                    }
                }
                if !problems.is_empty() {
                    this.status = Some(problems.join("; ").into());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens a file picker to copy one or more attachments into `assets/` and insert links at
    /// the caret (`![alt](...)` for images, `[name](...)` for other files).
    fn pick_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            self.status = Some(tr("drop_open_note").into());
            cx.notify();
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("attach_file").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let sources: Vec<_> = paths
                .into_iter()
                .filter(|p| !p.is_dir())
                .map(attachment::ImageSource::File)
                .collect();
            if sources.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                this.store_and_insert_attachments(sources, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Files were dropped on the note area. Regular files are copied into `assets/` next to the
    /// note and linked at the drop position; directories are refused with a message.
    fn on_files_dropped(
        &mut self,
        files: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let regular = files.paths().iter().filter(|p| !p.is_dir()).count();
        let Some(editor) = self.editor.clone().filter(|_| regular > 0) else {
            self.status = Some(if self.editor.is_none() {
                tr("drop_open_note").into()
            } else {
                tr("drop_types").into()
            });
            cx.notify();
            return;
        };
        editor.update(cx, |e, cx| e.drop_files(files, window, cx));
    }

    /// A picture was clicked in the open note: it is shown large over the window, with all loaded
    /// pictures of the note available for previous/next navigation.
    fn on_image_click(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if let Some(image) = editor.update(cx, |e, _| e.take_enlarged()) {
            let gallery = editor.read(cx).enlarged_gallery();
            let (images, index) = match gallery
                .iter()
                .position(|item| std::sync::Arc::ptr_eq(&item.data, &image.data))
            {
                Some(idx) => (gallery, idx),
                None => (vec![image], 0),
            };
            self.lightbox = Some(Lightbox {
                images,
                index,
                zoom: 1.0,
                zoom_visual: 1.0,
                pan: (0.0, 0.0),
                pan_visual: (0.0, 0.0),
                switch_seq: 0,
                switch_dir: 1.0,
                drag: None,
                focus: cx.focus_handle(),
            });
            self.pending_lightbox_focus = true;
            cx.notify();
        }
    }

    fn close_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            self.focus_editor_or_root(window, cx);
            cx.notify();
        }
    }

    /// The picture, as large as fits in the window (scalable via wheel/buttons, pannable by
    /// dragging, and navigable across all pictures in the note), over a dimmed backdrop.
    fn render_lightbox(&self, window: &Window, cx: &Context<Self>) -> Option<impl IntoElement> {
        let lightbox = self.lightbox.as_ref()?;
        let current = lightbox.current();
        let view = window.viewport_size();
        let (w, h) = current.size;
        let room = (f32::from(view.width) * 0.90, f32::from(view.height) * 0.80);
        let fit_scale = if w > 0.0 && h > 0.0 {
            (room.0 / w).min(room.1 / h).min(1.0)
        } else {
            1.0
        };
        let scale = fit_scale * lightbox.zoom_visual;
        let alt = current.alt.clone();
        let total = lightbox.images.len();
        let idx = lightbox.index;
        let zoom_pct = (lightbox.zoom * 100.0).round() as i32;
        let (pan_x, pan_y) = lightbox.pan_visual;
        let dragging = lightbox.drag.is_some();
        let switch_seq = lightbox.switch_seq;
        let switch_dir = lightbox.switch_dir;
        let t = cx.theme();

        let content = img(current.data.clone())
            .w(px(w * scale))
            .h(px(h * scale))
            .rounded(px(6.0));
        let inner = if current.surface {
            div()
                .p_4()
                .rounded(px(8.0))
                .bg(t.background)
                .border_1()
                .border_color(t.border)
                .child(content)
                .into_any_element()
        } else {
            content.into_any_element()
        };
        let inner = if switch_seq > 0 {
            div()
                .relative()
                .child(inner)
                .with_animation(
                    ("lightbox-switch", switch_seq),
                    Animation::new(Duration::from_millis(160))
                        .with_easing(crate::popover::ease_out_cubic),
                    move |el, delta| {
                        el.left(px(18.0 * switch_dir * (1.0 - delta)))
                            .opacity(0.35 + 0.65 * delta)
                    },
                )
                .into_any_element()
        } else {
            inner
        };
        let frame = div()
            .id("lightbox-image-frame")
            .relative()
            .left(px(pan_x))
            .top(px(pan_y))
            .when(dragging, |d| d.cursor_grabbing())
            .when(!dragging, |d| d.cursor_grab())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let mut animate = false;
                    if let Some(lb) = &mut this.lightbox {
                        if e.click_count >= 2 {
                            lb.reset_view();
                            animate = true;
                        } else {
                            lb.pan = lb.pan_visual;
                            lb.drag = Some((e.position, lb.pan));
                        }
                        cx.notify();
                    }
                    if animate {
                        this.kick_animation(window, cx);
                    }
                }),
            )
            .child(inner);

        let nav_btn = |id: &'static str, icon: IconName, delta: isize| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(40.0))
                .rounded_full()
                .bg(gpui::black().opacity(0.45))
                .text_color(gpui::white().opacity(0.9))
                .cursor_pointer()
                .hover(|d| d.bg(gpui::black().opacity(0.7)))
                .child(Icon::new(icon).size_5())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(lb) = &mut this.lightbox {
                        lb.step(delta);
                        cx.notify();
                    }
                }))
        };

        let controls = h_flex()
            .id("lightbox-controls")
            .items_center()
            .gap_1()
            .px_2p5()
            .py_1()
            .rounded_full()
            .bg(gpui::black().opacity(0.62))
            .border_1()
            .border_color(gpui::white().opacity(0.14))
            .text_color(gpui::white().opacity(0.9))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new("lightbox-zoom-out")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Minus)
                    .text_color(gpui::white().opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(lb) = &mut this.lightbox {
                            lb.zoom_by(1.0 / 1.25);
                            this.kick_animation(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("lightbox-zoom-reset")
                    .ghost()
                    .xsmall()
                    .label(format!("{zoom_pct}%"))
                    .text_color(gpui::white().opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(lb) = &mut this.lightbox {
                            lb.reset_view();
                            this.kick_animation(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("lightbox-zoom-in")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .text_color(gpui::white().opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(lb) = &mut this.lightbox {
                            lb.zoom_by(1.25);
                            this.kick_animation(window, cx);
                        }
                    })),
            )
            .when(total > 1, |d| {
                d.child(
                    div()
                        .mx_1()
                        .h(px(12.0))
                        .w(px(1.0))
                        .bg(gpui::white().opacity(0.22)),
                )
                .child(
                    div()
                        .px_1()
                        .text_xs()
                        .text_color(gpui::white().opacity(0.8))
                        .child(format!("{} / {total}", idx + 1)),
                )
            });

        Some(crate::popover::backdrop_fade_in(
            div()
                .id("lightbox")
                .absolute()
                .inset_0()
                .overflow_hidden()
                .occlude()
                .track_focus(&lightbox.focus)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                    match e.keystroke.key.as_str() {
                        "escape" => this.close_lightbox(window, cx),
                        "left" => {
                            if let Some(lb) = &mut this.lightbox {
                                lb.step(-1);
                                cx.notify();
                            }
                        }
                        "right" => {
                            if let Some(lb) = &mut this.lightbox {
                                lb.step(1);
                                cx.notify();
                            }
                        }
                        "+" | "=" => {
                            if let Some(lb) = &mut this.lightbox {
                                lb.zoom_by(1.25);
                                this.kick_animation(window, cx);
                            }
                        }
                        "-" => {
                            if let Some(lb) = &mut this.lightbox {
                                lb.zoom_by(1.0 / 1.25);
                                this.kick_animation(window, cx);
                            }
                        }
                        "0" => {
                            if let Some(lb) = &mut this.lightbox {
                                lb.reset_view();
                                this.kick_animation(window, cx);
                            }
                        }
                        _ => {}
                    }
                }))
                .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, window, cx| {
                    cx.stop_propagation();
                    let dy = match e.delta {
                        gpui::ScrollDelta::Lines(p) => p.y,
                        gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 40.0,
                    };
                    if dy.abs() > f32::EPSILON
                        && let Some(lb) = &mut this.lightbox
                    {
                        let factor = if dy > 0.0 { 1.12 } else { 1.0 / 1.12 };
                        lb.zoom_by(factor);
                        this.kick_animation(window, cx);
                    }
                }))
                .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                    if let Some(lb) = &mut this.lightbox
                        && let Some((start, origin)) = lb.drag
                    {
                        let dx = f32::from(e.position.x - start.x);
                        let dy = f32::from(e.position.y - start.y);
                        let next = (origin.0 + dx, origin.1 + dy);
                        lb.pan = next;
                        lb.pan_visual = next;
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if let Some(lb) = &mut this.lightbox
                            && lb.drag.take().is_some()
                        {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_lightbox(window, cx)),
                )
                .child(crate::popover::pop_in_offset(
                    div().child(frame),
                    "lightbox-frame-pop",
                    8.0,
                    crate::popover::DIALOG_DURATION,
                ))
                .when(total > 1, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(20.0))
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .child(nav_btn("lightbox-prev", IconName::ChevronLeft, -1)),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(20.0))
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .child(nav_btn("lightbox-next", IconName::ChevronRight, 1)),
                    )
                })
                .child(
                    v_flex()
                        .absolute()
                        .bottom(px(20.0))
                        .left_0()
                        .right_0()
                        .items_center()
                        .gap_2()
                        .when(!alt.is_empty(), |d| {
                            d.child(
                                div()
                                    .max_w(px(640.0))
                                    .truncate()
                                    .text_sm()
                                    .text_color(gpui::white().opacity(0.85))
                                    .child(alt),
                            )
                        })
                        .child(controls),
                ),
            "lightbox-backdrop-fade",
            0.84,
        ))
    }

    /// A tag was clicked in the open note: the sidebar shows its notes (on the next frame).
    fn on_tag_click(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if let Some(name) = editor.update(cx, |e, _| e.take_tag()) {
            self.pending_tag = Some(name);
            cx.notify();
        }
    }

    /// Reacts to changes made outside the app: the open note is checked against the disk (the
    /// same rules as when the window gets the focus back: reloaded when it has no unsaved edits,
    /// the conflict dialog otherwise) and the tree is scanned again when a note or folder came,
    /// went or moved.
    fn apply_changes(&mut self, changes: Changes, cx: &mut Context<Self>) {
        if self
            .editor_note
            .as_ref()
            .is_some_and(|n| changes.touches(&n.path))
        {
            self.check_external(cx);
        }
        if self
            .vault
            .as_ref()
            .is_some_and(|vault| changes.touches(&vault.root().join(".diana/icons.toml")))
            || self
                .tree
                .as_ref()
                .is_some_and(|tree| changes.tree_is_stale(tree))
        {
            self.reload(cx);
        }
        // notes edited elsewhere may have other tags now (a removed one is forgotten)
        let edited = changes
            .changed
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")))
            .cloned()
            .collect();
        self.refresh_tags_of(edited, cx);
    }

    fn check_external(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        if self.save == SaveState::Saving {
            return;
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { vault.current_hash(&note) })
                .await;
            this.update(cx, |this, cx| this.apply_external(editor, result, cx))
                .ok();
        })
        .detach();
    }

    fn apply_external(
        &mut self,
        editor: Entity<Editor>,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        if self.editor.as_ref() != Some(&editor) || self.save == SaveState::Saving {
            return;
        }
        let doc = editor.read(cx).doc();
        let missing = matches!(
            &result,
            Err(VaultError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
        );
        let changed = matches!(&result, Ok(h) if *h != doc.disk_hash());
        match external_action(doc.is_modified(), changed, missing) {
            ExternalAction::Nothing => {}
            ExternalAction::Reload => self.reload_from_disk(cx),
            ExternalAction::Conflict => {
                self.save = SaveState::Conflict;
                self.save_timer = None;
                self.dialog = Some(ConflictDialog::Changed);
            }
            ExternalAction::Missing => {
                self.save = SaveState::Conflict;
                self.save_timer = None;
                self.dialog = Some(ConflictDialog::Removed);
            }
        }
        cx.notify();
    }

    /// Replaces the editor's contents with what is on disk, discarding unsaved edits.
    fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        self.block_menu = None;
        self.table_handle_menu = None;
        self.dialog = None;
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        let version = editor.read(cx).version();
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.read_bytes(&target).map(|bytes| {
                        let op =
                            diana_core::git::conflict_operation(vault.root(), &target.path, &bytes);
                        (bytes, op)
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                if this.editor.as_ref() != Some(&editor) || editor.read(cx).version() != version {
                    return;
                }
                match result.map_err(|e| e.to_string()).and_then(|(bytes, op)| {
                    Document::from_bytes(&bytes)
                        .map(|doc| (doc, op))
                        .map_err(|e| format!("{}: {e}", note.title))
                }) {
                    Ok((doc, op)) => {
                        editor.update(cx, |e, cx| {
                            e.set_document(doc, cx);
                            e.set_conflict_operation(op, cx);
                        });
                        this.save = SaveState::Saved;
                        this.save_timer = None;
                    }
                    Err(message) => this.status = Some(message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Closes the open note (its file was removed).
    /// Asks for a folder and opens it as the vault; the folder is remembered for the next start.
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("open").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(root) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                if this.switch_vault(root.clone(), cx) {
                    this.search.update(cx, |search, cx| {
                        search.set_value("", window, cx);
                    });
                    this.remember(|c| {
                        c.last_vault = Some(root);
                        c.last_note = None;
                    });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens `root` as the vault in place of the current one. The open note is saved first; when
    /// that fails nothing changes. Returns whether the vault was switched.
    fn switch_vault(&mut self, root: PathBuf, cx: &mut Context<Self>) -> bool {
        if !self.can_close(cx) {
            return false;
        }
        match Vault::open(&root) {
            Ok(vault) => {
                self.close_warned = false;
                self.pending_select = None;
                self.menu = None;
                self.emoji_picker = None;
                self.search_panel = None;
                self.git_panel = None;
                self.git_open = false;
                self.git_toggled = false;
                self.pending_jump = None;
                self.pending_anchor = None;
                self.rename = None;
                self.delete = None;
                self.folder_menu = None;
                self.delete_folder = None;
                self.vault = Some(vault);
                if self.watching {
                    self.start_watching(cx);
                }
                self.db = None;
                self.note_icons.clear();
                self.tag_index = TagIndex::default();
                self.backlinks.clear();
                self.backlink_query = None;
                self.graph_load = None;
                self.tag_task = None;
                self.tag_files.clear();
                self.tag_sync = false;
                self.sidebar_tab = SidebarTab::Notes;
                self.sidebar_tab_anim.reset();
                self.selected_tag = None;
                self.last_selected_tag = None;
                self.tag_drill_anim.reset();
                self.tree = None;
                self.expanded.clear();
                self.search_collapsed.clear();
                self.close_note(cx);
                true
            }
            Err(e) => {
                self.status = Some(
                    message(
                        "open_vault_failed",
                        &[("path", &root.display()), ("error", &e)],
                    )
                    .into(),
                );
                cx.notify();
                false
            }
        }
    }

    fn close_note(&mut self, cx: &mut Context<Self>) {
        self.block_menu = None;
        self.table_handle_menu = None;
        self.prop_edit = None;
        self.lightbox = None;
        self.outline_indicator_y = None;
        self.dialog = None;
        self.find_bar = None;
        self.editor = None;
        self.editor_note = None;
        self.backlinks.clear();
        self.backlink_query = None;
        self.editor_sub = None;
        self.selected = None;
        self.remember(|c| c.last_note = None);
        self.save = SaveState::Saved;
        self.save_timer = None;
        self.reload(cx);
        cx.notify();
    }

    /// The whole window while no folder is open: just a centered prompt to open one.
    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        v_flex()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .child(TitleBar::new().bg(t.background).border_b_0())
            .child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        div()
                            .text_color(t.muted_foreground)
                            .child(tr("open_notes_folder")),
                    )
                    .when_some(self.status.clone(), |d, status| {
                        d.child(div().text_sm().text_color(t.danger).child(status))
                    })
                    .child(
                        Button::new("open-folder-empty")
                            .small()
                            .child(icon_with_label(IconName::Folder, tr("open_folder")))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_folder(window, cx)),
                            ),
                    ),
            )
    }

    fn render_dialog(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let dialog = self.dialog?;
        let (title, body) = match dialog {
            ConflictDialog::Removed => (tr("file_removed"), tr("file_removed_hint")),
            ConflictDialog::Changed => (tr("file_changed"), tr("file_changed_hint")),
        };
        let second = if dialog == ConflictDialog::Removed {
            Button::new("dialog-close-note")
                .ghost()
                .label(tr("close_note"))
                .on_click(cx.listener(|this, _, _, cx| this.close_note(cx)))
        } else {
            Button::new("dialog-reload")
                .ghost()
                .label(tr("reload_disk"))
                .on_click(cx.listener(|this, _, _, cx| this.reload_from_disk(cx)))
        };
        let t = cx.theme();
        let content = v_flex()
            .gap_3()
            .child(div().font_medium().child(title))
            .child(div().text_sm().text_color(t.muted_foreground).child(body))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("dialog-keep")
                            .ghost()
                            .label(tr("keep_editing"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dialog = None;
                                cx.notify();
                            })),
                    )
                    .child(second),
            );
        Some(self.modal(cx, content))
    }

    /// The right-click menu of a note, over a backdrop that closes it when clicked.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (note, at) = self.menu.clone()?;
        let t = cx.theme();
        let hover = t.list_hover;
        let item = |id: &'static str, name: IconName, label: &'static str| {
            h_flex()
                .id(id)
                .h(px(28.0))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(t.radius)
                .cursor_pointer()
                .text_sm()
                .hover(move |d| d.bg(hover))
                .child(icon(name))
                .child(label)
        };
        let (rename_note, icon_note, delete_note) = (note.clone(), note.clone(), note);
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    crate::popover::surface(
                        v_flex().absolute().left(at.x).top(at.y).w(px(160.0)).p_1(),
                        cx,
                    )
                    // a click inside the menu must not reach the backdrop
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        item("menu-rename", IconName::Pencil, tr("rename")).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.start_rename(rename_note.clone(), window, cx)
                            },
                        )),
                    )
                    .child(
                        item("menu-icon", IconName::Sticker, tr("set_icon_ellipsis")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.open_emoji_picker(
                                    PickerTarget::Icon(icon_note.clone()),
                                    window,
                                    cx,
                                )
                            }),
                        ),
                    )
                    .child(
                        item("menu-delete", IconName::Trash, tr("move_to_trash")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.delete = Some(delete_note.clone());
                                cx.notify();
                            }),
                        ),
                    ),
                    "note-menu-pop",
                    at.x,
                    at.y,
                    px(0.0),
                    px(-5.0),
                )),
        )
    }

    /// A dialog box centred over a dimmed backdrop.
    fn modal(&self, cx: &App, content: impl IntoElement) -> gpui::AnimationElement<gpui::Div> {
        crate::popover::backdrop_fade_in(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(crate::popover::pop_in_offset(
                    crate::popover::dialog_surface(v_flex().w(px(380.0)).gap_3().p_4(), cx)
                        .child(content),
                    "modal-card-pop",
                    8.0,
                    crate::popover::DIALOG_DURATION,
                )),
            "modal-backdrop-fade",
            0.4,
        )
    }

    /// A table cell was right-clicked in the open note: the table menu opens there.
    fn on_table_menu(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if let Some(at) = editor.update(cx, |e, _| e.take_table_menu()) {
            self.table_menu = Some(at);
            cx.notify();
        }
    }

    fn apply_callout_settings(
        &mut self,
        start: usize,
        update: CalloutUpdate,
        cx: &mut Context<Self>,
    ) {
        if let (Some((index, _)), Some(editor)) = (self.block_menu, self.editor.clone()) {
            editor.update(cx, |editor, cx| {
                if editor
                    .callout_for_block(index)
                    .is_some_and(|(current, _)| current == start)
                {
                    editor.update_callout(start, update, cx);
                }
            });
        }
        cx.notify();
    }

    fn render_callout_settings(
        &self,
        start: usize,
        header: CalloutHeader,
        at: Point<Pixels>,
        page: BlockMenuPage,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = cx.theme();
        let (dark, muted, muted_bg, hover, fg, border, radius) = (
            t.is_dark(),
            t.muted_foreground,
            t.muted,
            t.list_hover,
            t.foreground,
            t.border,
            t.radius,
        );
        let (title, back) = match page {
            BlockMenuPage::CalloutType => ("callout_type", BlockMenuPage::Callout),
            BlockMenuPage::CalloutFold => ("callout_fold", BlockMenuPage::Callout),
            _ => ("block_callout_style", BlockMenuPage::Actions),
        };
        let head = h_flex()
            .w_full()
            .h(px(26.0))
            .px_1()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .id("callout-settings-back")
                    .px_1()
                    .py_0p5()
                    .gap_0p5()
                    .items_center()
                    .rounded(radius)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |d| d.bg(hover).text_color(fg))
                    .child(icon(IconName::ChevronLeft).size(px(13.0)))
                    .child(tr("block_menu_back"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.block_menu_page = back;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(fg)
                    .truncate()
                    .child(tr(title)),
            );
        let content = v_flex()
            .child(head)
            .child(div().my_1().h(px(1.0)).bg(border));
        match page {
            BlockMenuPage::CalloutType => {
                content
                    .children(BUILTIN_TYPES.iter().enumerate().map(
                        |(idx, &(kind, shade, emoji))| {
                            let selected = header.kind.eq_ignore_ascii_case(kind);
                            let accent = crate::editor::callout_colors(shade, dark).0;
                            h_flex()
                                .id(("callout-type", idx))
                                .w_full()
                                .h(px(28.0))
                                .px_2()
                                .gap_2()
                                .items_center()
                                .rounded(radius)
                                .cursor_pointer()
                                .text_sm()
                                .hover(move |d| d.bg(hover))
                                .child(
                                    div()
                                        .w(px(18.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_sm()
                                        .child(emoji),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .child(callout_kind_label(kind)),
                                )
                                .when(selected, |row| {
                                    row.child(
                                        icon(IconName::Check).size(px(14.0)).text_color(accent),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.block_menu_page = BlockMenuPage::Callout;
                                    this.apply_callout_settings(
                                        start,
                                        CalloutUpdate {
                                            kind: Some(kind.to_owned()),
                                            ..Default::default()
                                        },
                                        cx,
                                    );
                                }))
                        },
                    ))
                    .into_any_element()
            }
            BlockMenuPage::CalloutFold => content
                .children(
                    [
                        CalloutFold::None,
                        CalloutFold::Expanded,
                        CalloutFold::Collapsed,
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(idx, fold)| {
                        block_menu_row(
                            ("callout-fold", idx),
                            IconName::ChevronsUpDown,
                            tr(callout_fold_label(fold)),
                            cx,
                        )
                        .when(header.fold == fold, |row| {
                            row.child(icon(IconName::Check).size(px(14.0)))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.block_menu_page = BlockMenuPage::Callout;
                            this.apply_callout_settings(
                                start,
                                CalloutUpdate {
                                    fold: Some(fold),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }))
                    }),
                )
                .into_any_element(),
            _ => {
                let default_shade = diana_core::callout::default_color(&header.kind);
                let default_accent = crate::editor::callout_colors(default_shade, dark).0;
                let default_selected = header.color.is_none();
                let default_pill = h_flex()
                    .id("callout-color-default")
                    .h(px(20.0))
                    .px_1p5()
                    .gap_1()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .bg(if default_selected {
                        default_accent.opacity(0.14)
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if default_selected {
                        default_accent
                    } else {
                        muted
                    })
                    .hover(move |d| {
                        if default_selected {
                            d.bg(default_accent.opacity(0.2))
                        } else {
                            d.bg(hover).text_color(fg)
                        }
                    })
                    .child(tr("callout_default"))
                    .when(default_selected, |row| {
                        row.child(
                            icon(IconName::Check)
                                .size(px(11.0))
                                .text_color(default_accent),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_callout_settings(
                            start,
                            CalloutUpdate {
                                color: Some(None),
                                ..Default::default()
                            },
                            cx,
                        );
                    }));
                let swatches = CalloutColor::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(idx, color)| {
                        let accent = crate::editor::callout_colors(color, dark).0;
                        let selected = header.color == Some(color);
                        div()
                            .id(("callout-color", idx))
                            .p(px(1.5))
                            .rounded_full()
                            .border_1()
                            .border_color(if selected {
                                accent
                            } else {
                                gpui::transparent_black()
                            })
                            .cursor_pointer()
                            .hover(move |d| d.border_color(accent.opacity(0.65)))
                            .child(
                                h_flex()
                                    .size(px(18.0))
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(accent)
                                    .when(selected, |dot| {
                                        dot.child(
                                            icon(IconName::Check)
                                                .size(px(11.0))
                                                .text_color(gpui::white()),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_callout_settings(
                                    start,
                                    CalloutUpdate {
                                        color: Some(Some(color)),
                                        ..Default::default()
                                    },
                                    cx,
                                );
                            }))
                    })
                    .collect::<Vec<_>>();
                let type_row =
                    block_menu_row("callout-type-menu", IconName::Info, tr("callout_type"), cx)
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .max_w(px(108.0))
                                .child(callout_kind_label(&header.kind)),
                        )
                        .child(
                            icon(IconName::ChevronRight)
                                .size(px(14.0))
                                .text_color(muted),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.block_menu_page = BlockMenuPage::CalloutType;
                            cx.notify();
                        }));
                let fold_row = block_menu_row(
                    "callout-fold-menu",
                    IconName::ChevronsUpDown,
                    tr("callout_fold"),
                    cx,
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .max_w(px(131.0))
                        .child(tr(callout_fold_label(header.fold))),
                )
                .child(
                    icon(IconName::ChevronRight)
                        .size(px(14.0))
                        .text_color(muted),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.block_menu_page = BlockMenuPage::CalloutFold;
                    cx.notify();
                }));
                let emoji_row = block_menu_row(
                    "callout-change-icon",
                    IconName::Sticker,
                    tr("callout_change_icon"),
                    cx,
                )
                .child(
                    div()
                        .size(px(22.0))
                        .rounded(radius)
                        .bg(muted_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .child(header.effective_icon().to_owned()),
                )
                .child(
                    icon(IconName::ChevronRight)
                        .size(px(14.0))
                        .text_color(muted),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.block_menu = None;
                    this.open_emoji_picker_at(
                        PickerTarget::CalloutIcon(start),
                        Some(at),
                        window,
                        cx,
                    );
                }));
                content
                    .child(type_row)
                    .child(fold_row)
                    .child(div().my_1().h(px(1.0)).bg(border))
                    .child(
                        v_flex()
                            .px_2()
                            .py_1()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(tr("callout_color")),
                                    )
                                    .child(default_pill),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .children(swatches),
                            ),
                    )
                    .child(div().my_1().h(px(1.0)).bg(border))
                    .child(emoji_row)
                    .when(header.icon.is_some(), |content| {
                        content.child(
                            block_menu_row(
                                "callout-reset-icon",
                                IconName::RotateCcw,
                                tr("callout_reset_icon"),
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.apply_callout_settings(
                                        start,
                                        CalloutUpdate {
                                            icon: Some(None),
                                            ..Default::default()
                                        },
                                        cx,
                                    );
                                },
                            )),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    fn render_card_style_menu(
        &self,
        start: usize,
        active_style: Option<diana_core::card::CardStyle>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = cx.theme();
        let (muted, hover, fg, border, radius) = (
            t.muted_foreground,
            t.list_hover,
            t.foreground,
            t.border,
            t.radius,
        );
        let head = h_flex()
            .w_full()
            .h(px(26.0))
            .px_1()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .id("card-style-back")
                    .px_1()
                    .py_0p5()
                    .gap_0p5()
                    .items_center()
                    .rounded(radius)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |d| d.bg(hover).text_color(fg))
                    .child(icon(IconName::ChevronLeft).size(px(13.0)))
                    .child(tr("block_menu_back"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.block_menu_page = BlockMenuPage::Actions;
                        this.block_menu_selected = 0;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(fg)
                    .truncate()
                    .child(tr("card_menu_style")),
            );
        let selected_row = self.block_menu_selected;
        v_flex()
            .child(head)
            .child(div().my_1().h(px(1.0)).bg(border))
            .children(
                CARD_STYLE_CHOICES
                    .into_iter()
                    .enumerate()
                    .map(|(idx, choice)| {
                        let selected = active_style == choice;
                        let focused = idx == selected_row;
                        block_menu_row(
                            ("block-card-style", idx),
                            IconName::LayoutDashboard,
                            tr(card_style_label(choice)),
                            cx,
                        )
                        .when(focused, |row| row.bg(hover))
                        .when(selected, |row| {
                            row.child(icon(IconName::Check).size(px(14.0)))
                        })
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.block_menu = None;
                                if let Some(editor) = this.editor.clone() {
                                    editor.update(cx, |e, cx| e.set_card_style(start, choice, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            },
                        ))
                    }),
            )
            .into_any_element()
    }

    /// Returns the ordered keyboard-selectable items for the currently open block menu page.
    fn block_menu_items(&self, cx: &App) -> Vec<BlockMenuItem> {
        let Some((index, _)) = self.block_menu else {
            return Vec::new();
        };
        let Some(editor) = self.editor.as_ref().map(|e| e.read(cx)) else {
            return Vec::new();
        };
        let (up, down) = editor.block_moves(index);
        let convertible = editor.block_can_turn_into(index);
        let callout = editor.callout_for_block(index);
        let card = editor.card_for_block(index);
        match self.block_menu_page {
            BlockMenuPage::Convert if convertible => {
                let mut items = vec![BlockMenuItem::Back(BlockMenuPage::Actions)];
                items.extend(
                    TURN_INTO_TARGETS
                        .iter()
                        .map(|(_, _, _, target)| BlockMenuItem::TurnInto(index, *target)),
                );
                items
            }
            BlockMenuPage::CardStyle => {
                if let Some(card) = card {
                    CARD_STYLE_CHOICES
                        .iter()
                        .map(|choice| BlockMenuItem::SetCardStyle(card.range.start, *choice))
                        .collect()
                } else {
                    Vec::new()
                }
            }
            BlockMenuPage::Callout | BlockMenuPage::CalloutType | BlockMenuPage::CalloutFold
                if callout.is_some() =>
            {
                Vec::new()
            }
            _ => {
                let mut items = Vec::new();
                if let Some(card) = card {
                    items.push(BlockMenuItem::CardOpen(card.data.url.clone()));
                    items.push(BlockMenuItem::CardCopy(card.data.url));
                    items.push(BlockMenuItem::CardEdit(card.range.start));
                    items.push(BlockMenuItem::CardRefresh(card.range.start));
                    items.push(BlockMenuItem::CardStyleMenu);
                    items.push(BlockMenuItem::CardToLink(card.range.start));
                }
                if callout.is_some() {
                    items.push(BlockMenuItem::CalloutSettings);
                }
                if convertible {
                    items.push(BlockMenuItem::TurnIntoMenu);
                }
                if up {
                    items.push(BlockMenuItem::MoveUp(index));
                }
                if down {
                    items.push(BlockMenuItem::MoveDown(index));
                }
                items.push(BlockMenuItem::CopyBlock(index));
                items.push(BlockMenuItem::DeleteBlock(index));
                items
            }
        }
    }

    fn run_block_menu_item(
        &mut self,
        item: BlockMenuItem,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let mut closed = false;
        match item {
            BlockMenuItem::CardOpen(url) => {
                self.block_menu = None;
                closed = true;
                cx.open_url(&url);
            }
            BlockMenuItem::CardCopy(url) => {
                self.block_menu = None;
                closed = true;
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(url));
            }
            BlockMenuItem::CardEdit(start) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.edit_card_source(start, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::CardRefresh(start) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.refresh_card(start, cx));
                }
            }
            BlockMenuItem::CardStyleMenu => {
                self.block_menu_page = BlockMenuPage::CardStyle;
                self.block_menu_selected = 0;
            }
            BlockMenuItem::CardToLink(start) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.convert_card_to_link(start, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::CalloutSettings => {
                self.block_menu_page = BlockMenuPage::Callout;
                self.block_menu_selected = 0;
            }
            BlockMenuItem::TurnIntoMenu => {
                self.block_menu_page = BlockMenuPage::Convert;
                self.block_menu_selected = 1;
            }
            BlockMenuItem::MoveUp(index) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.move_block(index, index.saturating_sub(1), cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::MoveDown(index) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.move_block(index, index + 2, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::CopyBlock(index) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| {
                        e.copy_block(index, cx);
                    });
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::DeleteBlock(index) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.delete_block(index, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::Back(page) => {
                self.block_menu_page = page;
                self.block_menu_selected = 0;
            }
            BlockMenuItem::TurnInto(index, target) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.turn_block_into(index, target, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::SetCardStyle(start, choice) => {
                self.block_menu = None;
                closed = true;
                if let Some(editor) = self.editor.clone() {
                    editor.update(cx, |e, cx| e.set_card_style(start, choice, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
        }
        if closed && let Some(editor) = self.editor.as_ref() {
            editor.update(cx, |e, cx| e.set_highlighted_block(None, cx));
        }
        cx.notify();
    }

    fn handle_block_menu_key(
        &mut self,
        key: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.block_menu.is_none() {
            return false;
        }
        match key {
            "up" | "down" => {
                let items = self.block_menu_items(cx);
                if items.is_empty() {
                    return false;
                }
                let len = items.len();
                let cur = self.block_menu_selected.min(len - 1);
                self.block_menu_selected = if key == "up" {
                    (cur + len - 1) % len
                } else {
                    (cur + 1) % len
                };
                cx.notify();
                true
            }
            "enter" => {
                let items = self.block_menu_items(cx);
                if let Some(item) = items
                    .get(self.block_menu_selected.min(items.len().saturating_sub(1)))
                    .cloned()
                {
                    self.run_block_menu_item(item, window, cx);
                    return true;
                }
                false
            }
            "right" => {
                let items = self.block_menu_items(cx);
                if let Some(
                    item @ (BlockMenuItem::TurnIntoMenu
                    | BlockMenuItem::CardStyleMenu
                    | BlockMenuItem::CalloutSettings),
                ) = items
                    .get(self.block_menu_selected.min(items.len().saturating_sub(1)))
                    .cloned()
                {
                    self.run_block_menu_item(item, window, cx);
                    return true;
                }
                false
            }
            "left" => {
                let back = match self.block_menu_page {
                    BlockMenuPage::Actions => return false,
                    BlockMenuPage::Convert | BlockMenuPage::CardStyle | BlockMenuPage::Callout => {
                        BlockMenuPage::Actions
                    }
                    BlockMenuPage::CalloutType | BlockMenuPage::CalloutFold => {
                        BlockMenuPage::Callout
                    }
                };
                self.block_menu_page = back;
                self.block_menu_selected = 0;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn render_block_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (index, at) = self.block_menu?;
        let editor = self.editor.as_ref()?.read(cx);
        let (up, down) = editor.block_moves(index);
        let convertible = editor.block_can_turn_into(index);
        let callout = editor.callout_for_block(index);
        let card = editor.card_for_block(index);
        let t = cx.theme();
        let (border, muted, hover) = (t.border, t.muted_foreground, t.list_hover);
        let selected_row = self.block_menu_selected;
        let action_row = |id, icon_name, label, focused: bool, cx: &mut Context<Self>| {
            block_menu_row(id, icon_name, label, cx)
                .when(focused, |row| row.bg(hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.block_menu = None;
                    if let Some(editor) = this.editor.clone() {
                        editor.update(cx, |editor, cx| match id {
                            "block-clip" => {
                                editor.copy_block(index, cx);
                            }
                            "block-up" => editor.move_block(index, index.saturating_sub(1), cx),
                            "block-down" => editor.move_block(index, index + 2, cx),
                            _ => editor.delete_block(index, cx),
                        });
                    }
                    this.focus_editor_or_root(window, cx);
                    cx.notify();
                }))
        };
        let actions = |cx: &mut Context<Self>| {
            let mut row_idx = 0usize;
            let mut next_focused = || {
                let is_sel = row_idx == selected_row;
                row_idx += 1;
                is_sel
            };
            v_flex()
                .when_some(card.clone(), |menu, card| {
                    let start = card.range.start;
                    let url_open = card.data.url.clone();
                    let url_copy = card.data.url.clone();
                    let style_label = tr(card_style_label(card.data.style));
                    let f_open = next_focused();
                    let f_copy = next_focused();
                    let f_edit = next_focused();
                    let f_refresh = next_focused();
                    let f_style = next_focused();
                    let f_link = next_focused();
                    menu.child(
                        block_menu_row(
                            "block-card-open",
                            IconName::ExternalLink,
                            tr("card_menu_open"),
                            cx,
                        )
                        .when(f_open, |row| row.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.block_menu = None;
                            cx.open_url(&url_open);
                            cx.notify();
                        })),
                    )
                    .child(
                        block_menu_row("block-card-copy", IconName::Copy, tr("card_menu_copy"), cx)
                            .when(f_copy, |row| row.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.block_menu = None;
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    url_copy.clone(),
                                ));
                                cx.notify();
                            })),
                    )
                    .child(
                        block_menu_row("block-card-edit", IconName::Code, tr("card_menu_edit"), cx)
                            .when(f_edit, |row| row.bg(hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.block_menu = None;
                                if let Some(editor) = this.editor.clone() {
                                    editor.update(cx, |e, cx| e.edit_card_source(start, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        block_menu_row(
                            "block-card-refresh",
                            IconName::RefreshCw,
                            tr("card_menu_refresh"),
                            cx,
                        )
                        .when(f_refresh, |row| row.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.block_menu = None;
                            if let Some(editor) = this.editor.clone() {
                                editor.update(cx, |e, cx| e.refresh_card(start, cx));
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        block_menu_row(
                            "block-card-style-menu",
                            IconName::LayoutDashboard,
                            tr("card_menu_style"),
                            cx,
                        )
                        .when(f_style, |row| row.bg(hover))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .max_w(px(96.0))
                                .child(style_label),
                        )
                        .child(
                            icon(IconName::ChevronRight)
                                .size(px(14.0))
                                .text_color(muted),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.block_menu_page = BlockMenuPage::CardStyle;
                            this.block_menu_selected = 0;
                            cx.notify();
                        })),
                    )
                    .child(
                        block_menu_row(
                            "block-card-to-link",
                            IconName::Link,
                            tr("card_menu_to_link"),
                            cx,
                        )
                        .when(f_link, |row| row.bg(hover))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.block_menu = None;
                                if let Some(editor) = this.editor.clone() {
                                    editor.update(cx, |e, cx| e.convert_card_to_link(start, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            },
                        )),
                    )
                })
                .when(callout.is_some(), |menu| {
                    let focused = next_focused();
                    menu.child(
                        block_menu_row(
                            "block-callout-settings",
                            IconName::Settings,
                            tr("block_callout_style"),
                            cx,
                        )
                        .when(focused, |row| row.bg(hover))
                        .child(icon(IconName::ChevronRight))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.block_menu_page = BlockMenuPage::Callout;
                            this.block_menu_selected = 0;
                            cx.notify();
                        })),
                    )
                })
                .when(convertible, |menu| {
                    let focused = next_focused();
                    menu.child(
                        block_menu_row("block-convert", IconName::RefreshCw, tr("turn_into"), cx)
                            .when(focused, |row| row.bg(hover))
                            .child(icon(IconName::ChevronRight))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.block_menu_page = BlockMenuPage::Convert;
                                this.block_menu_selected = 1;
                                cx.notify();
                            })),
                    )
                })
                .when(convertible || callout.is_some() || card.is_some(), |menu| {
                    menu.child(div().my_1().h(px(1.0)).bg(border))
                })
                .when(up, |menu| {
                    let focused = next_focused();
                    menu.child(action_row(
                        "block-up",
                        IconName::ArrowUp,
                        tr("move_up"),
                        focused,
                        cx,
                    ))
                })
                .when(down, |menu| {
                    let focused = next_focused();
                    menu.child(action_row(
                        "block-down",
                        IconName::ArrowDown,
                        tr("move_down"),
                        focused,
                        cx,
                    ))
                })
                .child({
                    let focused = next_focused();
                    action_row("block-clip", IconName::Copy, tr("copy_block"), focused, cx)
                })
                .child(div().my_1().h(px(1.0)).bg(border))
                .child({
                    let focused = next_focused();
                    action_row(
                        "block-delete",
                        IconName::Trash,
                        tr("delete_block"),
                        focused,
                        cx,
                    )
                })
                .into_any_element()
        };
        let page = self.block_menu_page;
        let content = if page == BlockMenuPage::Convert && convertible {
            v_flex()
                .child(
                    block_menu_row(
                        "turn-back",
                        IconName::ChevronLeft,
                        tr("block_menu_back"),
                        cx,
                    )
                    .when(selected_row == 0, |row| row.bg(hover))
                    .child(div().text_sm().child(tr("turn_into")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.block_menu_page = BlockMenuPage::Actions;
                        this.block_menu_selected = 0;
                        cx.notify();
                    })),
                )
                .children(TURN_INTO_TARGETS.into_iter().enumerate().map(
                    |(idx, (id, icon_name, label_key, target))| {
                        block_menu_row(id, icon_name, tr(label_key), cx)
                            .when(selected_row == idx + 1, |row| row.bg(hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.block_menu = None;
                                if let Some(editor) = this.editor.clone() {
                                    editor.update(cx, |e, cx| e.turn_block_into(index, target, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            }))
                    },
                ))
                .into_any_element()
        } else if matches!(
            page,
            BlockMenuPage::Callout | BlockMenuPage::CalloutType | BlockMenuPage::CalloutFold
        ) && let Some((start, header)) = callout.clone()
        {
            self.render_callout_settings(start, header, at, page, cx)
        } else if page == BlockMenuPage::CardStyle
            && let Some(card) = card.clone()
        {
            self.render_card_style_menu(card.range.start, card.data.style, cx)
        } else {
            actions(cx)
        };
        let view = window.viewport_size();
        let width = px(252.0).min((view.width - px(16.0)).max(px(0.0)));
        let block_bounds = self
            .editor
            .as_ref()
            .and_then(|e| e.read(cx).block_vertical_bounds(index));
        let placement = place_block_menu(at, block_bounds, view, width);
        let menu = crate::popover::surface(
            v_flex()
                .id("block-menu-scroll")
                .absolute()
                .left(placement.x)
                .map(|el| match placement.y {
                    BlockMenuY::Top(top) => el.top(top),
                    BlockMenuY::Bottom(bottom) => el.bottom(bottom),
                })
                .w(width)
                .max_h(placement.max_height)
                .overflow_y_scroll()
                .p_1p5(),
            cx,
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(content)
        .with_animation(
            ("block-menu-pop", self.block_menu_seq),
            Animation::new(crate::popover::POP_DURATION)
                .with_easing(crate::popover::ease_out_cubic),
            move |menu, delta| {
                let menu = menu.left(placement.x + placement.slide_x * (1.0 - delta));
                let menu = match placement.y {
                    BlockMenuY::Top(top) => menu.top(top + placement.slide_y * (1.0 - delta)),
                    BlockMenuY::Bottom(bottom) => {
                        menu.bottom(bottom - placement.slide_y * (1.0 - delta))
                    }
                };
                menu.opacity(delta)
            },
        );
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.block_menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(menu),
        )
    }

    fn render_table_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.render_table_menu_at(self.table_menu?, None, cx)
    }

    fn render_table_handle_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (start, handle, mut at) = self.table_handle_menu?;
        let view = window.viewport_size();
        let height = match handle {
            TableHandle::Row(_) => px(104.0),
            TableHandle::Column(_) => px(224.0),
        };
        at.x = at.x.min((view.width - px(200.0)).max(px(0.0)));
        at.y = at.y.min((view.height - height).max(px(0.0)));
        self.render_table_menu_at(at, Some((start, handle)), cx)
    }

    fn render_table_menu_at(
        &self,
        at: Point<Pixels>,
        target: Option<(usize, TableHandle)>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let t = cx.theme();
        let (hover, border) = (t.list_hover, t.border);
        let entries: [(&'static str, IconName, &'static str, TableOp); 11] = [
            (
                "tm-above",
                IconName::ArrowUp,
                tr("insert_row_above"),
                TableOp::InsertRowAbove,
            ),
            (
                "tm-below",
                IconName::ArrowDown,
                tr("insert_row_below"),
                TableOp::InsertRowBelow,
            ),
            (
                "tm-left",
                IconName::ArrowLeft,
                tr("insert_col_left"),
                TableOp::InsertColumnLeft,
            ),
            (
                "tm-right",
                IconName::ArrowRight,
                tr("insert_col_right"),
                TableOp::InsertColumnRight,
            ),
            (
                "tm-del-row",
                IconName::Minus,
                tr("delete_row"),
                TableOp::DeleteRow,
            ),
            (
                "tm-del-col",
                IconName::Minus,
                tr("delete_col"),
                TableOp::DeleteColumn,
            ),
            (
                "tm-align-left",
                IconName::TextAlignStart,
                tr("align_left"),
                TableOp::Align(ColumnAlign::Left),
            ),
            (
                "tm-align-center",
                IconName::TextAlignCenter,
                tr("align_center"),
                TableOp::Align(ColumnAlign::Center),
            ),
            (
                "tm-align-right",
                IconName::TextAlignEnd,
                tr("align_right"),
                TableOp::Align(ColumnAlign::Right),
            ),
            (
                "tm-align-none",
                IconName::X,
                tr("no_alignment"),
                TableOp::Align(ColumnAlign::None),
            ),
            (
                "tm-del-table",
                IconName::Trash,
                tr("delete_table"),
                TableOp::DeleteTable,
            ),
        ];
        // a line between the groups: insert, delete, align, delete table
        let separated = |index: usize| matches!(index, 4 | 6 | 10);
        let items = entries
            .into_iter()
            .enumerate()
            .filter(|(_, (_, _, _, op))| match target {
                None => true,
                Some((_, TableHandle::Row(_))) => matches!(
                    op,
                    TableOp::InsertRowAbove | TableOp::InsertRowBelow | TableOp::DeleteRow
                ),
                Some((_, TableHandle::Column(_))) => matches!(
                    op,
                    TableOp::InsertColumnLeft
                        | TableOp::InsertColumnRight
                        | TableOp::DeleteColumn
                        | TableOp::Align(_)
                ),
            })
            .map(|(index, (id, icon_name, label, op))| {
                v_flex()
                    .when(separated(index), |d| {
                        d.child(div().h(px(1.0)).my_1().bg(border))
                    })
                    .child(
                        h_flex()
                            .id(id)
                            .h(px(28.0))
                            .px_2()
                            .gap_2()
                            .items_center()
                            .rounded(t.radius)
                            .cursor_pointer()
                            .text_sm()
                            .hover(move |d| d.bg(hover))
                            .child(icon(icon_name))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.table_menu = None;
                                this.table_handle_menu = None;
                                if let Some(editor) = this.editor.clone() {
                                    editor.update(cx, |e, cx| {
                                        if let Some((start, handle)) = target {
                                            e.table_handle_op(start, handle, op, cx);
                                        } else {
                                            e.table_op(op, cx);
                                        }
                                    });
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            })),
                    )
            });
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.table_menu = None;
                this.table_handle_menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    crate::popover::surface(
                        v_flex().absolute().left(at.x).top(at.y).w(px(200.0)).p_1(),
                        cx,
                    )
                    // a click inside the menu must not reach the backdrop
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(items),
                    "table-menu-pop",
                    at.x,
                    at.y,
                    px(0.0),
                    px(-5.0),
                )),
        )
    }

    fn render_folder_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (folder, at) = self.folder_menu.clone()?;
        let t = cx.theme();
        let hover = t.list_hover;
        let item = |id: &'static str, name: IconName, label: &'static str| {
            h_flex()
                .id(id)
                .h(px(28.0))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(t.radius)
                .cursor_pointer()
                .text_sm()
                .hover(move |d| d.bg(hover))
                .child(icon(name))
                .child(label)
        };
        let (note_in, folder_in, rename_folder, icon_folder, delete_folder) = (
            folder.clone(),
            folder.clone(),
            folder.clone(),
            folder.clone(),
            folder,
        );
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.folder_menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(crate::popover::pop_in_at(
                    crate::popover::surface(
                        v_flex().absolute().left(at.x).top(at.y).w(px(160.0)).p_1(),
                        cx,
                    )
                    // a click inside the menu must not reach the backdrop
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(item("fmenu-note", IconName::Plus, tr("new_note")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.expanded.insert(note_in.clone());
                            this.create_note_in(note_in.clone(), cx)
                        }),
                    ))
                    .child(
                        item("fmenu-folder", IconName::Folder, tr("new_folder")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.expanded.insert(folder_in.clone());
                                this.start_new_folder(folder_in.clone(), window, cx)
                            }),
                        ),
                    )
                    .child(
                        item("fmenu-rename", IconName::Pencil, tr("rename")).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.start_rename_folder(rename_folder.clone(), window, cx)
                            },
                        )),
                    )
                    .child(
                        item("fmenu-icon", IconName::Sticker, tr("set_icon_ellipsis")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.open_emoji_picker(
                                    PickerTarget::FolderIcon(icon_folder.clone()),
                                    window,
                                    cx,
                                )
                            }),
                        ),
                    )
                    .child(
                        item("fmenu-delete", IconName::Trash, tr("move_to_trash")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.folder_menu = None;
                                this.delete_folder = Some(delete_folder.clone());
                                cx.notify();
                            }),
                        ),
                    ),
                    "folder-menu-pop",
                    at.x,
                    at.y,
                    px(0.0),
                    px(-5.0),
                )),
        )
    }

    fn render_delete_folder(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let folder = self.delete_folder.as_ref()?;
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let notes = self
            .tree
            .as_ref()
            .and_then(|t| t.find_folder(folder))
            .map_or(0, Folder::note_count);
        let detail = match notes {
            0 => tr("empty_folder_trash").to_owned(),
            1 => tr("one_note_folder_trash").to_owned(),
            n => message("folder_trash_count", &[("count", &n)]),
        };
        let muted = cx.theme().muted_foreground;
        let content = v_flex()
            .gap_3()
            .child(
                div()
                    .font_medium()
                    .child(message("trash_folder_question", &[("name", &name)])),
            )
            .child(div().text_sm().text_color(muted).child(detail))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("delete-folder-cancel")
                            .ghost()
                            .label(tr("cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.delete_folder = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-folder-ok")
                            .danger()
                            .label(tr("move_to_trash"))
                            .on_click(cx.listener(|this, _, _, cx| this.commit_delete_folder(cx))),
                    ),
            );
        Some(self.modal(cx, content))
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

    fn render_delete(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let note = self.delete.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let content = v_flex()
            .gap_3()
            .child(
                div()
                    .font_medium()
                    .child(message("trash_note_question", &[("name", &note.title)])),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("note_trash_hint")),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("delete-cancel")
                            .ghost()
                            .label(tr("cancel"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.delete = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("delete-ok")
                            .danger()
                            .label(tr("move_to_trash"))
                            .on_click(cx.listener(|this, _, _, cx| this.commit_delete(cx))),
                    ),
            );
        Some(self.modal(cx, content))
    }

    /// The line under the note's title: its folder and whether it is saved.
    fn subtitle(&self) -> String {
        let folder = self.folder_label();
        if self.editor.is_some() {
            format!("{folder} · {}", tr(self.save.label_key()))
        } else {
            folder
        }
    }

    /// The name of the folder the selected note is in (or the vault's name for a top-level note).
    fn folder_label(&self) -> String {
        let vault_name = self
            .vault
            .as_ref()
            .and_then(|v| v.root().file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (Some(note), Some(vault)) = (&self.selected, &self.vault) else {
            return vault_name;
        };
        vault
            .relative_path(note)
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(vault_name)
    }

    fn sidebar_row(&self, row: SidebarRow, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        match row {
            SidebarRow::Tree(row) => self.tree_row(row, cx).into_any_element(),
            SidebarRow::NewFolder { depth, input } => {
                self.new_folder_row(depth, input, cx).into_any_element()
            }
        }
    }

    fn new_folder_row(
        &self,
        depth: usize,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let row = h_flex()
            .id("sidebar-new-folder")
            .h(px(TREE_ROW_HEIGHT))
            .w_full()
            .pl(px(8.0 + depth as f32 * 14.0))
            .pr_2()
            .gap_2()
            .items_center()
            .rounded(t.radius)
            .text_sm()
            .text_color(t.sidebar_foreground)
            .child(div().w(px(14.0)).flex_shrink_0())
            .child(icon(IconName::Folder))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&input).xsmall()),
            );
        div().w_full().py(px(1.5)).child(row).into_any_element()
    }

    fn tree_row(&self, row: TreeRow, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let hover = t.list_hover;
        let id = SharedString::from(row.path.to_string_lossy().into_owned());
        let base = h_flex()
            .id(id)
            .h(px(TREE_ROW_HEIGHT))
            .w_full()
            .pl(px(8.0 + row.depth as f32 * 14.0))
            .pr_2()
            .gap_2()
            .items_center()
            .rounded(t.radius)
            .cursor_pointer()
            .text_sm()
            .text_color(t.sidebar_foreground);
        let drop_bg = t.primary.opacity(0.14);
        let drop_border = t.primary;
        let content = match row.kind {
            TreeRowKind::Folder { expanded } => {
                let editing = self
                    .rename
                    .as_ref()
                    .filter(|r| r.target.is_folder_path(&row.path))
                    .map(|r| r.input.clone());
                let folder_icon = self.note_icons.get(&row.path).cloned();
                let (path, menu_path) = (row.path.clone(), row.path.clone());
                let drag_item = DraggedTreeItem::Folder {
                    path: row.path.clone(),
                    name: row.label.clone(),
                };
                let can_drop_path = row.path.clone();
                let highlight_path = row.path.clone();
                let drop_path = row.path;
                let row_el = base
                    .hover(move |d| d.bg(hover))
                    .when(editing.is_none(), |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| this.toggle_folder(&path, cx)))
                            .on_drag(drag_item, |item, _, _, cx| {
                                cx.new(|_| TreeDragPreview {
                                    label: item.label().to_owned(),
                                    is_folder: item.is_folder(),
                                })
                            })
                    })
                    .can_drop(move |dragged, _, _| {
                        dragged
                            .downcast_ref::<DraggedTreeItem>()
                            .is_some_and(|item| item.can_move_to(&can_drop_path))
                    })
                    .drag_over::<DraggedTreeItem>(move |style, item, _, _| {
                        if item.can_move_to(&highlight_path) {
                            style.bg(drop_bg).border_1().border_color(drop_border)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |this, item: &DraggedTreeItem, _, cx| {
                        this.perform_move_tree_item(item.clone(), drop_path.clone(), cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.folder_menu = Some((menu_path.clone(), e.position));
                            cx.notify();
                        }),
                    )
                    .child(icon(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }))
                    .child(match folder_icon {
                        Some(emoji) => emoji_icon(emoji, self.display_scale, cx),
                        None => icon(if expanded {
                            IconName::FolderOpen
                        } else {
                            IconName::Folder
                        })
                        .into_any_element(),
                    });
                match editing {
                    Some(input) => row_el.child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Input::new(&input).xsmall()),
                    ),
                    None => row_el.child(div().min_w(px(0.0)).truncate().child(row.label)),
                }
            }
            TreeRowKind::Note => {
                let selected = self.selected.as_ref().is_some_and(|n| n.path == row.path);
                let editing = self
                    .rename
                    .as_ref()
                    .filter(|r| r.target.is_note_path(&row.path))
                    .map(|r| r.input.clone());
                let note_parent = row.path.parent().map(Path::to_path_buf);
                let note = Note {
                    path: row.path,
                    title: row.label.clone(),
                };
                let menu_note = note.clone();
                let drag_item = DraggedTreeItem::Note(note.clone());
                let note_icon = self.note_icons.get(&note.path).cloned();
                let label = row.label;
                let row_el = base
                    // Selected rows are highlighted by the sliding pill behind the list; keep
                    // their background steady on hover.
                    .when(!selected, |d| d.hover(move |d| d.bg(hover)))
                    .when(editing.is_none(), |d| {
                        d.on_click(
                            cx.listener(move |this, _, _, cx| this.select_note(note.clone(), cx)),
                        )
                        .on_drag(drag_item, |item, _, _, cx| {
                            cx.new(|_| TreeDragPreview {
                                label: item.label().to_owned(),
                                is_folder: item.is_folder(),
                            })
                        })
                    })
                    .when_some(note_parent, |d, parent| {
                        let can_drop_parent = parent.clone();
                        let highlight_parent = parent.clone();
                        d.can_drop(move |dragged, _, _| {
                            dragged
                                .downcast_ref::<DraggedTreeItem>()
                                .is_some_and(|item| item.can_move_to(&can_drop_parent))
                        })
                        .drag_over::<DraggedTreeItem>(move |style, item, _, _| {
                            if item.can_move_to(&highlight_parent) {
                                style.border_b_2().border_color(drop_border)
                            } else {
                                style
                            }
                        })
                        .on_drop(cx.listener(
                            move |this, item: &DraggedTreeItem, _, cx| {
                                this.perform_move_tree_item(item.clone(), parent.clone(), cx);
                            },
                        ))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.open_menu(menu_note.clone(), e.position, cx)
                        }),
                    )
                    .child(div().w(px(14.0)))
                    .child(match note_icon {
                        Some(emoji) => emoji_icon(emoji, self.display_scale, cx),
                        None => icon(IconName::FileText).into_any_element(),
                    });
                match editing {
                    Some(input) => row_el.child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Input::new(&input).xsmall()),
                    ),
                    None => row_el.child(div().min_w(px(0.0)).truncate().child(label)),
                }
            }
        };
        div()
            .w_full()
            .h(px(TREE_ROW_STRIDE))
            .py(px(TREE_ROW_PAD_Y))
            .child(content)
    }

    /// Segmented Notes / Tags tab switcher with a sliding pill matching the Source / Live style.
    fn render_sidebar_tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let fg = t.foreground;
        let muted = t.muted_foreground;
        let tab_t = self.sidebar_tab_anim.eased();
        let tab_item = |id: &'static str, label: &'static str, tab: SidebarTab| {
            let active = self.sidebar_tab == tab;
            let weight = if tab == SidebarTab::Tags {
                tab_t
            } else {
                1.0 - tab_t
            };
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(SIDEBAR_TAB_WIDTH))
                .h(px(22.0))
                .rounded(px(4.5))
                .cursor_pointer()
                .text_xs()
                .text_color(muted.blend(fg.opacity(weight)))
                .when(!active, |d| d.hover(move |d| d.text_color(fg)))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.sidebar_tab != tab {
                        this.sidebar_tab = tab;
                        this.sidebar_tab_anim.set_target(tab == SidebarTab::Tags);
                        this.kick_animation(window, cx);
                    }
                }))
        };
        h_flex()
            .relative()
            .p(px(2.0))
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .items_center()
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(2.0 + SIDEBAR_TAB_WIDTH * tab_t))
                    .w(px(SIDEBAR_TAB_WIDTH))
                    .h(px(22.0))
                    .rounded(px(4.5))
                    .bg(t.secondary_active),
            )
            .child(tab_item("tab-notes", tr("notes"), SidebarTab::Notes))
            .child(tab_item("tab-tags", tr("tags"), SidebarTab::Tags))
    }

    /// What the Tags tab lists: the tags (filtered by the sidebar's search box), or, once one is
    /// chosen, a way back and the notes that carry it.
    #[cfg(test)]
    fn side_rows(&self) -> Vec<SideRow> {
        if let Some(tag) = &self.selected_tag {
            return self.tag_detail_rows(tag);
        }
        self.tag_overview_rows()
    }

    fn tag_overview_rows(&self) -> Vec<SideRow> {
        let query = self.query.trim().to_lowercase();
        self.tag_index
            .tags()
            .into_iter()
            .filter(|t| query.is_empty() || t.name.to_lowercase().contains(&query))
            .map(SideRow::Tag)
            .collect()
    }

    fn tag_detail_rows(&self, tag: &str) -> Vec<SideRow> {
        let notes = self.tag_index.notes_with(tag);
        let mut rows = vec![SideRow::Back(tag.to_owned(), notes.len())];
        for path in notes {
            let note = self
                .tree
                .as_ref()
                .and_then(|t| t.find_note(&path))
                .cloned()
                .unwrap_or_else(|| Note {
                    title: path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    path: path.clone(),
                });
            let folder = self
                .vault
                .as_ref()
                .and_then(|v| path.strip_prefix(v.root()).ok())
                .and_then(Path::parent)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            rows.push(SideRow::Note(note, folder));
        }
        rows
    }

    fn render_tag_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let want_detail = self.selected_tag.is_some();
        if let Some(tag) = self.selected_tag.as_ref() {
            self.last_selected_tag = Some(tag.clone());
        }
        if self.tag_drill_anim.target_on() != want_detail {
            self.tag_drill_anim.set_target(want_detail);
            self.schedule_animation(window, cx);
        }
        let drill_t = self.tag_drill_anim.eased();
        let detail_tag = self
            .selected_tag
            .as_deref()
            .or(self.last_selected_tag.as_deref());
        let moving = drill_t > 0.0 && drill_t < 1.0 && detail_tag.is_some();
        let t = cx.theme();
        let muted = t.muted_foreground;

        let build_overview = |this: &Self, cx: &mut Context<Self>| {
            let rows = Rc::new(this.tag_overview_rows());
            let count = rows.len();
            let empty = (count == 0).then(|| {
                div()
                    .px_2()
                    .py_2()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("no_tags"))
            });
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    uniform_list(
                        "tag-list",
                        count,
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| rows.get(i).cloned())
                                .map(|row| this.side_row(row, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&this.tag_scroll)
                    .flex_1()
                    .min_h(px(0.0)),
                )
                .children(empty)
                .into_any_element()
        };

        let build_detail = |this: &Self, tag: &str, cx: &mut Context<Self>| {
            let rows = Rc::new(this.tag_detail_rows(tag));
            let count = rows.len();
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    uniform_list(
                        "tag-notes-list",
                        count,
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| rows.get(i).cloned())
                                .map(|row| this.side_row(row, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&this.tag_notes_scroll)
                    .flex_1()
                    .min_h(px(0.0)),
                )
                .into_any_element()
        };

        if moving {
            let overview = build_overview(self, cx);
            let detail = build_detail(self, detail_tag.unwrap_or_default(), cx);
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(-drill_t))
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(overview),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(1.0 - drill_t))
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(detail),
                )
                .into_any_element()
        } else if let Some(tag) = detail_tag.filter(|_| drill_t >= 1.0) {
            build_detail(self, tag, cx)
        } else {
            build_overview(self, cx)
        }
    }

    fn side_row(&self, row: SideRow, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = cx.theme();
        let (hover, selected_bg, muted) = (t.list_hover, t.sidebar_accent, t.muted_foreground);
        let base = |id: SharedString| {
            h_flex()
                .id(id)
                .h(px(28.0))
                .w_full()
                .px_2()
                .gap_2()
                .items_center()
                .rounded(t.radius)
                .cursor_pointer()
                .text_sm()
                .text_color(t.sidebar_foreground)
        };
        let content = match row {
            SideRow::Tag(tag) => {
                let name = tag.name.clone();
                base(SharedString::from(format!("tag-{}", tag.name)))
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.selected_tag = Some(name.clone());
                        this.last_selected_tag = Some(name.clone());
                        this.tag_drill_anim.set_target(true);
                        this.kick_animation(window, cx);
                    }))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex_1()
                            .truncate()
                            .child(format!("#{}", tag.name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(tag.notes.to_string()),
                    )
                    .into_any_element()
            }
            SideRow::Back(tag, count) => base(SharedString::from("tag-back"))
                .hover(move |d| d.bg(hover))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.selected_tag = None;
                    this.tag_drill_anim.set_target(false);
                    this.kick_animation(window, cx);
                }))
                .child(icon(IconName::ChevronLeft))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .truncate()
                        .font_medium()
                        .child(format!("#{tag}")),
                )
                .child(div().text_xs().text_color(muted).child(count.to_string()))
                .into_any_element(),
            SideRow::Note(note, folder) => {
                let selected = self.selected.as_ref().is_some_and(|n| n.path == note.path);
                let path = note.path.clone();
                let note_icon = self.note_icons.get(&note.path).cloned();
                base(SharedString::from(format!(
                    "tag-note-{}",
                    note.path.to_string_lossy()
                )))
                .when(selected, |d| d.bg(selected_bg))
                .when(!selected, |d| d.hover(move |d| d.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.restore_note(&path, cx)))
                .child(match note_icon {
                    Some(emoji) => emoji_icon(emoji, self.display_scale, cx),
                    None => icon(IconName::FileText).into_any_element(),
                })
                .child(div().min_w(px(0.0)).truncate().child(note.title))
                .when(!folder.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(folder),
                    )
                })
                .into_any_element()
            }
        };
        div().w_full().py(px(1.5)).child(content).into_any_element()
    }

    fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let want_tags = self.sidebar_tab == SidebarTab::Tags;
        if self.sidebar_tab_anim.target_on() != want_tags {
            self.sidebar_tab_anim.set_target(want_tags);
            self.schedule_animation(window, cx);
        }
        let tab_t = self.sidebar_tab_anim.eased();
        let show_notes = tab_t < 1.0;
        let show_tags = tab_t > 0.0;
        let tags_pane = show_tags.then(|| self.render_tag_list(window, cx));
        let searching = !self.query.trim().is_empty();
        let tree_rows = match &self.tree {
            Some(tree) if show_notes && searching => {
                filter_rows(tree, &self.query, &self.search_collapsed)
            }
            Some(tree) if show_notes => visible_rows(tree, &self.expanded),
            _ => Vec::new(),
        };
        let mut rows: Vec<SidebarRow> = tree_rows.iter().cloned().map(SidebarRow::Tree).collect();
        if show_notes
            && let Some(rename) = self.rename.as_ref()
            && let RenameTarget::NewFolder(parent) = &rename.target
        {
            let (idx, depth) =
                new_folder_insert_pos(&tree_rows, parent, self.vault.as_ref().map(Vault::root));
            rows.insert(
                idx,
                SidebarRow::NewFolder {
                    depth,
                    input: rename.input.clone(),
                },
            );
        }
        let row_count = rows.len();
        let folder_tint_range = show_notes
            .then(|| {
                let sel = self.selected.as_ref()?;
                let root = self.vault.as_ref()?.root();
                active_folder_range(&rows, &sel.path, root)
            })
            .flatten();
        let selected_idx = show_notes
            .then(|| {
                let sel = self.selected.as_ref()?;
                rows.iter().position(|r| {
                    matches!(
                        r,
                        SidebarRow::Tree(tr)
                            if matches!(tr.kind, TreeRowKind::Note) && tr.path == sel.path
                    )
                })
            })
            .flatten();
        let tree_sel_idx = match selected_idx {
            Some(idx) => {
                let target = idx as f32;
                let row_count_changed = row_count != self.tree_sel_row_count;
                self.tree_sel_row_count = row_count;
                match self.tree_sel_idx {
                    Some(cur) if !row_count_changed && (cur - target).abs() <= 12.0 => {
                        self.tree_sel_target = target;
                        if (cur - target).abs() > 0.01 {
                            self.schedule_animation(window, cx);
                        }
                        Some(cur)
                    }
                    _ => {
                        self.tree_sel_idx = Some(target);
                        self.tree_sel_target = target;
                        Some(target)
                    }
                }
            }
            None => {
                self.tree_sel_row_count = row_count;
                self.tree_sel_idx = None;
                None
            }
        };
        let empty = self.tree.is_some() && rows.is_empty();
        let loading = self.tree.is_none() && self.status.is_none();
        let rows = Rc::new(rows);
        let vault_name = self
            .vault
            .as_ref()
            .and_then(|v| v.root().file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr("open_folder_label").to_owned());
        let empty_text = if searching {
            tr("no_matching_notes")
        } else {
            tr("no_notes")
        };
        let t = cx.theme();
        let hint = |text: &'static str| {
            div()
                .px_2()
                .py_2()
                .text_sm()
                .text_color(t.muted_foreground)
                .child(text)
        };

        let header_pl = top_bar_left_pad(cfg!(target_os = "macos"), window.is_fullscreen(), 0.0);

        v_flex()
            .flex_none()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.sidebar_border)
            // the same height as the title bar beside it
            .child(
                h_flex()
                    .items_center()
                    .h(px(34.0))
                    .flex_none()
                    .pl(px(header_pl))
                    .pr(px(HEADER_PAD_X))
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div().occlude().min_w(px(0.0)).child(
                            Button::new("open-folder")
                                .ghost()
                                .small()
                                .max_w_full()
                                .tooltip(tr("open_folder"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.choose_folder(window, cx)
                                    }),
                                )
                                .child(
                                    h_flex()
                                        .min_w(px(0.0))
                                        .gap_2()
                                        .items_center()
                                        .child(icon(IconName::Folder))
                                        .child(
                                            div()
                                                .min_w(px(0.0))
                                                .text_sm()
                                                .font_medium()
                                                .truncate()
                                                .child(vault_name),
                                        ),
                                ),
                        ),
                    ),
            )
            // the same height as the format toolbar beside it
            .child(
                h_flex()
                    .items_center()
                    .h(px(40.0))
                    .flex_none()
                    .px_2()
                    .child(
                        Input::new(&self.search)
                            .small()
                            .cleanable(true)
                            .prefix(icon(IconName::Search)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .p_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .pl_1()
                            .pt_1()
                            .child(self.render_sidebar_tabs(cx))
                            .child(
                                h_flex()
                                    .gap_0p5()
                                    .child(
                                        icon_button("search-vault", IconName::TextSearch)
                                            .tooltip(tr("vault_search"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_search(window, cx)
                                            })),
                                    )
                                    .child(
                                        icon_button("new-folder", IconName::FolderPlus)
                                            .tooltip(tr("new_folder"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let Some(vault) = this.vault.as_ref() else {
                                                    return;
                                                };
                                                let parent = target_folder(
                                                    this.selected.as_ref(),
                                                    vault.root(),
                                                );
                                                this.start_new_folder(parent, window, cx)
                                            })),
                                    )
                                    .child(
                                        icon_button("new-note", IconName::Plus)
                                            .tooltip(tr("new_note"))
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.new_note(cx)),
                                            ),
                                    ),
                            ),
                    )
                    .child({
                        let notes_pane = show_notes.then(|| {
                            let inline_rename_error =
                                self.rename.as_ref().and_then(|r| r.error.clone());
                            let danger = t.danger;
                            let selected_bg = t.sidebar_accent;
                            let folder_tint_bg = t.sidebar_accent.opacity(0.45);
                            let radius = t.radius;
                            let tree_scroll_paint = self.tree_scroll.clone();
                            let sel_pill = (folder_tint_range.is_some() || tree_sel_idx.is_some())
                                .then(|| {
                                    canvas(
                                        |bounds, _, _| bounds,
                                        move |bounds, _, window, _| {
                                            let state = tree_scroll_paint.0.borrow();
                                            let offset_y = state.base_handle.offset().y;
                                            // `ItemSize.contents.height` is `item_height * row_count`
                                            // (`ItemSize.item` is the viewport size, not a row).
                                            let stride = state
                                                .last_item_size
                                                .filter(|_| row_count > 0)
                                                .map(|s| s.contents.height / row_count as f32)
                                                .filter(|h| *h > Pixels::ZERO)
                                                .unwrap_or(px(TREE_ROW_STRIDE));
                                            drop(state);
                                            window.with_content_mask(
                                                Some(gpui::ContentMask { bounds }),
                                                |window| {
                                                    if let Some((start, end)) = folder_tint_range {
                                                        let top = bounds.origin.y
                                                            + stride * start as f32
                                                            + px(TREE_ROW_PAD_Y)
                                                            + offset_y;
                                                        let h = (stride * (end - start + 1) as f32
                                                            - px(TREE_ROW_PAD_Y * 2.0))
                                                        .max(px(TREE_ROW_HEIGHT));
                                                        let rect = gpui::Bounds::new(
                                                            gpui::point(bounds.origin.x, top),
                                                            gpui::size(bounds.size.width, h),
                                                        );
                                                        if rect.bottom() >= bounds.top()
                                                            && rect.top() <= bounds.bottom()
                                                        {
                                                            let mut q =
                                                                gpui::fill(rect, folder_tint_bg);
                                                            q.corner_radii =
                                                                gpui::Corners::all(radius);
                                                            window.paint_quad(q);
                                                        }
                                                    }
                                                    if let Some(sel_idx) = tree_sel_idx {
                                                        let pill_top = bounds.origin.y
                                                            + stride * sel_idx
                                                            + px(TREE_ROW_PAD_Y)
                                                            + offset_y;
                                                        let pill_h = (stride
                                                            - px(TREE_ROW_PAD_Y * 2.0))
                                                        .max(px(TREE_ROW_HEIGHT));
                                                        let pill = gpui::Bounds::new(
                                                            gpui::point(bounds.origin.x, pill_top),
                                                            gpui::size(bounds.size.width, pill_h),
                                                        );
                                                        if pill.bottom() >= bounds.top()
                                                            && pill.top() <= bounds.bottom()
                                                        {
                                                            let mut q =
                                                                gpui::fill(pill, selected_bg);
                                                            q.corner_radii =
                                                                gpui::Corners::all(radius);
                                                            window.paint_quad(q);
                                                        }
                                                    }
                                                },
                                            );
                                        },
                                    )
                                    .absolute()
                                    .inset_0()
                                });
                            v_flex()
                                .flex_1()
                                .min_h(px(0.0))
                                .when_some(inline_rename_error, |d, err| {
                                    d.child(
                                        div().px_2().py_1().text_xs().text_color(danger).child(err),
                                    )
                                })
                                // only the rows in view are built, however big the vault is
                                .child({
                                    let root_drop =
                                        self.vault.as_ref().map(|v| v.root().to_path_buf());
                                    let root_border = t.primary;
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .rounded(radius)
                                        .when_some(root_drop, |d, root| {
                                            let can_drop_root = root.clone();
                                            let highlight_root = root.clone();
                                            d.can_drop(move |dragged, _, _| {
                                                dragged
                                                    .downcast_ref::<DraggedTreeItem>()
                                                    .is_some_and(|item| {
                                                        item.can_move_to(&can_drop_root)
                                                    })
                                            })
                                            .drag_over::<DraggedTreeItem>(
                                                move |style, item, _, _| {
                                                    if item.can_move_to(&highlight_root) {
                                                        style.border_1().border_color(root_border)
                                                    } else {
                                                        style
                                                    }
                                                },
                                            )
                                            .on_drop(
                                                cx.listener(
                                                    move |this, item: &DraggedTreeItem, _, cx| {
                                                        this.perform_move_tree_item(
                                                            item.clone(),
                                                            root.clone(),
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            )
                                        })
                                        .children(sel_pill)
                                        .child(
                                            uniform_list(
                                                "tree-list",
                                                row_count,
                                                cx.processor(
                                                    move |this, range: Range<usize>, _, cx| {
                                                        range
                                                            .filter_map(|i| rows.get(i).cloned())
                                                            .map(|row| this.sidebar_row(row, cx))
                                                            .collect::<Vec<_>>()
                                                    },
                                                ),
                                            )
                                            .track_scroll(&self.tree_scroll)
                                            .flex_1()
                                            .min_h(px(0.0)),
                                        )
                                })
                                .when(empty, |d| d.child(hint(empty_text)))
                                .when(loading, |d| d.child(hint("Loading…")))
                                .into_any_element()
                        });
                        match (notes_pane, tags_pane) {
                            (Some(notes), Some(tags)) => div()
                                .relative()
                                .flex_1()
                                .min_h(px(0.0))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(-tab_t))
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .child(notes),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(1.0 - tab_t))
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .child(tags),
                                )
                                .into_any_element(),
                            (Some(notes), None) => div()
                                .flex_1()
                                .min_h(px(0.0))
                                .flex()
                                .flex_col()
                                .child(notes)
                                .into_any_element(),
                            (None, Some(tags)) => div()
                                .flex_1()
                                .min_h(px(0.0))
                                .flex()
                                .flex_col()
                                .child(tags)
                                .into_any_element(),
                            (None, None) => div().flex_1().min_h(px(0.0)).into_any_element(),
                        }
                    }),
            )
            // the same height as the status bar beside it, so the two line up
            .child(
                h_flex()
                    .h(px(STATUS_BAR_HEIGHT))
                    .flex_none()
                    .px_3()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("sync-status")
                            .ghost()
                            .small()
                            .child(icon(IconName::RefreshCw))
                            .label(self.git_panel.as_ref().map_or(tr("git_panel"), |panel| {
                                panel.view.read(cx).status_label()
                            }))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.toggle_git_panel(window, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("open-settings")
                            .ghost()
                            .small()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(icon(IconName::Settings))
                                    .child(tr("settings")),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sync_settings_vault(cx);
                                crate::settings::open(cx);
                            })),
                    ),
            )
    }

    /// Adds a mouse wheel step to the smooth scroll. The step becomes speed, so several steps in
    /// a row add up, and friction then slows the note down to a stop.
    fn smooth_scroll(&mut self, delta: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.read(cx).on_manual_scroll();
        }
        let speed = crate::settings::scroll_speed(cx);
        self.scroll_velocity = (self.scroll_velocity + f32::from(delta) * speed * SCROLL_FRICTION)
            .clamp(-SCROLL_MAX_SPEED, SCROLL_MAX_SPEED);
        if !self.scroll_animating {
            self.scroll_animating = true;
            // start with one frame's worth of time so the first step moves at once
            self.scroll_last = Instant::now() - Duration::from_millis(16);
            self.step_scroll(window, cx);
        }
    }

    /// One frame of the smooth scroll, advanced by the real time since the last one.
    fn step_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.read(cx).is_caret_scrolling())
        {
            self.scroll_velocity = 0.0;
            self.scroll_animating = false;
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.scroll_last).as_secs_f32().min(0.05);
        self.scroll_last = now;
        let decay = (-SCROLL_FRICTION * dt).exp();
        let travel = self.scroll_velocity * (1.0 - decay) / SCROLL_FRICTION;
        self.scroll_velocity *= decay;

        let mut offset = self.note_scroll.offset();
        let furthest = -self.note_scroll.max_offset().y;
        let wanted = offset.y + px(travel);
        offset.y = wanted.min(Pixels::ZERO).max(furthest);
        if offset.y != wanted {
            // reached the top or the bottom
            self.scroll_velocity = 0.0;
        }
        self.note_scroll.set_offset(offset);
        window.refresh();
        cx.notify();

        if self.scroll_velocity.abs() < 8.0 {
            self.scroll_velocity = 0.0;
            self.scroll_animating = false;
            return;
        }
        let this = cx.entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |this, cx| this.step_scroll(window, cx));
        });
    }

    /// The headings and the word count of the open note. They are rebuilt only when its text
    /// changed: scrolling and hovering redraw this view many times a second.
    fn outline_and_words(&self, cx: &App) -> (Rc<Vec<Heading>>, Option<usize>) {
        let Some(editor) = &self.editor else {
            return (Rc::default(), None);
        };
        let (id, version) = (editor.entity_id(), editor.read(cx).version());
        let mut cache = self.outline_cache.borrow_mut();
        let fresh = cache
            .as_ref()
            .is_some_and(|c| c.editor == id && c.version == version);
        if !fresh {
            let text = editor.read(cx).doc().text();
            let outgoing = match (self.vault.as_ref(), self.editor_note.as_ref()) {
                (Some(vault), Some(note)) => {
                    diana_core::link::note_link_entries(vault.root(), &note.path, text)
                }
                _ => Vec::new(),
            };
            *cache = Some(OutlineCache {
                editor: id,
                version,
                headings: Rc::new(headings(text)),
                words: diana_core::word_count(text),
                front: frontmatter::read(text)
                    .filter(|f| !f.is_empty())
                    .map(Rc::new),
                outgoing: Rc::new(outgoing),
            });
        }
        cache.as_ref().map_or((Rc::default(), None), |c| {
            (c.headings.clone(), Some(c.words))
        })
    }

    /// The open note's live outgoing links (as of the last `outline_and_words`).
    fn outgoing_links(&self) -> Rc<Vec<diana_core::link::NoteLink>> {
        self.outline_cache
            .borrow()
            .as_ref()
            .map_or_else(Rc::default, |c| c.outgoing.clone())
    }

    /// The open note's front matter (as of the last `outline_and_words`), when it has keys.
    fn front_matter(&self) -> Option<Rc<FrontMatter>> {
        self.outline_cache
            .borrow()
            .as_ref()
            .and_then(|c| c.front.clone())
    }

    /// The properties block to show above the text: the front matter in Live mode (or an empty
    /// properties block while adding the first property). Source mode has the front matter itself
    /// in front of it, to edit, and shows no second copy.
    fn visible_properties(&self) -> Option<Rc<FrontMatter>> {
        if self.view != ViewMode::Live {
            return None;
        }
        self.front_matter().or_else(|| {
            self.prop_edit
                .is_some()
                .then(|| Rc::new(FrontMatter::default()))
        })
    }

    /// Opens the quick properties editor (from the `/` menu): in Live mode expands the properties
    /// block at the top and focuses a new property input; in Source mode inserts or jumps to the
    /// YAML front matter.
    fn open_quick_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        if self.view == ViewMode::Live {
            self.props_open = true;
            self.scroll_velocity = 0.0;
            self.note_scroll
                .set_offset(gpui::point(Pixels::ZERO, Pixels::ZERO));
            self.start_add_property(window, cx);
            return;
        }
        let has_front = frontmatter::read(editor.read(cx).doc.text()).is_some();
        editor.update(cx, |e, cx| {
            if has_front {
                e.go_to_line(1, cx);
            } else {
                e.replace_raw_range(0..0, "---\n\n---\n\n", cx);
                e.select_range(4..4, cx);
            }
        });
        self.pending_focus = true;
        cx.notify();
    }

    /// Applies a round-trip front matter edit to the open editor as one undo step.
    fn apply_frontmatter_edit(
        &mut self,
        edit: Option<(std::ops::Range<usize>, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some((range, replacement)) = edit else {
            return;
        };
        let Some(editor) = self.editor.clone() else {
            return;
        };
        editor.update(cx, |e, cx| e.replace_raw_range(range, &replacement, cx));
        cx.notify();
    }

    fn start_edit_property_value(
        &mut self,
        key: String,
        initial: String,
        is_list: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("property_value")));
        input.update(cx, |input, cx| {
            input.set_value(initial, window, cx);
            input.focus(window, cx);
        });
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        self.prop_edit = Some(PropEdit {
            kind: PropEditKind::Value { key, is_list },
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn start_add_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("add_tag")));
        input.update(cx, |input, cx| input.focus(window, cx));
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        self.prop_edit = Some(PropEdit {
            kind: PropEditKind::AddTag,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn start_add_property(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("property_name")));
        let value_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("property_value")));
        key_input.update(cx, |input, cx| input.focus(window, cx));
        let sub = cx.subscribe(&key_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        let value_sub = cx.subscribe(&value_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        self.prop_edit = Some(PropEdit {
            kind: PropEditKind::AddProperty {
                value_input,
                _value_sub: value_sub,
            },
            input: key_input,
            _sub: sub,
        });
        cx.notify();
    }

    fn cancel_prop_edit(&mut self, cx: &mut Context<Self>) {
        if self.prop_edit.take().is_some() {
            cx.notify();
        }
    }

    fn commit_prop_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.prop_edit.take() else {
            return;
        };
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let text = editor.read(cx).doc.text().to_owned();
        let primary = edit.input.read(cx).value().to_string();
        let change = match edit.kind {
            PropEditKind::Value { key, is_list } => {
                let value = if is_list {
                    let items: Vec<String> = primary
                        .split(',')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    Value::List(items)
                } else {
                    Value::Text(primary)
                };
                frontmatter::set_property(&text, &key, &value)
            }
            PropEditKind::AddTag => frontmatter::add_tag(&text, &primary),
            PropEditKind::AddProperty { value_input, .. } => {
                let val = value_input.read(cx).value().to_string();
                let key = primary.trim();
                if key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag") {
                    let items: Vec<String> = val
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .map(|s| s.trim().trim_start_matches('#').to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    frontmatter::set_property(&text, key, &Value::List(items))
                } else {
                    frontmatter::set_property(&text, key, &Value::Text(val))
                }
            }
        };
        self.apply_frontmatter_edit(change, cx);
    }

    fn remove_frontmatter_property(&mut self, key: &str, cx: &mut Context<Self>) {
        self.prop_edit = None;
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let text = editor.read(cx).doc.text().to_owned();
        let change = frontmatter::remove_property(&text, key);
        self.apply_frontmatter_edit(change, cx);
    }

    fn remove_frontmatter_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let text = editor.read(cx).doc.text().to_owned();
        let change = frontmatter::remove_tag(&text, tag);
        self.apply_frontmatter_edit(change, cx);
    }

    /// The note's front matter above its text in Live mode: closed it is one line (the tags),
    /// open every key with its value and inline editing controls.
    fn render_properties(&self, front: &FrontMatter, cx: &Context<Self>) -> gpui::AnyElement {
        let t = cx.theme();
        let (muted, chip_bg, border, hover_bg) =
            (t.muted_foreground, t.muted, t.border, t.list_hover);
        let chip = move |text: String| {
            div()
                .px_2()
                .py_0p5()
                .rounded_full()
                .bg(chip_bg)
                .text_xs()
                .text_color(muted)
                .child(text)
        };
        let open = self.props_open;
        let tags = front.tags();
        let header = h_flex()
            .id("properties-toggle")
            .h(px(28.0))
            .gap_2()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.props_open = !this.props_open;
                if !this.props_open {
                    this.prop_edit = None;
                }
                cx.notify();
            }))
            .child(icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(div().text_xs().text_color(muted).child(tr("properties")))
            .when(!open, |d| {
                d.children(tags.iter().take(8).map(|tag| chip(format!("#{tag}"))))
            });
        let rows = open.then(|| {
            let mut tag_id = 0usize;
            let entries = front
                .entries
                .iter()
                .enumerate()
                .map(|(row_idx, (key, value))| {
                    let is_tags =
                        key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag");
                    let editing_this = matches!(
                        self.prop_edit.as_ref().map(|e| &e.kind),
                        Some(PropEditKind::Value { key: k, .. }) if k.eq_ignore_ascii_case(key)
                    );
                    let shown = if editing_this {
                        let input = self.prop_edit.as_ref().unwrap().input.clone();
                        div()
                            .max_w(px(320.0))
                            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                                if e.keystroke.key == "escape" {
                                    this.cancel_prop_edit(cx);
                                }
                            }))
                            .child(Input::new(&input).small())
                            .into_any_element()
                    } else if is_tags {
                        let adding_tag = matches!(
                            self.prop_edit.as_ref().map(|e| &e.kind),
                            Some(PropEditKind::AddTag)
                        );
                        let tag_chips = front.tags().into_iter().map(|tag| {
                            let id = tag_id;
                            tag_id += 1;
                            let tag_for_remove = tag.clone();
                            h_flex()
                                .px_2()
                                .py_0p5()
                                .gap_1()
                                .items_center()
                                .rounded_full()
                                .bg(chip_bg)
                                .text_xs()
                                .text_color(muted)
                                .child(format!("#{tag}"))
                                .child(
                                    div()
                                        .id(("prop-tag-del", id))
                                        .cursor_pointer()
                                        .rounded_sm()
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove_frontmatter_tag(&tag_for_remove, cx);
                                        }))
                                        .child(icon(IconName::X).xsmall()),
                                )
                        });
                        let add_control = if adding_tag {
                            let input = self.prop_edit.as_ref().unwrap().input.clone();
                            div()
                                .w(px(140.0))
                                .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                                    if e.keystroke.key == "escape" {
                                        this.cancel_prop_edit(cx);
                                    }
                                }))
                                .child(Input::new(&input).small())
                                .into_any_element()
                        } else {
                            div()
                                .id("prop-tag-add")
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(muted)
                                .hover(|s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_add_tag(window, cx);
                                }))
                                .child("+")
                                .into_any_element()
                        };
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .children(tag_chips)
                            .child(add_control)
                            .into_any_element()
                    } else {
                        let (initial, is_list) = match value {
                            Value::Text(text) => (text.clone(), false),
                            Value::List(items) => (items.join(", "), true),
                        };
                        let key_for_edit = key.clone();
                        let display = match value {
                            Value::Text(text) if text.is_empty() => div()
                                .text_xs()
                                .text_color(muted)
                                .child("—")
                                .into_any_element(),
                            Value::Text(text) => {
                                h_flex().child(chip(text.clone())).into_any_element()
                            }
                            Value::List(items) => h_flex()
                                .flex_wrap()
                                .gap_1()
                                .children(items.iter().cloned().map(chip))
                                .into_any_element(),
                        };
                        div()
                            .id(("prop-val", row_idx))
                            .cursor_pointer()
                            .rounded_sm()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_edit_property_value(
                                    key_for_edit.clone(),
                                    initial.clone(),
                                    is_list,
                                    window,
                                    cx,
                                );
                            }))
                            .child(display)
                            .into_any_element()
                    };
                    let key_for_del = key.clone();
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .w(px(96.0))
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .child(key.clone()),
                        )
                        .child(div().flex_1().min_w(px(0.0)).child(shown))
                        .child(
                            div()
                                .id(("prop-del", row_idx))
                                .p_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_color(muted)
                                .hover(|s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_frontmatter_property(&key_for_del, cx);
                                }))
                                .child(icon(IconName::X).xsmall()),
                        )
                });
            let footer = match self.prop_edit.as_ref() {
                Some(PropEdit {
                    kind: PropEditKind::AddProperty { value_input, .. },
                    input,
                    ..
                }) => h_flex()
                    .gap_2()
                    .pt_1()
                    .items_center()
                    .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                        if e.keystroke.key == "escape" {
                            this.cancel_prop_edit(cx);
                        }
                    }))
                    .child(div().w(px(96.0)).child(Input::new(input).small()))
                    .child(div().w(px(200.0)).child(Input::new(value_input).small()))
                    .into_any_element(),
                _ => h_flex()
                    .id("prop-add")
                    .pt_0p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(|s| s.text_color(t.foreground))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_add_property(window, cx);
                    }))
                    .child(icon(IconName::Plus).xsmall())
                    .child(tr("add_property"))
                    .into_any_element(),
            };
            crate::popover::pop_in_offset(
                v_flex()
                    .pl_6()
                    .pb_1()
                    .gap_1()
                    .children(entries)
                    .child(footer),
                "props-expand",
                -5.0,
                crate::popover::POP_DURATION,
            )
        });
        v_flex()
            .mt_3()
            .pb_1()
            .border_b_1()
            .border_color(border)
            .child(header)
            .children(rows)
            .into_any_element()
    }

    #[cfg(test)]
    fn outline_and_words_for_test(&self) -> Vec<Heading> {
        self.outline_cache
            .borrow()
            .as_ref()
            .map(|c| c.headings.to_vec())
            .unwrap_or_default()
    }

    // ---- minimal mode ------------------------------------------------------------------

    /// Turns minimal mode (the sidebar folded away) on or off, with the transition. It hides the
    /// sidebar, the title bar, the toolbar and the Git panel (each keeps its own open or
    /// closed state for when it ends) and shows the note's name above its text.
    fn set_minimal(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.minimal.target_on() == on {
            return;
        }
        self.minimal.set_target(on);
        self.remember(|c| c.minimal_mode = Some(on));
        // the peek is part of minimal mode only; it starts over each time
        self.peek.reset();
        self.peek_close = None;
        self.kick_animation(window, cx);
        self.focus_editor_or_root(window, cx);
        cx.notify();
    }

    fn toggle_minimal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_minimal(!self.minimal.target_on(), window, cx);
    }

    fn set_view(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.view != mode {
            self.view = mode;
            self.view_seq = self.view_seq.wrapping_add(1);
        }
        let live = mode == ViewMode::Live;
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, cx| e.set_live(live, cx));
        }
        cx.notify();
    }

    fn toggle_view(&mut self, cx: &mut Context<Self>) {
        self.block_menu = None;
        self.table_handle_menu = None;
        self.prop_edit = None;
        let mode = match self.view {
            ViewMode::Source => ViewMode::Live,
            ViewMode::Live => ViewMode::Source,
        };
        self.set_view(mode, cx);
    }

    /// The mouse is at the top edge or over the peek: show it, and keep it.
    fn open_peek(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.peek_close = None;
        if self.minimal.target_on() && !self.peek.target_on() {
            self.peek.set_target(true);
            self.kick_animation(window, cx);
        }
    }

    /// The mouse moved to `y` px below the top of the window. At the very top (while minimal
    /// mode is fully on) it brings the peek in; once it is below the peek the peek is hidden
    /// after a short wait. Going by the position keeps the peek steady where a hover would be
    /// lost: over the draggable title and over the buttons.
    fn on_pointer_move(&mut self, y: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        if !self.minimal.target_on() || self.minimal.eased() < 1.0 {
            return;
        }
        let y = f32::from(y);
        if y <= PEEK_ZONE_HEIGHT {
            self.open_peek(window, cx);
        } else if self.peek.target_on() {
            if y <= PEEK_HEIGHT + PEEK_SLACK {
                self.peek_close = None;
            } else if self.peek_close.is_none() {
                self.schedule_peek_close(window, cx);
            }
        }
    }

    /// The mouse left the peek: hide it after a short wait, unless it comes back (or a menu or
    /// dialog opened from it is still up).
    fn schedule_peek_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.peek_close = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PEEK_CLOSE_DELAY).await;
            this.update_in(cx, |this, window, cx| {
                this.peek_close = None;
                if !this.overlay_open() {
                    this.peek.set_target(false);
                    this.kick_animation(window, cx);
                }
            })
            .ok();
        }));
    }

    /// Starts the frame loop on the next frame without notifying synchronously (safe to call from
    /// `render`).
    fn schedule_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.animating {
            return;
        }
        self.animating = true;
        self.animation_last = Instant::now();
        let this = cx.entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |this, cx| this.tick_animation(window, cx));
        });
    }

    /// Starts the frame loop that moves the transitions along (if it is not running).
    fn kick_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.animating {
            return;
        }
        self.animating = true;
        // start with one frame's worth of time so the first step moves at once
        self.animation_last = Instant::now() - Duration::from_millis(16);
        self.tick_animation(window, cx);
    }

    /// One frame of the transitions, advanced by the real time since the last one.
    fn tick_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.animation_last)
            .as_secs_f32()
            .min(0.05);
        self.animation_last = now;
        if self.advance_animations(dt, cx) {
            window.refresh();
            let this = cx.entity();
            window.on_next_frame(move |window, cx| {
                this.update(cx, |this, cx| this.tick_animation(window, cx));
            });
        } else {
            self.animating = false;
        }
    }

    /// Moves the transitions on by `dt` seconds. Returns whether any is still going.
    fn advance_animations(&mut self, dt: f32, cx: &mut Context<Self>) -> bool {
        let before = self.note_top_in_window(cx);
        let moving_minimal = self.minimal.step(dt);
        let moving_peek = self.peek.step(dt);
        let moving_outline = self.outline_anim.step(dt);
        let moving_sidebar_tab = self.sidebar_tab_anim.step(dt);
        let moving_tag_drill = self.tag_drill_anim.step(dt);
        if !moving_tag_drill && self.selected_tag.is_none() {
            self.last_selected_tag = None;
        }
        let moving_lightbox = self.lightbox.as_mut().is_some_and(|lb| lb.advance(dt));
        let moving_tree_sel = if let Some(cur) = self.tree_sel_idx.as_mut() {
            let diff = self.tree_sel_target - *cur;
            if diff.abs() < 0.01 {
                *cur = self.tree_sel_target;
                false
            } else {
                let factor = 1.0 - (-22.0 * dt).exp();
                *cur += diff * factor;
                true
            }
        } else {
            false
        };
        let moving_indicator = if let Some(cur) = self.outline_indicator_y.as_mut() {
            let diff = self.outline_indicator_target - *cur;
            if diff.abs() < 0.25 {
                *cur = self.outline_indicator_target;
                false
            } else {
                let factor = 1.0 - (-18.0 * dt).exp();
                *cur += diff * factor;
                true
            }
        } else {
            false
        };
        // a note scrolled down keeps its text at the same screen Y while chrome, padding and the
        // title block above it change height
        let shift = self.note_top_in_window(cx) - before;
        let mut offset = self.note_scroll.offset();
        if shift != 0.0 && offset.y < Pixels::ZERO {
            offset.y = (offset.y - px(shift)).min(Pixels::ZERO);
            self.note_scroll.set_offset(offset);
            if let Some(editor) = &self.editor {
                editor.update(cx, |e, _| e.sync_scroll_y(offset.y));
            }
        }
        cx.notify();
        moving_minimal
            || moving_peek
            || moving_outline
            || moving_sidebar_tab
            || moving_tag_drill
            || moving_lightbox
            || moving_tree_sel
            || moving_indicator
    }

    /// The note's name is not shown above its text when its first line is a heading with the
    /// same words.
    fn title_duplicates(&self, cx: &App) -> bool {
        let (Some(note), Some(editor)) = (&self.selected, &self.editor) else {
            return false;
        };
        duplicates_title(editor.read(cx).doc().text(), &note.title)
    }

    /// Height of the title block at this point of the transition.
    fn title_block_height(&self, cx: &App) -> f32 {
        if self.selected.is_some() && !self.title_duplicates(cx) {
            TITLE_BLOCK_HEIGHT * self.minimal.eased()
        } else {
            0.0
        }
    }

    /// The space above the note's text inside the scroll container: its top padding and the title
    /// block.
    fn lead_height(&self, cx: &App) -> f32 {
        note_top_padding(self.minimal.eased()) + self.title_block_height(cx)
    }

    /// Distance from the top of the window to the top of the note's text (ignoring scroll): the
    /// visible part of the header chrome plus the padding and title block inside the scroll area.
    fn note_top_in_window(&self, cx: &App) -> f32 {
        HEADER_HEIGHT * (1.0 - self.minimal.eased()) + self.lead_height(cx)
    }

    // ---- the note pane -----------------------------------------------------------------

    /// The title bar of the note pane: the sidebar and mode buttons around the note's name.
    /// `peek` is the copy shown over the note in minimal mode, where the left button leaves
    /// minimal mode instead of hiding the sidebar.
    fn render_header(
        &self,
        peek: bool,
        left_pad: f32,
        words: Option<usize>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let title = self
            .selected
            .as_ref()
            .map_or_else(|| "Diana".to_owned(), |n| n.title.clone());
        let title_icon = self
            .selected
            .as_ref()
            .and_then(|n| self.note_icons.get(&n.path))
            .cloned();
        let subtitle = self.subtitle();
        let view = self.view;
        let t = cx.theme();

        let view_seq = self.view_seq;
        let seg_w = px(58.0);
        let seg_h = px(22.0);
        let seg_pad = px(2.0);
        let seg_gap = px(2.0);
        let (fg, hover_bg, pill_bg, pill_radius) =
            (t.foreground, t.secondary, t.secondary_active, t.radius);
        let to_x = match view {
            ViewMode::Source => seg_pad,
            ViewMode::Live => seg_pad + seg_w + seg_gap,
        };
        let from_x = match view {
            ViewMode::Source => seg_pad + seg_w + seg_gap,
            ViewMode::Live => seg_pad,
        };
        let pill = div()
            .absolute()
            .top(seg_pad)
            .left(to_x)
            .w(seg_w)
            .h(seg_h)
            .rounded(pill_radius)
            .bg(pill_bg);
        let pill = if view_seq > 0 {
            pill.with_animation(
                ("view-mode-pill", view_seq),
                Animation::new(Duration::from_millis(160)).with_easing(ease_in_out),
                move |el, delta| el.left(from_x + (to_x - from_x) * delta),
            )
            .into_any_element()
        } else {
            pill.into_any_element()
        };
        let mode_button =
            |id: &'static str, label: &'static str, icon: IconName, mode: ViewMode| {
                let active = view == mode;
                h_flex()
                    .id(id)
                    .relative()
                    .w(seg_w)
                    .h(seg_h)
                    .items_center()
                    .justify_center()
                    .rounded(pill_radius)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(fg)
                    .when(!active, |el| el.hover(move |d| d.bg(hover_bg)))
                    .child(icon_with_label(icon, label))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_view(mode, cx)))
            };
        // the button of minimal mode: in the peek it leaves it again
        let left = if peek {
            icon_button("toggle-minimal", IconName::Minimize2).tooltip(tr("leave_minimal"))
        } else {
            icon_button("toggle-minimal", IconName::Focus).tooltip(tr("minimal_mode"))
        }
        .on_click(cx.listener(|this, _, window, cx| this.toggle_minimal(window, cx)));

        let bar =
            h_flex()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .pr_3()
                .items_center()
                .child(div().occlude().child(left))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .window_control_area(WindowControlArea::Drag)
                        .when_some(words, |d, n| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(message(
                                        if n == 1 { "one_word" } else { "word_count" },
                                        &[("count", &n)],
                                    )),
                            )
                        })
                        .when_some(title_icon, |d, emoji| {
                            d.child(emoji_icon(emoji, self.display_scale, cx))
                        })
                        .child(div().text_sm().font_medium().truncate().child(title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .truncate()
                                .child(subtitle),
                        ),
                )
                .child(
                    h_flex()
                        .relative()
                        .occlude()
                        .p(seg_pad)
                        .gap(seg_gap)
                        .rounded(t.radius)
                        .border_1()
                        .border_color(t.border)
                        .child(pill)
                        .child(mode_button(
                            "view-source",
                            tr("source_view"),
                            IconName::Code,
                            ViewMode::Source,
                        ))
                        .child(mode_button(
                            "view-live",
                            tr("live_view"),
                            IconName::Eye,
                            ViewMode::Live,
                        )),
                )
                .when(crate::sound::settings(cx).enabled, |d| {
                    let muted = crate::sound::settings(cx).muted;
                    let sound_icon = if muted {
                        IconName::VolumeX
                    } else {
                        IconName::Volume2
                    };
                    let tip = if muted {
                        tr("typing_sound_unmute")
                    } else {
                        tr("typing_sound_mute")
                    };
                    d.child(
                        div().occlude().child(
                            icon_button("toggle-typing-sound-mute", sound_icon)
                                .tooltip(tip)
                                .selected(!muted)
                                .on_click(|_, _, cx| {
                                    crate::sound::toggle_muted(cx);
                                }),
                        ),
                    )
                })
                .child(
                    div().occlude().child(
                        icon_button("find-in-note", IconName::Search)
                            .tooltip(tr("find_in_note"))
                            .selected(self.find_bar.is_some())
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.find_bar.is_some() {
                                    this.close_find(window, cx);
                                } else {
                                    this.open_find(window, cx);
                                }
                            })),
                    ),
                )
                .child(
                    div().occlude().child(
                        icon_button("toggle-graph", IconName::Link)
                            .tooltip(tr("graph_title"))
                            .selected(self.graph.is_some())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_graph(window, cx);
                            })),
                    ),
                )
                .child(
                    div().occlude().child(
                        icon_button("toggle-outline", IconName::List)
                            .tooltip(tr("outline"))
                            .selected(self.outline_anim.target_on())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = !this.outline_anim.target_on();
                                this.outline_anim.set_target(next);
                                this.kick_animation(window, cx);
                            })),
                    ),
                )
                .when(!peek, |d| {
                    d.child(
                        div().occlude().child(
                            icon_button("toggle-git", IconName::GitBranch)
                                .tooltip("Git")
                                .selected(self.git_open)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_git_panel(window, cx)
                                })),
                        ),
                    )
                });

        let header = h_flex()
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .pl(px(left_pad))
            .bg(t.background)
            .when(!peek, |d| d.border_b_1().border_color(t.border))
            .items_center()
            .child(bar);
        if cfg!(target_os = "macos") {
            header.into_any_element()
        } else if peek {
            header.pr(px(108.0)).into_any_element()
        } else if self.git_toggled {
            let closing = !self.git_open;
            header
                .with_animation(
                    ("note-bar-pad", usize::from(closing)),
                    Animation::new(SIDEBAR_SLIDE).with_easing(ease_in_out),
                    move |h, delta| {
                        let open = if closing { 1.0 - delta } else { delta };
                        let pad = (108.0 - crate::git_panel::WIDTH * open).max(0.0);
                        h.pr(px(pad))
                    },
                )
                .into_any_element()
        } else {
            header
                .pr(px(if self.git_open { 0.0 } else { 108.0 }))
                .into_any_element()
        }
    }

    /// Floating update notice at the bottom left when a newer release is available.
    fn render_update_notice(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let release = crate::update::pending(cx)?;
        let t = cx.theme();
        Some(
            div()
                .id("update-notice")
                .absolute()
                .bottom_2()
                .left_3()
                .cursor_pointer()
                .px_1p5()
                .py_0p5()
                .rounded(t.radius)
                .bg(t.background.opacity(0.85))
                .text_xs()
                .text_color(t.primary)
                .hover(|d| d.underline())
                .child(message(
                    "release_available",
                    &[("version", &release.version)],
                ))
                .on_click(|_, _, cx| crate::settings::open(cx))
                .with_animation(
                    "update-notice-pop",
                    Animation::new(crate::popover::POP_DURATION)
                        .with_easing(crate::popover::ease_out_cubic),
                    |el, delta| el.bottom(px(8.0 - 6.0 * (1.0 - delta))).opacity(delta),
                )
                .into_any_element(),
        )
    }

    /// The note's emoji and name, large: shown above the text in minimal mode, where the title
    /// bar that normally carries them is hidden.
    fn render_title_block(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let Some(note) = &self.selected else {
            return div().into_any_element();
        };
        let icon = self.note_icons.get(&note.path).cloned();
        v_flex()
            .h(px(TITLE_BLOCK_HEIGHT))
            .flex_none()
            .child(
                h_flex()
                    .h(px(48.0))
                    .items_center()
                    .gap_3()
                    .when_some(icon, |d, emoji| {
                        d.child(emoji_icon_sized(emoji, 30.0, self.display_scale, cx))
                    })
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(30.0))
                            .font_bold()
                            .truncate()
                            .child(note.title.clone()),
                    ),
            )
            .into_any_element()
    }

    fn render_note_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (heads, words) = self.outline_and_words(cx);
        // the heading the top of the view is under (or the first one before any)
        let active_heading = active_heading(
            &heads,
            self.editor.as_ref().and_then(|e| e.read(cx).top_line()),
        );
        let indicator_y = if heads.is_empty() {
            0.0
        } else {
            let target_y = active_heading as f32 * OUTLINE_ROW_HEIGHT;
            match self.outline_indicator_y {
                None => {
                    self.outline_indicator_y = Some(target_y);
                    self.outline_indicator_target = target_y;
                    target_y
                }
                Some(cur) => {
                    self.outline_indicator_target = target_y;
                    if (cur - target_y).abs() > 0.25 {
                        self.schedule_animation(window, cx);
                    }
                    cur
                }
            }
        };
        // how far into minimal mode the transition is: 0 normal, 1 minimal
        let m = self.minimal.eased();
        let rest = 1.0 - m;
        let top_pad = note_top_padding(m);
        let has_links = !self.backlinks.is_empty() || !self.outgoing_links().is_empty();
        let outline_col = (!heads.is_empty() || has_links).then(|| {
            self.render_outline(
                &heads,
                active_heading,
                indicator_y,
                self.outline_anim.eased(),
                top_pad,
                cx,
            )
        });
        let show_title = m > 0.0 && self.selected.is_some() && !self.title_duplicates(cx);
        // the front matter was read with the outline just above; Source mode shows it as text
        let front = self.visible_properties();
        let wheel = cx.entity();
        let pointer = cx.entity();
        let t = cx.theme();

        let bottom_pad = if self.selected.is_some() {
            let scroll_h = self.note_scroll.bounds().size.height;
            let vh = if scroll_h > px(1.0) {
                scroll_h
            } else {
                window.viewport_size().height
            };
            let typewriter = cx
                .try_global::<crate::editor::TypewriterMode>()
                .is_some_and(|t| t.0);
            crate::editor::bottom_overscroll(vh, typewriter)
        } else {
            px(48.0)
        };

        let body = div()
            .id("note-scroll")
            .track_scroll(&self.note_scroll)
            // pictures can be dropped anywhere on the note, not just on its text
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                this.on_files_dropped(files, window, cx)
            }))
            .flex_1()
            .min_w(px(0.0))
            .overflow_y_scroll()
            .px(px(28.0))
            .pt(px(top_pad))
            .pb(bottom_pad)
            .child(
                div()
                    .w_full()
                    .when_some(crate::settings::editor_width(cx).max_width_px(), |d, w| {
                        d.max_w(px(w))
                    })
                    .mx_auto()
                    .when(show_title, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .overflow_hidden()
                                .h(px(TITLE_BLOCK_HEIGHT * m))
                                .opacity(m)
                                .child(self.render_title_block(cx)),
                        )
                    })
                    .when_some(self.status.clone(), |d, status| {
                        d.child(div().mb_3().text_sm().text_color(t.danger).child(status))
                    })
                    .when(self.selected.is_none(), |d| {
                        d.child(
                            div()
                                .text_color(t.muted_foreground)
                                .child(tr("select_note")),
                        )
                    })
                    .when_some(front.clone(), |d, front| {
                        d.child(self.render_properties(&front, cx))
                    })
                    .when_some(self.editor.clone(), |d, editor| {
                        let lh = crate::settings::line_height(cx);
                        let body_size = crate::settings::font_size(cx);
                        let source_size = (body_size - 2.0).max(11.0);
                        let body_font = crate::settings::editor_body_font(cx);
                        let code_font = crate::settings::editor_code_font(cx);
                        let has_front = front.is_some();
                        let note_anim_id = ("note-fade", editor.entity_id().as_u64());
                        d.child(
                            div()
                                .when(has_front, |d| d.mt_3())
                                .text_color(t.foreground)
                                .map(|d| match self.view {
                                    ViewMode::Source => d
                                        .font(code_font)
                                        .text_size(px(source_size))
                                        .line_height(px((source_size * lh).round())),
                                    ViewMode::Live => d
                                        .when_some(body_font, |d, font| d.font(font))
                                        .text_size(px(body_size))
                                        .line_height(px((body_size * lh).round())),
                                })
                                .child(editor)
                                .with_animation(
                                    note_anim_id,
                                    Animation::new(Duration::from_millis(90))
                                        .with_easing(crate::popover::ease_out_cubic),
                                    |el, delta| el.opacity(delta),
                                ),
                        )
                    }),
            );

        // the title bar, folded away as minimal mode comes in
        let fullscreen = window.is_fullscreen();
        let chrome = (m < 1.0).then(|| {
            let left_pad =
                top_bar_left_pad(cfg!(target_os = "macos"), fullscreen, SIDEBAR_WIDTH * rest);
            v_flex()
                .flex_none()
                .overflow_hidden()
                .h(px(HEADER_HEIGHT * rest))
                .opacity(rest)
                .child(self.render_header(false, left_pad, words, cx))
        });
        // the peek: the title bar and toolbar over the note, from the top edge (it is shown and
        // hidden by `on_pointer_move`, from where the mouse is, not from hover: a hover is lost
        // over the draggable title and over buttons, and the peek would flicker)
        let minimal_on = self.minimal.target_on() && m >= 1.0;
        let shown = self.peek.eased();
        let peek = (minimal_on && shown > 0.0).then(|| {
            let left_pad = top_bar_left_pad(cfg!(target_os = "macos"), fullscreen, 0.0);
            div()
                .id("peek")
                .occlude()
                .absolute()
                .top(px(-PEEK_HEIGHT * (1.0 - shown)))
                .left_0()
                .right_0()
                .h(px(PEEK_HEIGHT))
                .opacity(shown)
                .bg(t.background)
                .border_b_1()
                .border_color(t.border)
                .child(self.render_header(true, left_pad, words, cx))
        });

        let scroll_shadow_handle = self.note_scroll.clone();
        let dark_theme = t.is_dark();
        let scroll_shadow = (rest > 0.0).then(|| {
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let scrolled =
                        (-f32::from(scroll_shadow_handle.offset().y)).clamp(0.0, 20.0) / 20.0;
                    if scrolled <= 0.0 {
                        return;
                    }
                    let alpha = scrolled * rest * if dark_theme { 0.34 } else { 0.09 };
                    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                        let bar = gpui::Bounds::new(
                            gpui::point(bounds.origin.x, bounds.origin.y - px(2.0)),
                            gpui::size(bounds.size.width, px(2.0)),
                        );
                        window.paint_drop_shadows(
                            bar,
                            gpui::Corners::default(),
                            &[gpui::BoxShadow {
                                color: gpui::hsla(0.0, 0.0, 0.0, alpha),
                                offset: gpui::point(Pixels::ZERO, px(2.0)),
                                blur_radius: px(8.0),
                                spread_radius: Pixels::ZERO,
                                inset: false,
                            }],
                        );
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(12.0))
        });

        let bg = t.background;
        let pet_cfg = crate::pet::settings(cx);
        let show_pet = pet_cfg.enabled && !pet_cfg.species.is_empty();
        let (perches, scroll_y) = if show_pet && pet_cfg.roam_blocks {
            self.editor.as_ref().map_or_else(
                || (Vec::new(), Pixels::ZERO),
                |ed| {
                    let e = ed.read(cx);
                    (e.visible_perches(), e.scroll_offset_y())
                },
            )
        } else {
            (Vec::new(), Pixels::ZERO)
        };
        self.pet.update(cx, |p, cx| {
            p.sync_config(
                show_pet,
                &pet_cfg.species,
                pet_cfg.prop_mode,
                pet_cfg.style,
                pet_cfg.roam_blocks,
                cx,
            );
            p.sync_world(perches, scroll_y, cx);
        });
        let pet_view = show_pet.then(|| self.pet.clone());

        let weather_cfg = crate::weather::settings(cx);
        if weather_cfg.precip != diana_core::weather::Precip::None
            || weather_cfg.wind != diana_core::weather::Wind::None
            || self.weather.read(cx).is_active()
        {
            let (perches, column) = self.editor.as_ref().map_or_else(
                || (Vec::new(), None),
                |ed| {
                    let e = ed.read(cx);
                    (e.visible_perches(), e.text_column())
                },
            );
            let dark = cx.theme().is_dark();
            self.weather
                .update(cx, |w, cx| w.sync(weather_cfg, dark, perches, column, cx));
        } else {
            self.weather
                .update(cx, |w, cx| w.sync(weather_cfg, false, Vec::new(), None, cx));
        }
        let weather_view = self.weather.clone();

        v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .bg(bg)
            .children(chrome)
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .items_stretch()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .child(weather_view)
                            .child(body)
                            .children(scroll_shadow)
                            .children(pet_view)
                            .when_some(self.find_bar.as_ref(), |d, fb| {
                                let base_top = 8.0 + 36.0 * m;
                                d.child(
                                    div()
                                        .absolute()
                                        // below the window buttons in minimal mode
                                        .top(px(base_top))
                                        .right_4()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(fb.view.clone())
                                        .with_animation(
                                            "find-bar-pop",
                                            Animation::new(crate::popover::POP_DURATION)
                                                .with_easing(crate::popover::ease_out_cubic),
                                            move |el, delta| {
                                                el.top(px(base_top - 8.0 * (1.0 - delta)))
                                                    .opacity(delta)
                                            },
                                        ),
                                )
                            }),
                    )
                    .children(outline_col)
                    // A mouse wheel moves the note in steps; catch those before the scroll area
                    // does and glide instead. Touchpads send pixels and keep the normal path.
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                window.on_mouse_event(
                                    move |event: &ScrollEvent, phase, window, cx| {
                                        // a menu or dialog over the note scrolls on its own
                                        if phase == DispatchPhase::Capture
                                            && bounds.contains(&event.position)
                                            && {
                                                let ws = wheel.read(cx);
                                                !ws.overlay_open() && ws.slash_menu.is_none()
                                            }
                                        {
                                            if event.delta.precise() {
                                                if let Some(editor) = &wheel.read(cx).editor {
                                                    editor.read(cx).on_manual_scroll();
                                                }
                                            } else {
                                                let dy =
                                                    event.delta.pixel_delta(window.line_height()).y;
                                                cx.stop_propagation();
                                                wheel.update(cx, |this, cx| {
                                                    this.smooth_scroll(dy, window, cx)
                                                });
                                            }
                                        }
                                    },
                                );
                                // where the mouse is decides whether the peek shows (the
                                // pane starts at the top of the window)
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, window, cx| {
                                        if phase == DispatchPhase::Bubble {
                                            pointer.update(cx, |this, cx| {
                                                this.on_pointer_move(event.position.y, window, cx)
                                            });
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    ),
            )
            .children(self.render_update_notice(cx))
            .children(peek)
    }

    /// The outline column on the right of the note: short ticks when narrow, titles when wide.
    /// `expand` is the eased transition from 0.0 (collapsed) to 1.0 (expanded).
    fn render_outline(
        &self,
        heads: &[Heading],
        active_heading: usize,
        indicator_y: f32,
        expand: f32,
        top: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let (primary, line, muted) = (t.primary, t.border, t.muted_foreground);
        let width = OUTLINE_COLLAPSED + (OUTLINE_EXPANDED - OUTLINE_COLLAPSED) * expand;
        let show_expanded = expand > 0.01;
        let show_ticks = expand < 0.99;

        let make_row = |id_prefix: &'static str, i: usize, heading_line: usize| {
            div()
                .id((id_prefix, i))
                .flex()
                .items_center()
                .h(px(OUTLINE_ROW_HEIGHT))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.scroll_velocity = 0.0;
                    this.scroll_animating = false;
                    if let Some(editor) = &this.editor {
                        editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
                        editor.read(cx).focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                }))
        };

        let backlink_entries = &self.backlinks;
        let outgoing_entries = self.outgoing_links();
        let has_any_links = !backlink_entries.is_empty() || !outgoing_entries.is_empty();

        let expanded_view = show_expanded.then(|| {
            let hover = t.list_hover;
            let radius = t.radius;
            let danger = t.danger;
            let headings_section = (!heads.is_empty()).then(|| {
                let rows = heads.iter().enumerate().map(|(i, h)| {
                    let active = i == active_heading;
                    let level = usize::from(h.level);
                    make_row("outline", i, h.line)
                        .pl(px(8.0 + (level - 1) as f32 * 10.0))
                        .border_l(px(1.5))
                        .border_color(line)
                        .text_xs()
                        .text_color(if active { primary } else { muted })
                        .child(div().min_w(px(0.0)).truncate().child(h.text.clone()))
                });
                v_flex().relative().children(rows).child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(indicator_y + 4.0))
                        .w(px(2.0))
                        .h(px(OUTLINE_ROW_HEIGHT - 8.0))
                        .rounded_full()
                        .bg(primary),
                )
            });
            let backlinks_section = (|| {
                if backlink_entries.is_empty() {
                    return None;
                }
                let tree = self.tree.as_ref()?;
                let entries: Vec<_> = backlink_entries
                    .iter()
                    .filter_map(|entry| {
                        let note = tree.find_note(&entry.source)?.clone();
                        Some((note, entry.clone()))
                    })
                    .collect();
                if entries.is_empty() {
                    return None;
                }
                let with_sep = !heads.is_empty();
                Some(
                    v_flex()
                        .when(with_sep, |d| {
                            d.mt_4().pt_3().border_t_1().border_color(line)
                        })
                        .gap_1()
                        .child(div().px_1().text_xs().text_color(muted).child(format!(
                            "{} ({})",
                            tr("backlinks"),
                            entries.len()
                        )))
                        .children(entries.into_iter().enumerate().map(|(i, (note, entry))| {
                            let jump_note = note.clone();
                            let title = match &entry.anchor {
                                Some(anchor) => format!("{} #{anchor}", note.title),
                                None => note.title.clone(),
                            };
                            let snippet = entry.snippet.clone();
                            v_flex()
                                .id(("backlink", i))
                                .px_1p5()
                                .py_1()
                                .gap_0p5()
                                .rounded(radius)
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .text_xs()
                                        .text_color(primary)
                                        .child(icon(IconName::Link).xsmall().text_color(muted))
                                        .child(div().min_w(px(0.0)).truncate().child(title)),
                                )
                                .when(!snippet.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .pl(px(18.0))
                                            .text_size(px(11.0))
                                            .text_color(muted)
                                            .truncate()
                                            .child(snippet),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.jump_to_backlink(jump_note.clone(), entry.clone(), cx);
                                }))
                        })),
                )
            })();
            let outgoing_section = (|| {
                if outgoing_entries.is_empty() {
                    return None;
                }
                let tree = self.tree.as_ref()?;
                let with_sep = !heads.is_empty() || backlinks_section.is_some();
                let count = outgoing_entries.len();
                Some(
                    v_flex()
                        .when(with_sep, |d| {
                            d.mt_4().pt_3().border_t_1().border_color(line)
                        })
                        .gap_1()
                        .child(div().px_1().text_xs().text_color(muted).child(format!(
                            "{} ({})",
                            tr("outgoing_links"),
                            count
                        )))
                        .children(outgoing_entries.iter().enumerate().map(|(i, entry)| {
                            let found = tree.find_note(&entry.target).cloned();
                            let exists = found.is_some();
                            let base_title = found.as_ref().map_or_else(
                                || {
                                    entry
                                        .target
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| {
                                            entry.target.to_string_lossy().into_owned()
                                        })
                                },
                                |n| n.title.clone(),
                            );
                            let label = match &entry.anchor {
                                Some(anchor) => format!("{base_title} #{anchor}"),
                                None => base_title,
                            };
                            let target_path = found.map(|n| n.path);
                            let anchor = entry.anchor.clone();
                            let line_no = entry.line;
                            h_flex()
                                .id(("outgoing-link", i))
                                .h(px(OUTLINE_ROW_HEIGHT))
                                .px_1p5()
                                .gap_1p5()
                                .items_center()
                                .rounded(radius)
                                .cursor_pointer()
                                .text_xs()
                                .text_color(if exists { muted } else { danger })
                                .hover(move |d| d.bg(hover))
                                .child(
                                    icon(if exists {
                                        IconName::ExternalLink
                                    } else {
                                        IconName::Link
                                    })
                                    .xsmall()
                                    .text_color(if exists { muted } else { danger }),
                                )
                                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                                .when(!exists, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(10.0))
                                            .text_color(danger)
                                            .child(tr("link_broken_badge")),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(path) = &target_path {
                                        this.pending_anchor =
                                            anchor.clone().map(|a| (path.clone(), a));
                                        this.restore_note(path, cx);
                                    } else if let Some(editor) = &this.editor {
                                        this.scroll_velocity = 0.0;
                                        this.scroll_animating = false;
                                        editor.update(cx, |e, cx| e.go_to_line_smooth(line_no, cx));
                                        editor.read(cx).focus_handle(cx).focus(window, cx);
                                        cx.notify();
                                    }
                                }))
                        })),
                )
            })();
            v_flex()
                .w(px(OUTLINE_EXPANDED))
                .opacity(expand)
                .children(headings_section)
                .children(backlinks_section)
                .children(outgoing_section)
        });

        let ticks_view = show_ticks.then(|| {
            let rows = heads.iter().enumerate().map(|(i, h)| {
                let active = i == active_heading;
                let level = usize::from(h.level);
                let tick = match level {
                    1 => 18.0,
                    2 => 12.0,
                    _ => 8.0,
                };
                make_row("outline-tick", i, h.line).justify_end().child(
                    div().w(px(tick)).h(px(2.5)).rounded_full().bg(if active {
                        primary
                    } else {
                        line
                    }),
                )
            });
            v_flex()
                .when(show_expanded, |d| d.absolute().top_0().right_0())
                .w(px(OUTLINE_COLLAPSED))
                .opacity(1.0 - expand)
                .children(rows)
                .when(has_any_links, |d| {
                    d.child(
                        div()
                            .id("outline-links-tick")
                            .flex()
                            .items_center()
                            .justify_end()
                            .h(px(OUTLINE_ROW_HEIGHT))
                            .when(!heads.is_empty(), |d| d.mt_2())
                            .cursor_pointer()
                            .text_color(muted)
                            .child(icon(IconName::Link).xsmall())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.outline_anim.set_target(true);
                                this.kick_animation(window, cx);
                            })),
                    )
                })
        });

        div()
            .id("outline")
            .flex_none()
            .w(px(width))
            .mr_3()
            .pt(px(top))
            .overflow_y_scroll()
            .overflow_x_hidden()
            .child(
                div()
                    .relative()
                    .w_full()
                    .children(expanded_view)
                    .children(ticks_view),
            )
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

/// Opens a local attachment file with the operating system's default application.
/// Scans every note in `vault` (except `skip_path`, which is handled in-memory when open) and
/// atomically rewrites standard Markdown links affected by `renames`. Returns `(files, links)`.
fn rewrite_vault_links(
    vault: &Vault,
    renames: &[(PathBuf, PathBuf)],
    skip_path: Option<&Path>,
) -> (usize, usize) {
    if renames.is_empty() {
        return (0, 0);
    }
    let Ok(notes) = vault.list_notes() else {
        return (0, 0);
    };
    let mut files_updated = 0usize;
    let mut links_updated = 0usize;
    for note in notes {
        if skip_path.is_some_and(|p| p == note.path) {
            continue;
        }
        let old_path = renames
            .iter()
            .find(|(_, new_p)| *new_p == note.path)
            .map_or(note.path.as_path(), |(old_p, _)| old_p.as_path());
        let Ok(bytes) = std::fs::read(&note.path) else {
            continue;
        };
        let Ok(raw) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let (has_bom, body) = match raw.strip_prefix('\u{FEFF}') {
            Some(stripped) => (true, stripped),
            None => (false, raw),
        };
        let rewrites = diana_core::link::rewrite_links_in_text(
            vault.root(),
            old_path,
            &note.path,
            body,
            renames,
        );
        if rewrites.is_empty() {
            continue;
        }
        let updated = diana_core::link::apply_link_rewrites(body, &rewrites);
        let out_str = if has_bom {
            format!("\u{FEFF}{updated}")
        } else {
            updated
        };
        if vault.write(&note, &out_str).is_ok() {
            files_updated += 1;
            links_updated += rewrites.len();
        }
    }
    (files_updated, links_updated)
}

fn open_local_file(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = std::process::Command::new("xdg-open").arg(path).spawn();
    status.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

    struct Fixture {
        dir: tempfile::TempDir,
        ws: Entity<Workspace>,
        vault: Vault,
    }

    fn open_vault<'a>(
        files: &[(&str, &[u8])],
        cx: &'a mut TestAppContext,
    ) -> (Fixture, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::editor::init(cx);
        });
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let vault = Vault::open(dir.path()).unwrap();
        let v = vault.clone();
        let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(Some(Ok(v)), window, cx));
        cx.run_until_parked();
        (Fixture { dir, ws, vault }, cx)
    }

    fn note(f: &Fixture, name: &str) -> Note {
        Note {
            path: f.dir.path().join(name),
            title: name.trim_end_matches(".md").to_owned(),
        }
    }

    fn open_note(f: &Fixture, name: &str, cx: &mut VisualTestContext) {
        let n = note(f, name);
        f.ws.update(cx, |w, cx| w.select_note(n, cx));
        cx.run_until_parked();
    }

    fn type_text(f: &Fixture, text: &str, cx: &mut VisualTestContext) {
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.edit(cx, |d, now| d.insert(text, now)));
    }

    fn save_state(f: &Fixture, cx: &VisualTestContext) -> SaveState {
        f.ws.read_with(cx, |w, _| w.save.clone())
    }

    #[test]
    fn new_notes_go_in_the_selected_notes_folder() {
        let root = Path::new("/v");
        let note = Note {
            path: PathBuf::from("/v/Work/Projects/a.md"),
            title: "a".into(),
        };
        assert_eq!(
            target_folder(Some(&note), root),
            PathBuf::from("/v/Work/Projects")
        );
        assert_eq!(target_folder(None, root), PathBuf::from("/v"));
    }

    #[gpui::test]
    fn new_note_is_created_opened_and_never_overwrites(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("Untitled.md", b"mine"), ("Work/x.md", b"x")], cx);
        open_note(&f, "Work/x.md", cx);
        f.ws.update(cx, |w, cx| w.new_note(cx));
        cx.run_until_parked();
        let created = f.dir.path().join("Work").join("Untitled.md");
        assert!(created.exists());
        assert_eq!(fs::read(f.dir.path().join("Untitled.md")).unwrap(), b"mine");
        let selected = f.ws.read_with(cx, |w, _| w.selected.clone()).unwrap();
        assert_eq!(selected.path, created);
        assert!(f.ws.read_with(cx, |w, _| w.editor.is_some()));
        // from the root, with the first name taken
        f.ws.update(cx, |w, cx| {
            w.selected = None;
            w.editor = None;
            w.new_note(cx)
        });
        cx.run_until_parked();
        assert!(f.dir.path().join("Untitled 2.md").exists());
    }

    #[gpui::test]
    fn new_note_starts_inline_rename_and_escape_cancels(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        f.ws.update(cx, |w, cx| w.new_note(cx));
        cx.run_until_parked();
        let created = f.dir.path().join("Untitled.md");
        f.ws.read_with(cx, |w, cx| {
            let rename = w
                .rename
                .as_ref()
                .expect("new note should start inline rename");
            assert!(rename.target.is_note_path(&created));
            assert!(!w.overlay_open());
            assert_eq!(rename.input.read(cx).value().as_ref(), "Untitled");
        });
        // Escape cancels inline rename without deleting or renaming the note
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| {
            assert!(w.rename.is_none());
        });
        assert!(created.exists());
    }

    fn start_rename(f: &Fixture, name: &str, to: &str, cx: &mut VisualTestContext) {
        let n = note(f, name);
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.start_rename(n, window, cx)));
        let to = to.to_owned();
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| {
                let input = w.rename.as_ref().unwrap().input.clone();
                input.update(cx, |i, cx| i.set_value(to, window, cx));
            })
        });
        f.ws.update(cx, |w, cx| w.commit_rename(cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn renaming_the_open_note_saves_it_first_and_reopens_it(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        open_note(&f, "a.md", cx);
        type_text(&f, "!", cx);
        start_rename(&f, "a.md", "b", cx);
        assert!(!f.dir.path().join("a.md").exists());
        assert_eq!(fs::read(f.dir.path().join("b.md")).unwrap(), b"!a");
        f.ws.read_with(cx, |w, _| {
            assert!(w.rename.is_none());
            assert_eq!(w.selected.as_ref().unwrap().title, "b");
            assert!(w.editor.is_some());
            assert_eq!(w.tree.as_ref().unwrap().notes[0].title, "b");
        });
    }

    #[gpui::test]
    fn a_refused_rename_keeps_the_dialog_open_with_the_reason(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a"), ("b.md", b"b")], cx);
        start_rename(&f, "a.md", "b", cx);
        f.ws.read_with(cx, |w, _| {
            assert!(w.rename.as_ref().unwrap().error.is_some());
        });
        assert!(f.dir.path().join("a.md").exists());
        assert_eq!(fs::read(f.dir.path().join("b.md")).unwrap(), b"b");
    }

    #[gpui::test]
    fn deleting_the_open_note_closes_it(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a"), ("b.md", b"b")], cx);
        open_note(&f, "a.md", cx);
        let n = note(&f, "a.md");
        f.ws.update(cx, |w, cx| {
            w.delete = Some(n);
            w.commit_delete(cx)
        });
        cx.run_until_parked();
        assert!(!f.dir.path().join("a.md").exists());
        f.ws.read_with(cx, |w, _| {
            assert!(w.selected.is_none() && w.editor.is_none());
            assert_eq!(w.tree.as_ref().unwrap().notes.len(), 1);
        });
    }

    /// Fills the open name dialog with `name` and confirms it.
    fn confirm_name(f: &Fixture, name: &str, cx: &mut VisualTestContext) {
        let name = name.to_owned();
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| {
                let input = w.rename.as_ref().unwrap().input.clone();
                input.update(cx, |i, cx| i.set_value(name, window, cx));
            })
        });
        f.ws.update(cx, |w, cx| w.commit_rename(cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_new_folder_is_created_and_shown(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        let root = f.dir.path().to_path_buf();
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.start_new_folder(root.clone(), window, cx))
        });
        confirm_name(&f, "Projects", cx);
        assert!(f.dir.path().join("Projects").is_dir());
        f.ws.read_with(cx, |w, _| {
            assert!(w.rename.is_none());
            assert_eq!(w.tree.as_ref().unwrap().folders[0].name, "Projects");
        });
        // a taken name keeps the inline input open with the reason
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.start_new_folder(root.clone(), window, cx))
        });
        confirm_name(&f, "Projects", cx);
        f.ws.read_with(cx, |w, _| {
            assert!(w.rename.as_ref().unwrap().error.is_some());
            assert!(!w.overlay_open());
        });
    }

    #[gpui::test]
    fn creating_nested_folder_expands_parents_inline_and_switches_to_notes_tab(
        cx: &mut TestAppContext,
    ) {
        let (f, cx) = open_vault(&[("Work/a.md", b"a")], cx);
        let root = f.dir.path().to_path_buf();
        let work = root.join("Work");
        f.ws.update(cx, |w, _| {
            w.sidebar_tab = SidebarTab::Tags;
            w.expanded.clear();
        });
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.start_new_folder(work.clone(), window, cx))
        });
        f.ws.read_with(cx, |w, _| {
            assert!(w.sidebar_tab == SidebarTab::Notes);
            assert!(w.expanded.contains(&work));
            assert!(!w.overlay_open());
            let rows = visible_rows(w.tree.as_ref().unwrap(), &w.expanded);
            assert_eq!(new_folder_insert_pos(&rows, &root, Some(&root)), (0, 0));
            assert_eq!(new_folder_insert_pos(&rows, &work, Some(&root)), (1, 1));
        });
        confirm_name(&f, "2026/Q4", cx);
        let q4 = work.join("2026").join("Q4");
        assert!(q4.is_dir());
        f.ws.read_with(cx, |w, _| {
            assert!(w.rename.is_none());
            assert!(w.expanded.contains(&work));
            assert!(w.expanded.contains(&work.join("2026")));
            assert!(!w.expanded.contains(&root));
            assert!(w.expanded.iter().all(|p| p.starts_with(&root)));
        });
        // blurring an empty new-folder input cancels it
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.start_new_folder(work.clone(), window, cx))
        });
        f.ws.update(cx, |w, cx| w.on_rename_blur(cx));
        f.ws.read_with(cx, |w, _| {
            assert!(w.rename.is_none());
        });
    }

    #[test]
    fn active_folder_range_covers_direct_parent_and_collapses_to_visible_ancestor() {
        let root = PathBuf::from("vault");
        let work = root.join("Work");
        let y2026 = work.join("2026");
        let q4 = y2026.join("Q4.md");
        let plan = y2026.join("plan.md");
        let inbox = work.join("inbox.md");
        let readme = root.join("readme.md");

        let folder = |path: &PathBuf, depth: usize, expanded: bool| {
            SidebarRow::Tree(TreeRow {
                path: path.clone(),
                label: path.file_name().unwrap().to_string_lossy().into_owned(),
                depth,
                kind: TreeRowKind::Folder { expanded },
            })
        };
        let note = |path: &PathBuf, depth: usize| {
            SidebarRow::Tree(TreeRow {
                path: path.clone(),
                label: path.file_stem().unwrap().to_string_lossy().into_owned(),
                depth,
                kind: TreeRowKind::Note,
            })
        };

        // Expanded tree: Work(0), 2026(1), Q4(2), plan(2), inbox(1), readme(0)
        let rows = vec![
            folder(&work, 0, true),
            folder(&y2026, 1, true),
            note(&q4, 2),
            note(&plan, 2),
            note(&inbox, 1),
            note(&readme, 0),
        ];
        assert_eq!(active_folder_range(&rows, &q4, &root), Some((1, 3)));
        assert_eq!(active_folder_range(&rows, &inbox, &root), Some((0, 4)));
        assert_eq!(active_folder_range(&rows, &readme, &root), None);

        // Direct parent 2026 collapsed: Work(0), 2026(1), inbox(1), readme(0)
        let collapsed_direct = vec![
            folder(&work, 0, true),
            folder(&y2026, 1, false),
            note(&inbox, 1),
            note(&readme, 0),
        ];
        assert_eq!(
            active_folder_range(&collapsed_direct, &q4, &root),
            Some((1, 1))
        );

        // Top ancestor Work collapsed: Work(0), readme(0)
        let collapsed_top = vec![folder(&work, 0, false), note(&readme, 0)];
        assert_eq!(
            active_folder_range(&collapsed_top, &q4, &root),
            Some((0, 0))
        );
    }

    #[gpui::test]
    fn renaming_a_folder_reopens_the_open_note_inside_it(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("Work/x.md", b"x"), ("Work/Deep/y.md", b"y")], cx);
        open_note(&f, "Work/x.md", cx);
        type_text(&f, "!", cx);
        let work = f.dir.path().join("Work");
        f.ws.update(cx, |w, _| w.expanded.insert(work.join("Deep")));
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.start_rename_folder(work.clone(), window, cx))
        });
        confirm_name(&f, "Job", cx);
        assert!(!work.exists());
        assert_eq!(
            fs::read(f.dir.path().join("Job").join("x.md")).unwrap(),
            b"!x"
        );
        f.ws.read_with(cx, |w, _| {
            assert_eq!(
                w.selected.as_ref().unwrap().path,
                f.dir.path().join("Job").join("x.md")
            );
            assert!(w.editor.is_some());
            assert!(w.expanded.contains(&f.dir.path().join("Job").join("Deep")));
            assert_eq!(w.tree.as_ref().unwrap().folders[0].name, "Job");
        });
    }

    #[gpui::test]
    fn deleting_a_folder_closes_the_open_note_inside_it(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("Work/x.md", b"x"), ("keep.md", b"k")], cx);
        open_note(&f, "Work/x.md", cx);
        let work = f.dir.path().join("Work");
        f.ws.update(cx, |w, cx| {
            w.delete_folder = Some(work.clone());
            w.commit_delete_folder(cx)
        });
        cx.run_until_parked();
        assert!(!work.exists());
        assert!(f.dir.path().join("keep.md").exists());
        f.ws.read_with(cx, |w, _| {
            assert!(w.selected.is_none() && w.editor.is_none());
            assert!(w.tree.as_ref().unwrap().folders.is_empty());
        });
    }

    #[gpui::test]
    fn a_note_link_opens_the_note_and_a_broken_one_says_so(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(
            &[
                ("Work/x.md", b"[b](../b%20c.md) [gone](nope.md)"),
                ("b c.md", b"b"),
            ],
            cx,
        );
        open_note(&f, "Work/x.md", cx);
        // Ctrl-click inside the first link, then inside the second
        for at in [1, 21] {
            // reopening the note made a new editor
            let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
            // what the mouse handler does with the press
            editor.update(cx, |e, cx| {
                if let crate::editor::Press::NoteLink(address) = e.press(at, 1, false, true, cx) {
                    e.request_note_link(address, cx);
                }
            });
            cx.run_until_parked();
            if at == 1 {
                f.ws.read_with(cx, |w, _| {
                    assert_eq!(
                        w.selected.as_ref().unwrap().path,
                        f.dir.path().join("b c.md")
                    );
                });
                open_note(&f, "Work/x.md", cx);
            }
        }
        f.ws.read_with(cx, |w, _| {
            let open = w.selected.as_ref().unwrap();
            assert_eq!(open.path, f.dir.path().join("Work").join("x.md"));
            assert!(w.status.as_ref().unwrap().contains("nope.md"));
        });
    }

    #[test]
    fn a_heading_with_the_notes_name_makes_the_title_block_redundant() {
        assert!(duplicates_title("# Reading\n\ntext", "Reading"));
        assert!(duplicates_title("\n\n  # Reading #  \nx", "Reading"));
        assert!(!duplicates_title("# Reading list", "Reading"));
        assert!(!duplicates_title("text\n# Reading", "Reading"));
        assert!(!duplicates_title("## Reading", "Reading"));
        assert!(!duplicates_title("", "Reading"));
        assert!(!duplicates_title("#Reading", "Reading"));
    }

    #[test]
    fn the_space_above_the_note_grows_with_minimal_mode() {
        assert_eq!(note_top_padding(0.0), NOTE_TOP);
        assert_eq!(note_top_padding(1.0), NOTE_TOP_MINIMAL);
        assert!(note_top_padding(0.5) > NOTE_TOP && note_top_padding(0.5) < NOTE_TOP_MINIMAL);
    }

    /// Switches minimal mode and lets the whole transition run.
    fn minimal(f: &Fixture, on: bool, cx: &mut VisualTestContext) {
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.set_minimal(on, window, cx)));
        f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
    }

    #[gpui::test]
    fn a_notes_properties_are_read_from_its_front_matter_and_follow_edits(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(
            &[
                ("a.md", b"---\ntags: [x, y]\nauthor: Ann\n---\ntext"),
                ("b.md", b"no front matter"),
            ],
            cx,
        );
        open_note(&f, "a.md", cx);
        let front =
            |f: &Fixture, cx: &VisualTestContext| f.ws.read_with(cx, |w, _| w.front_matter());
        let fm = front(&f, cx).expect("front matter");
        assert_eq!(fm.tags(), ["x", "y"]);
        assert_eq!(fm.get("author"), Some(&Value::Text("Ann".into())));
        // closed it is a row, and the toggle only changes how it shows
        f.ws.update(cx, |w, cx| {
            w.props_open = true;
            cx.notify()
        });
        cx.run_until_parked();
        // the block follows the text: the key typed in the note shows up
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.select_range(4..4, cx));
        type_text(&f, "tags: [z]\n", cx);
        cx.run_until_parked();
        assert!(front(&f, cx).unwrap().tags().contains(&"z".to_owned()));
        // Source mode shows the front matter as text, not a second copy of it
        assert!(f.ws.read_with(cx, |w, _| w.visible_properties().is_some()));
        cx.dispatch_action(ToggleView);
        assert!(f.ws.read_with(cx, |w, _| w.visible_properties().is_none()));
        cx.dispatch_action(ToggleView);
        assert!(f.ws.read_with(cx, |w, _| w.visible_properties().is_some()));
        // a note without any has no block
        open_note(&f, "b.md", cx);
        assert!(front(&f, cx).is_none());
    }

    #[gpui::test]
    fn inline_property_edits_update_front_matter_and_preserve_body(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(
            &[("a.md", b"---\ntags: [rust]\nauthor: Ann\n---\nHello body")],
            cx,
        );
        open_note(&f, "a.md", cx);
        f.ws.update(cx, |w, cx| {
            let text = w.editor.as_ref().unwrap().read(cx).doc.text().to_owned();
            w.apply_frontmatter_edit(frontmatter::add_tag(&text, "gpui"), cx);
        });
        cx.run_until_parked();
        let text = f.ws.read_with(cx, |w, cx| {
            w.editor.as_ref().unwrap().read(cx).doc.text().to_owned()
        });
        assert_eq!(
            text,
            "---\ntags: [rust, gpui]\nauthor: Ann\n---\nHello body"
        );
        f.ws.update(cx, |w, cx| {
            w.remove_frontmatter_tag("rust", cx);
        });
        f.ws.update(cx, |w, cx| {
            w.remove_frontmatter_property("author", cx);
        });
        cx.run_until_parked();
        let text = f.ws.read_with(cx, |w, cx| {
            w.editor.as_ref().unwrap().read(cx).doc.text().to_owned()
        });
        assert_eq!(text, "---\ntags: [gpui]\n---\nHello body");
    }

    #[gpui::test]
    fn the_tag_index_follows_the_vault_and_saves(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(
            &[
                ("a.md", b"#rust and #idea"),
                ("Work/b.md", b"---\ntags: [rust]\n---\ntext"),
                ("c.md", b"nothing"),
            ],
            cx,
        );
        let names = |f: &Fixture, cx: &VisualTestContext| {
            f.ws.read_with(cx, |w, _| {
                w.tag_index
                    .tags()
                    .into_iter()
                    .map(|t| (t.name, t.notes))
                    .collect::<Vec<_>>()
            })
        };
        // read in the background once the tree is there
        assert_eq!(
            names(&f, cx),
            [("rust".to_owned(), 2), ("idea".to_owned(), 1)]
        );
        // a save brings the new tags of the note
        open_note(&f, "c.md", cx);
        type_text(&f, "#fresh ", cx);
        f.ws.update(cx, |w, cx| w.flush_save(cx));
        cx.run_until_parked();
        assert!(names(&f, cx).contains(&("fresh".to_owned(), 1)));
        // a note changed outside is read again, a deleted one is forgotten
        fs::write(f.dir.path().join("a.md"), b"#other").unwrap();
        fs::remove_file(f.dir.path().join("Work").join("b.md")).unwrap();
        f.ws.update(cx, |w, cx| {
            w.apply_changes(
                watched(
                    &[
                        f.dir.path().join("a.md"),
                        f.dir.path().join("Work").join("b.md"),
                    ],
                    true,
                ),
                cx,
            )
        });
        cx.run_until_parked();
        let now = names(&f, cx);
        assert!(now.contains(&("other".to_owned(), 1)) && now.contains(&("fresh".to_owned(), 1)));
        assert!(
            !now.iter().any(|(n, _)| n == "rust" || n == "idea"),
            "{now:?}"
        );
    }

    #[gpui::test]
    fn clicking_a_tag_shows_its_notes_in_the_sidebar(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(
            &[
                ("a.md", b"text #rust here"),
                ("Work/b.md", b"#rust"),
                ("c.md", b"#other"),
            ],
            cx,
        );
        open_note(&f, "a.md", cx);
        minimal(&f, true, cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.request_tag("rust".to_owned(), cx));
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| {
            assert!(w.sidebar_tab == SidebarTab::Tags);
            assert_eq!(w.selected_tag.as_deref(), Some("rust"));
            // the sidebar was folded away: it comes back to show them
            assert!(!w.minimal.target_on());
            let rows = w.side_rows();
            assert!(matches!(&rows[0], SideRow::Back(t, 2) if t == "rust"));
            let titles: Vec<_> = rows[1..]
                .iter()
                .map(|r| match r {
                    SideRow::Note(n, folder) => (n.title.clone(), folder.clone()),
                    _ => panic!("only notes after the way back"),
                })
                .collect();
            assert_eq!(
                titles,
                [
                    ("a".to_owned(), String::new()),
                    ("b".to_owned(), "Work".to_owned())
                ]
            );
        });
        // with no tag chosen the rows are the tags, narrowed by the search box
        f.ws.update(cx, |w, _| {
            w.selected_tag = None;
            w.query = "oth".to_owned();
        });
        f.ws.read_with(cx, |w, _| {
            let rows = w.side_rows();
            assert_eq!(rows.len(), 1);
            assert!(matches!(&rows[0], SideRow::Tag(t) if t.name == "other"));
        });
    }

    #[gpui::test]
    fn pasted_and_dropped_images_are_stored_beside_the_note_and_linked(cx: &mut TestAppContext) {
        use diana_core::attachment::ImageSource;
        let (f, cx) = open_vault(&[("Work/n.md", b"before after")], cx);
        // a file from outside the vault, to be dropped
        let outside = tempfile::tempdir().unwrap();
        let photo = outside.path().join("my photo.PNG");
        fs::write(&photo, b"photo").unwrap();
        open_note(&f, "Work/n.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.select_range(7..7, cx));
        editor.update(cx, |e, cx| {
            e.request_images(
                vec![
                    ImageSource::Bytes {
                        extension: "png".to_owned(),
                        bytes: vec![7, 7],
                    },
                    ImageSource::File(photo.clone()),
                    // a directory: refused, and said so
                    ImageSource::File(outside.path().to_path_buf()),
                ],
                cx,
            )
        });
        // the work is done off the UI thread
        for _ in 0..50 {
            cx.run_until_parked();
            if editor.read_with(cx, |e, _| e.doc().text().contains("![")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let assets = f.dir.path().join("Work").join("assets");
        let mut names: Vec<_> = fs::read_dir(&assets)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(
            names
                .iter()
                .any(|n| n.starts_with("Pasted image ") && n.ends_with(".png"))
        );
        assert!(names.contains(&"my photo.png".to_owned()));
        assert_eq!(fs::read(assets.join("my photo.png")).unwrap(), b"photo");
        // the Markdown went in at the caret, one line each, as one text
        let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
        assert!(
            text.starts_with("before ![](assets/Pasted%20image%20"),
            "{text}"
        );
        assert!(
            text.contains("\n![my photo](assets/my%20photo.png)after"),
            "{text}"
        );
        assert!(f.ws.read_with(cx, |w, _| {
            w.status
                .as_ref()
                .is_some_and(|s| s.contains("not a regular file"))
        }));
    }

    #[gpui::test]
    fn a_clicked_picture_opens_in_a_lightbox_that_escape_closes(cx: &mut TestAppContext) {
        /// A 1x1 PNG.
        const PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xDA, 0x63, 0x64, 0x60, 0xF8, 0x5F, 0x0F, 0x00, 0x02, 0x87, 0x01, 0x80, 0xEB, 0x47,
            0xBA, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let (f, cx) = open_vault(&[("n.md", b"![pic](p.png)\n\nbelow"), ("p.png", PNG)], cx);
        open_note(&f, "n.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        // the caret is below the picture, so it is drawn; let it load
        editor.update(cx, |e, cx| e.select_range(15..15, cx));
        for _ in 0..5 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        let middle = editor.read_with(cx, |e, _| e.picture_middle_for_test());
        let middle = middle.expect("the picture was loaded and drawn");
        assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(middle, cx)));
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| {
            assert!(w.lightbox.is_some());
            assert!(
                w.overlay_open(),
                "the wheel and the menus see it as an overlay"
            );
            assert_eq!(w.lightbox.as_ref().unwrap().current().alt, "pic");
        });
        // Escape closes it
        cx.simulate_keystrokes("escape");
        f.ws.read_with(cx, |w, _| assert!(w.lightbox.is_none()));
        // and so does opening another note while it is up
        assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(middle, cx)));
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| assert!(w.lightbox.is_some()));
        f.ws.update(cx, |w, cx| w.close_note(cx));
        f.ws.read_with(cx, |w, _| assert!(w.lightbox.is_none()));
    }

    #[gpui::test]
    fn files_dropped_on_the_note_are_added_or_refused_with_a_message(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"text")], cx);
        let outside = tempfile::tempdir().unwrap();
        let picture = outside.path().join("p.png");
        fs::write(&picture, b"png").unwrap();
        let other = outside.path().join("a.pdf");
        fs::write(&other, b"pdf").unwrap();
        let drop = |f: &Fixture, paths: &[&std::path::Path], cx: &mut VisualTestContext| {
            let files = ExternalPaths(paths.iter().map(|p| p.to_path_buf()).collect());
            cx.update(|window, cx| {
                f.ws.update(cx, |w, cx| w.on_files_dropped(&files, window, cx))
            });
            for _ in 0..50 {
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let status = |f: &Fixture, cx: &VisualTestContext| {
            f.ws.read_with(cx, |w, _| w.status.as_ref().map(|s| s.to_string()))
        };
        // no note open: say so
        drop(&f, &[&picture], cx);
        assert!(status(&f, cx).unwrap().contains("Open a note first"));
        // a directory is refused with a message
        open_note(&f, "n.md", cx);
        let subdir = outside.path().join("sub");
        fs::create_dir(&subdir).unwrap();
        f.ws.update(cx, |w, _| w.status = None);
        drop(&f, &[&subdir], cx);
        assert!(status(&f, cx).is_some());
        assert!(!f.dir.path().join("assets").exists());
        // both pictures and other files are stored next to the note and linked in it
        f.ws.update(cx, |w, _| w.status = None);
        drop(&f, &[&picture, &other], cx);
        assert!(f.dir.path().join("assets").join("p.png").exists());
        assert!(f.dir.path().join("assets").join("a.pdf").exists());
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
        assert!(text.contains("![p](assets/p.png)"), "{text}");
        assert!(text.contains("[a.pdf](assets/a.pdf)"), "{text}");
        assert_eq!(status(&f, cx), None);
    }

    #[gpui::test]
    fn slash_properties_opens_quick_property_editor(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"hello")], cx);
        open_note(&f, "n.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.insert_text("\n/prop", cx));
        cx.run_until_parked();
        f.ws.update(cx, |w, cx| w.on_slash_picked(SlashAction::Properties, cx));
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| {
            assert!(w.props_open);
            assert!(matches!(
                w.prop_edit.as_ref().map(|p| &p.kind),
                Some(PropEditKind::AddProperty { .. })
            ));
            assert!(w.visible_properties().is_some());
        });
    }

    #[gpui::test]
    fn card_settings_follow_the_handle_block_instead_of_the_caret(cx: &mut TestAppContext) {
        let source = "> [!note] First\n> One\n\n> [!tip] Second\n> Two";
        let (f, cx) = open_vault(&[("n.md", source.as_bytes())], cx);
        open_note(&f, "n.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        let caret = source.find("Second").unwrap() + 3;
        editor.update(cx, |e, cx| e.select_range(caret..caret, cx));
        f.ws.update(cx, |w, cx| {
            w.block_menu = Some((0, gpui::point(px(100.0), px(150.0))));
            w.block_menu_page = BlockMenuPage::Callout;
            w.apply_callout_settings(
                0,
                CalloutUpdate {
                    color: Some(Some(CalloutColor::Purple)),
                    ..Default::default()
                },
                cx,
            );
        });
        cx.run_until_parked();
        editor.read_with(cx, |e, _| {
            let text = e.doc().text();
            assert_eq!(
                text,
                "> [!note|color=purple] First\n> One\n\n> [!tip] Second\n> Two"
            );
            assert_eq!(e.doc().selection().head, text.find("Second").unwrap() + 3);
        });
        f.ws.read_with(cx, |w, _| {
            assert!(w.block_menu_page == BlockMenuPage::Callout && w.block_menu.is_some())
        });
        editor.update(cx, |e, cx| {
            e.edit(cx, |doc, _| {
                doc.undo();
            })
        });
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().text().to_owned()),
            source
        );
    }

    #[gpui::test]
    fn a_right_click_in_a_table_cell_opens_the_table_menu(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"intro\n\n| a | b |\n|---|---|\n| 1 | 2 |")], cx);
        open_note(&f, "n.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.select_range(0..0, cx));
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
        }
        let inside = editor.read_with(cx, |e, _| e.table_cell_position_for_test());
        let inside = inside.expect("the table is laid out");
        let event = gpui::MouseDownEvent {
            button: MouseButton::Right,
            position: inside,
            modifiers: gpui::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| e.on_right_mouse_down(&event, window, cx))
        });
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| {
            assert_eq!(w.table_menu, Some(inside));
            assert!(w.overlay_open());
        });
        // one of its entries edits the table and closes the menu
        editor.update(cx, |e, cx| e.table_op(TableOp::InsertRowBelow, cx));
        let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
        assert!(text.ends_with("| 1 | 2 |\n|  |  |"), "{text}");
    }

    #[gpui::test]
    fn minimal_mode_shows_the_note_name_unless_the_text_has_it(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"text"), ("b.md", b"# b\ntext")], cx);
        open_note(&f, "a.md", cx);
        let height = |f: &Fixture, cx: &VisualTestContext| {
            f.ws.read_with(cx, |w, cx| (w.title_block_height(cx), w.lead_height(cx)))
        };
        assert_eq!(height(&f, cx), (0.0, NOTE_TOP));
        minimal(&f, true, cx);
        assert_eq!(
            height(&f, cx),
            (TITLE_BLOCK_HEIGHT, NOTE_TOP_MINIMAL + TITLE_BLOCK_HEIGHT)
        );
        // a note that opens with its own name as a heading does not repeat it
        open_note(&f, "b.md", cx);
        assert_eq!(height(&f, cx).0, 0.0);
        minimal(&f, false, cx);
        assert_eq!(height(&f, cx), (0.0, NOTE_TOP));
        f.ws.read_with(cx, |w, _| assert!(!w.minimal.target_on()));
    }

    #[gpui::test]
    fn the_transition_keeps_a_scrolled_note_where_it_is(cx: &mut TestAppContext) {
        // long enough to scroll, or the draw puts the offset back to 0
        let long = "line\n".repeat(300);
        let dup_long = format!("# b\n{long}");
        let (f, cx) = open_vault(
            &[("a.md", long.as_bytes()), ("b.md", dup_long.as_bytes())],
            cx,
        );
        open_note(&f, "a.md", cx);
        let editor_y = |f: &Fixture, cx: &mut VisualTestContext| -> Pixels {
            cx.run_until_parked();
            f.ws.read_with(cx, |w, cx| {
                w.editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .last_bounds()
                    .unwrap()
                    .origin
                    .y
            })
        };
        f.ws.update(cx, |w, cx| {
            w.note_scroll.set_offset(gpui::point(px(0.0), px(-200.0)));
            cx.notify();
        });
        let y_normal = editor_y(&f, cx);
        // midway through the transition and once settled, the editor stays at the same screen Y
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.set_minimal(true, window, cx)));
        f.ws.update(cx, |w, cx| w.advance_animations(MINIMAL_SECONDS * 0.5, cx));
        let y_mid = editor_y(&f, cx);
        assert!(
            (y_mid - y_normal).abs() < px(0.5),
            "midway jump: y_normal={y_normal:?}, y_mid={y_mid:?}"
        );
        f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
        let offset = f.ws.read_with(cx, |w, _| w.note_scroll.offset().y);
        // chrome shrank by HEADER_HEIGHT while top_pad + title_block grew; net screen shift is
        // TITLE_BLOCK_HEIGHT + (NOTE_TOP_MINIMAL - NOTE_TOP - HEADER_HEIGHT) = TITLE_BLOCK_HEIGHT
        let grown = TITLE_BLOCK_HEIGHT + NOTE_TOP_MINIMAL - NOTE_TOP - HEADER_HEIGHT;
        assert_eq!(offset, px(-200.0 - grown));
        let y_minimal = editor_y(&f, cx);
        assert!(
            (y_minimal - y_normal).abs() < px(0.5),
            "minimal jump: y_normal={y_normal:?}, y_minimal={y_minimal:?}"
        );
        minimal(&f, false, cx);
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_scroll.offset().y),
            px(-200.0)
        );
        let y_back = editor_y(&f, cx);
        assert!(
            (y_back - y_normal).abs() < px(0.5),
            "return jump: y_normal={y_normal:?}, y_back={y_back:?}"
        );
        // a note at the top stays at the top
        f.ws.update(cx, |w, _| {
            w.note_scroll.set_offset(gpui::point(px(0.0), px(0.0)))
        });
        minimal(&f, true, cx);
        assert_eq!(f.ws.read_with(cx, |w, _| w.note_scroll.offset().y), px(0.0));
        minimal(&f, false, cx);
        // a note whose first heading duplicates its title does not move vertically even at y = 0
        open_note(&f, "b.md", cx);
        let y_dup_normal = editor_y(&f, cx);
        minimal(&f, true, cx);
        assert!((editor_y(&f, cx) - y_dup_normal).abs() < px(0.5));
        minimal(&f, false, cx);
        assert!((editor_y(&f, cx) - y_dup_normal).abs() < px(0.5));
    }

    #[gpui::test]
    fn the_peek_comes_and_goes_and_starts_over_with_minimal_mode(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"text")], cx);
        open_note(&f, "a.md", cx);
        // there is no peek outside minimal mode
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_peek(window, cx)));
        f.ws.read_with(cx, |w, _| assert!(!w.peek.target_on()));
        minimal(&f, true, cx);
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_peek(window, cx)));
        f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
        f.ws.read_with(cx, |w, _| assert_eq!(w.peek.eased(), 1.0));
        // the mouse leaves: it waits, then goes
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.schedule_peek_close(window, cx)));
        cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
        cx.run_until_parked();
        f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
        f.ws.read_with(cx, |w, _| assert_eq!(w.peek.eased(), 0.0));
        // leaving minimal mode drops an open peek at once
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_peek(window, cx)));
        f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
        minimal(&f, false, cx);
        f.ws.read_with(cx, |w, _| {
            assert!(!w.peek.target_on() && w.peek.eased() == 0.0)
        });
    }

    /// The mouse moves to `y` px below the top of the window.
    fn pointer(f: &Fixture, y: f32, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.on_pointer_move(px(y), window, cx))
        });
    }

    #[gpui::test]
    fn the_peek_follows_where_the_mouse_is(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"text")], cx);
        open_note(&f, "a.md", cx);
        let shown = |f: &Fixture, cx: &mut VisualTestContext| {
            f.ws.update(cx, |w, cx| w.advance_animations(10.0, cx));
            f.ws.read_with(cx, |w, _| w.peek.eased() == 1.0)
        };
        // not in normal mode, and not while the transition is still going
        pointer(&f, 2.0, cx);
        assert!(!shown(&f, cx));
        minimal(&f, true, cx);
        // away from the top edge: nothing
        pointer(&f, 300.0, cx);
        assert!(!shown(&f, cx));
        // at the top edge: it comes in, and stays while the mouse is on it
        pointer(&f, 2.0, cx);
        assert!(shown(&f, cx));
        pointer(&f, HEADER_HEIGHT, cx);
        pointer(&f, PEEK_HEIGHT, cx);
        f.ws.read_with(cx, |w, _| assert!(w.peek_close.is_none()));
        // well below it: it goes after the wait
        pointer(&f, 300.0, cx);
        f.ws.read_with(cx, |w, _| assert!(w.peek_close.is_some()));
        cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
        cx.run_until_parked();
        assert!(!shown(&f, cx));
        // back on it before the wait is over: it stays
        pointer(&f, 2.0, cx);
        assert!(shown(&f, cx));
        pointer(&f, 300.0, cx);
        pointer(&f, 20.0, cx);
        cx.executor().advance_clock(PEEK_CLOSE_DELAY * 2);
        cx.run_until_parked();
        assert!(shown(&f, cx));
    }

    #[gpui::test]
    fn the_view_shortcut_switches_between_live_and_source(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"text")], cx);
        open_note(&f, "a.md", cx);
        f.ws.read_with(cx, |w, _| assert!(w.view == ViewMode::Live));
        cx.dispatch_action(ToggleView);
        f.ws.read_with(cx, |w, _| {
            assert!(w.view == ViewMode::Source);
        });
        cx.dispatch_action(ToggleView);
        f.ws.read_with(cx, |w, _| assert!(w.view == ViewMode::Live));
    }

    fn pick(f: &Fixture, target: PickerTarget, event: PickerEvent, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.open_emoji_picker(target, window, cx))
        });
        let view =
            f.ws.read_with(cx, |w, _| w.emoji_picker.as_ref().map(|p| p.view.clone()));
        let view = view.expect("the picker opened");
        view.update(cx, |_, cx| cx.emit(event));
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.emoji_picker.is_none()));
    }

    fn search_panel(f: &Fixture, cx: &mut VisualTestContext) -> Entity<SearchPanel> {
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.open_search(window, cx)));
        f.ws.read_with(cx, |w, _| w.search_panel.as_ref().map(|p| p.view.clone()))
            .expect("the panel opened")
    }

    fn selection_text(f: &Fixture, cx: &mut VisualTestContext) -> String {
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.read_with(cx, |e, _| {
            let range = e.doc().selection().range();
            e.doc().text()[range].to_owned()
        })
    }

    #[gpui::test]
    fn typing_in_the_search_panel_lists_the_matches(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(
            &[
                ("a.md", b"one\nfind me"),
                ("b.md", b"nothing"),
                ("c.md", b"Find"),
            ],
            cx,
        );
        let panel = search_panel(&f, cx);
        let input = panel.read_with(cx, |p, _| p.input.clone());
        cx.update(|window, cx| input.update(cx, |i, cx| i.set_value("find", window, cx)));
        // `set_value` is silent; a keystroke would report the change
        panel.update(cx, |p, cx| p.query_changed(cx));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let (hits, notes) = panel.read_with(cx, |p, _| {
            let hits = p
                .rows
                .iter()
                .filter(|r| matches!(r, crate::search_panel::Row::Hit { .. }))
                .count();
            let notes = p.rows.len() - hits;
            (hits, notes)
        });
        assert_eq!((hits, notes), (2, 2));
    }

    #[gpui::test]
    fn the_search_includes_unsaved_edits_and_can_use_a_regex(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"plain"), ("b.md", b"Find")], cx);
        open_note(&f, "a.md", cx);
        type_text(&f, "find7 ", cx);
        let panel = search_panel(&f, cx);
        let input = panel.read_with(cx, |p, _| p.input.clone());
        let hits = |cx: &mut VisualTestContext, query: &str| {
            let query = query.to_owned();
            cx.update(|window, cx| input.update(cx, |i, cx| i.set_value(query, window, cx)));
            panel.update(cx, |p, cx| p.query_changed(cx));
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            panel.read_with(cx, |p, _| {
                p.rows
                    .iter()
                    .filter(|r| matches!(r, crate::search_panel::Row::Hit { .. }))
                    .count()
            })
        };
        // the typed text is not on disk, yet it is found next to the other note's hit
        assert_eq!(hits(cx, "find"), 2);
        // match case: only `Find` in b.md
        panel.update(cx, |p, _| p.options.case_sensitive = true);
        assert_eq!(hits(cx, "find"), 1);
        assert_eq!(hits(cx, "Find"), 1);
        // regular expression
        panel.update(cx, |p, _| {
            p.options.case_sensitive = false;
            p.options.regex = true;
        });
        assert_eq!(hits(cx, r"find\d"), 1);
        // a broken expression lists nothing instead of failing
        assert_eq!(hits(cx, "find("), 0);
    }

    #[gpui::test]
    fn escape_closes_the_search_panel(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"one")], cx);
        open_note(&f, "a.md", cx);
        let _panel = search_panel(&f, cx);
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_none()));
    }

    #[gpui::test]
    fn the_search_shortcut_opens_and_closes_the_panel(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"one")], cx);
        open_note(&f, "a.md", cx);
        // the shortcut reaches the window from wherever the focus is; here, the editor
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
        cx.dispatch_action(FindInVault);
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_some()));
        cx.dispatch_action(FindInVault);
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_none()));
    }

    #[gpui::test]
    fn ctrl_space_opens_and_closes_the_search_panel(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"one")], cx);
        cx.update(|_, cx| init(cx));
        // no click, no focus: this is the app right after start
        cx.simulate_keystrokes("ctrl-space");
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_some()));
        cx.simulate_keystrokes("ctrl-space");
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_none()));
    }

    #[gpui::test]
    fn shift_f_and_p_open_search_while_editor_has_focus(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"hello world")], cx);
        cx.update(|_, cx| {
            crate::editor::init(cx);
            init(cx);
        });
        open_note(&f, "a.md", cx);
        let editor_focus = f.ws.read_with(cx, |w, cx| {
            w.editor.as_ref().unwrap().read(cx).focus_handle(cx)
        });
        cx.update(|window, cx| editor_focus.focus(window, cx));
        cx.run_until_parked();

        cx.simulate_keystrokes(command!("shift-f"));
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_some()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_none()));

        cx.simulate_keystrokes(command!("p"));
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_some()));
    }

    #[gpui::test]
    fn a_click_outside_closes_the_search_panel(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"one")], cx);
        open_note(&f, "a.md", cx);
        let _panel = search_panel(&f, cx);
        cx.run_until_parked();
        cx.simulate_click(
            gpui::point(gpui::px(300.0), gpui::px(900.0)),
            gpui::Modifiers::default(),
        );
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_none()));
    }

    #[gpui::test]
    fn choosing_a_match_opens_the_note_and_selects_it(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"first"), ("b.md", b"say needle now")], cx);
        open_note(&f, "a.md", cx);
        let panel = search_panel(&f, cx);
        let b = note(&f, "b.md");
        panel.update(cx, |_, cx| {
            cx.emit(SearchEvent::Open {
                note: b,
                range: 4..10,
            })
        });
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.search_panel.is_none()));
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.selected.clone()).unwrap().title,
            "b"
        );
        assert_eq!(selection_text(&f, cx), "needle");
    }

    #[gpui::test]
    fn choosing_a_match_in_the_open_note_just_selects_it(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"say needle now")], cx);
        open_note(&f, "a.md", cx);
        let panel = search_panel(&f, cx);
        let a = note(&f, "a.md");
        panel.update(cx, |_, cx| {
            cx.emit(SearchEvent::Open {
                note: a,
                range: 4..10,
            })
        });
        cx.run_until_parked();
        assert_eq!(selection_text(&f, cx), "needle");
    }

    #[gpui::test]
    fn a_picked_emoji_is_inserted_at_the_caret_as_its_own_undo_step(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        open_note(&f, "a.md", cx);
        pick(
            &f,
            PickerTarget::Insert,
            PickerEvent::Picked("🚀".into()),
            cx,
        );
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().text().to_owned()),
            "🚀a"
        );
        editor.update(cx, |e, cx| {
            e.edit(cx, |d, _| {
                d.undo();
            })
        });
        assert_eq!(editor.read_with(cx, |e, _| e.doc().text().to_owned()), "a");
    }

    #[gpui::test]
    fn the_emoji_picker_needs_an_open_note_to_insert_into(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| {
                w.open_emoji_picker(PickerTarget::Insert, window, cx)
            })
        });
        assert!(f.ws.read_with(cx, |w, _| w.emoji_picker.is_none()));
    }

    #[gpui::test]
    fn the_icon_picker_sets_replaces_and_removes_the_icon_in_the_database(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        let a = note(&f, "a.md");
        pick(
            &f,
            PickerTarget::Icon(a.clone()),
            PickerEvent::Picked("📚".into()),
            cx,
        );
        assert!(f.dir.path().join("a.md").exists());
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&a.path).cloned()),
            Some("📚".to_owned())
        );
        pick(
            &f,
            PickerTarget::Icon(a.clone()),
            PickerEvent::Picked("🎉".into()),
            cx,
        );
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&a.path).cloned()),
            Some("🎉".to_owned())
        );
        let db = VaultDb::open(f.dir.path()).unwrap();
        assert_eq!(db.icon("a.md").unwrap().as_deref(), Some("🎉"));

        pick(&f, PickerTarget::Icon(a.clone()), PickerEvent::Removed, cx);
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&a.path).cloned()),
            None
        );
        assert_eq!(db.icon("a.md").unwrap(), None);
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.tree.as_ref().unwrap().notes[0].title.clone()),
            "a"
        );
    }

    #[gpui::test]
    fn renaming_a_note_keeps_its_database_icon(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a"), ("b.md", b"b")], cx);
        let a = note(&f, "a.md");
        let b = note(&f, "b.md");
        pick(
            &f,
            PickerTarget::Icon(a.clone()),
            PickerEvent::Picked("📚".into()),
            cx,
        );
        pick(
            &f,
            PickerTarget::Icon(b.clone()),
            PickerEvent::Picked("📚".into()),
            cx,
        );
        assert_eq!(f.ws.read_with(cx, |w, _| w.note_icons.len()), 2);
        f.ws.update(cx, |w, cx| w.perform_rename(a, "c".into(), cx));
        cx.run_until_parked();
        let c_path = f.dir.path().join("c.md");
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&c_path).cloned()),
            Some("📚".to_owned())
        );
        let db = VaultDb::open(f.dir.path()).unwrap();
        assert_eq!(db.icon("a.md").unwrap(), None);
        assert_eq!(db.icon("c.md").unwrap().as_deref(), Some("📚"));
    }

    #[gpui::test]
    fn folder_icon_sets_persists_follows_rename_and_removes(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("work/a.md", b"a")], cx);
        let work = f.dir.path().join("work");
        pick(
            &f,
            PickerTarget::FolderIcon(work.clone()),
            PickerEvent::Picked("📁".into()),
            cx,
        );
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&work).cloned()),
            Some("📁".to_owned())
        );
        let db = VaultDb::open(f.dir.path()).unwrap();
        assert_eq!(db.icon("work").unwrap().as_deref(), Some("📁"));

        // Renaming the folder preserves its icon in both memory and SQLite.
        f.ws.update(cx, |w, cx| {
            w.perform_rename_folder(work.clone(), "projects".into(), cx)
        });
        cx.run_until_parked();
        let projects = f.dir.path().join("projects");
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&work).cloned()),
            None
        );
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&projects).cloned()),
            Some("📁".to_owned())
        );
        assert_eq!(db.icon("work").unwrap(), None);
        assert_eq!(db.icon("projects").unwrap().as_deref(), Some("📁"));

        // Removing the folder icon clears it from memory and SQLite.
        pick(
            &f,
            PickerTarget::FolderIcon(projects.clone()),
            PickerEvent::Removed,
            cx,
        );
        assert_eq!(
            f.ws.read_with(cx, |w, _| w.note_icons.get(&projects).cloned()),
            None
        );
        assert_eq!(db.icon("projects").unwrap(), None);
    }

    #[gpui::test]
    fn toggling_a_folder_while_searching_keeps_the_normal_open_set(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("A/x.md", b"x")], cx);
        f.ws.update(cx, |w, cx| {
            let before = w.expanded.clone();
            let folder = w.tree.as_ref().unwrap().folders[0].path.clone();
            w.query = "x".into();
            w.toggle_folder(&folder, cx);
            assert_eq!(
                w.expanded, before,
                "the normal open folders are not touched"
            );
            assert!(w.search_collapsed.contains(&folder));
            w.query.clear();
            w.toggle_folder(&folder, cx);
            assert_ne!(
                w.expanded, before,
                "without a search the normal list changes"
            );
        });
    }

    #[test]
    fn the_active_heading_is_the_last_one_above_the_top_of_the_view() {
        let heading = |line| Heading {
            level: 1,
            text: String::new(),
            line,
        };
        let heads = [heading(0), heading(10), heading(20)];
        assert_eq!(active_heading(&heads, None), 0);
        assert_eq!(active_heading(&heads, Some(0)), 0);
        assert_eq!(active_heading(&heads, Some(9)), 0);
        assert_eq!(active_heading(&heads, Some(10)), 1);
        assert_eq!(active_heading(&heads, Some(500)), 2);
        assert_eq!(
            active_heading(&[heading(5)], Some(2)),
            0,
            "above the first one"
        );
        assert_eq!(active_heading(&[], Some(2)), 0);
    }

    #[gpui::test]
    fn jumping_to_a_heading_puts_it_at_the_top_of_the_view(cx: &mut TestAppContext) {
        let mut text = String::from("# One\n\n");
        for i in 0..300 {
            text.push_str(&format!("paragraph {i}\n\n"));
        }
        text.push_str("# Two\n\n");
        for i in 0..100 {
            text.push_str(&format!("tail {i}\n\n"));
        }
        let (f, cx) = open_vault(&[("a.md", text.as_bytes())], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        let line = 2 + 300 * 2;
        editor.update(cx, |e, cx| e.go_to_line(line, cx));
        for _ in 0..12 {
            cx.run_until_parked();
        }
        let top = editor.read_with(cx, |e, _| e.top_line()).unwrap();
        assert!(
            top.abs_diff(line) <= 1,
            "top line {top}, wanted about {line}"
        );
        let heads = f.ws.read_with(cx, |w, _| w.outline_and_words_for_test());
        assert_eq!(active_heading(&heads, Some(top)), 1);
    }

    #[gpui::test]
    fn switching_vault_replaces_the_tree_and_closes_the_note(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        open_note(&f, "a.md", cx);
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("b.md"), b"b").unwrap();
        let switched =
            f.ws.update(cx, |w, cx| w.switch_vault(other.path().to_path_buf(), cx));
        cx.run_until_parked();
        assert!(switched);
        f.ws.read_with(cx, |w, _| {
            assert!(w.selected.is_none() && w.editor.is_none());
            let tree = w.tree.as_ref().expect("the new vault is scanned");
            assert_eq!(tree.notes.len(), 1);
            assert_eq!(tree.notes[0].title, "b");
        });
    }

    #[gpui::test]
    fn the_remembered_note_is_reopened_and_its_folders_unfolded(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("Work/Deep/x.md", b"x"), ("y.md", b"y")], cx);
        let path = f.dir.path().join("Work").join("Deep").join("x.md");
        f.ws.update(cx, |w, cx| {
            w.expanded.clear();
            w.restore = Some(path.clone());
            w.reload(cx);
        });
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| {
            assert_eq!(w.selected.as_ref().map(|n| n.title.as_str()), Some("x"));
            assert!(w.expanded.contains(&f.dir.path().join("Work")));
            assert!(w.expanded.contains(&f.dir.path().join("Work").join("Deep")));
            assert!(w.restore.is_none());
        });
    }

    #[gpui::test]
    fn a_remembered_note_that_is_gone_is_ignored(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("y.md", b"y")], cx);
        f.ws.update(cx, |w, cx| {
            w.restore = Some(f.dir.path().join("gone.md"));
            w.reload(cx);
        });
        cx.run_until_parked();
        f.ws.read_with(cx, |w, _| {
            assert!(w.selected.is_none() && w.restore.is_none())
        });
    }

    #[gpui::test]
    fn switching_to_a_missing_folder_changes_nothing(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a")], cx);
        let gone = f.dir.path().join("nope");
        let switched = f.ws.update(cx, |w, cx| w.switch_vault(gone, cx));
        assert!(!switched);
        f.ws.read_with(cx, |w, _| {
            assert!(w.tree.is_some() && w.status.is_some());
        });
    }

    #[gpui::test]
    fn toolbar_bold_wraps_the_selection(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a word b")], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, _| {
            e.doc_mut()
                .set_selection(diana_core::Selection { anchor: 2, head: 6 });
        });
        f.ws.update_in(cx, |w, window, cx| {
            w.apply_format(diana_core::Format::Bold, window, cx)
        });
        let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
        assert_eq!(text, "a **word** b");
        assert_eq!(save_state(&f, cx), SaveState::Dirty);
    }

    #[gpui::test]
    fn format_buttons_do_nothing_without_a_note(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"x")], cx);
        f.ws.update_in(cx, |w, window, cx| {
            w.apply_format(diana_core::Format::Bold, window, cx)
        });
        assert!(f.ws.read_with(cx, |w, _| w.editor.is_none() && w.status.is_none()));
    }

    #[gpui::test]
    fn switching_notes_saves_the_edit_to_the_old_note(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"A\n"), ("b.md", b"B\n")], cx);
        open_note(&f, "a.md", cx);
        type_text(&f, "X", cx);
        // switch within the autosave delay
        open_note(&f, "b.md", cx);
        assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"XA\n");
        assert_eq!(fs::read(f.dir.path().join("b.md")).unwrap(), b"B\n");
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().text().to_owned()),
            "B\n"
        );
    }

    #[gpui::test]
    fn autosave_writes_after_the_delay(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"A\n")], cx);
        open_note(&f, "a.md", cx);
        type_text(&f, "X", cx);
        assert_eq!(save_state(&f, cx), SaveState::Dirty);
        assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"A\n");
        cx.executor()
            .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
        cx.run_until_parked();
        assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"XA\n");
        assert_eq!(save_state(&f, cx), SaveState::Saved);
    }

    #[gpui::test]
    fn bom_and_crlf_survive_a_save(cx: &mut TestAppContext) {
        let original = [BOM, b"a\r\nb\r\n"].concat();
        let (f, cx) = open_vault(&[("n.md", &original)], cx);
        open_note(&f, "n.md", cx);
        type_text(&f, "X", cx);
        f.ws.update(cx, |w, cx| w.flush_save(cx));
        cx.run_until_parked();
        let expected = [BOM, b"Xa\r\nb\r\n"].concat();
        assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), expected);
    }

    #[gpui::test]
    fn an_unmodified_note_is_never_written(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"a\r\nb\nc")], cx);
        let path = f.dir.path().join("n.md");
        let before = fs::metadata(&path).unwrap().modified().unwrap();
        open_note(&f, "n.md", cx);
        f.ws.update(cx, |w, cx| w.flush_save(cx));
        cx.run_until_parked();
        assert_eq!(fs::read(&path).unwrap(), b"a\r\nb\nc");
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
        assert_eq!(save_state(&f, cx), SaveState::Saved);
    }

    #[gpui::test]
    fn a_save_never_overwrites_an_outside_change(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"mine\n")], cx);
        open_note(&f, "n.md", cx);
        type_text(&f, "X", cx);
        fs::write(f.dir.path().join("n.md"), b"theirs\n").unwrap();
        f.ws.update(cx, |w, cx| w.flush_save(cx));
        cx.run_until_parked();
        assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), b"theirs\n");
        assert_eq!(save_state(&f, cx), SaveState::Conflict);
        assert!(f.ws.read_with(cx, |w, _| w.dialog.is_some()));
        // the edit is still in the editor, and autosave stays paused
        type_text(&f, "Y", cx);
        cx.executor()
            .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
        cx.run_until_parked();
        assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), b"theirs\n");
        assert_eq!(save_state(&f, cx), SaveState::Conflict);
        let _ = &f.vault;
    }

    /// What the watcher would report for these paths (all of them created or renamed).
    fn watched(paths: &[PathBuf], structural: bool) -> Changes {
        let set: std::collections::BTreeSet<PathBuf> = paths.iter().cloned().collect();
        Changes {
            changed: set.clone(),
            structural: if structural { set } else { Default::default() },
        }
    }

    #[gpui::test]
    fn watched_changes_reload_the_open_note_or_raise_the_conflict(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"old\n"), ("other.md", b"o\n")], cx);
        open_note(&f, "n.md", cx);
        let path = f.dir.path().join("n.md");
        let text = |f: &Fixture, cx: &VisualTestContext| {
            let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
            editor.read_with(cx, |e, _| e.doc().text().to_owned())
        };
        // another editor saved it, and we have no edits: it just shows the new text
        fs::write(&path, b"new\n").unwrap();
        f.ws.update(cx, |w, cx| {
            w.apply_changes(watched(std::slice::from_ref(&path), false), cx)
        });
        cx.run_until_parked();
        assert_eq!(text(&f, cx), "new\n");
        assert!(f.ws.read_with(cx, |w, _| w.dialog.is_none()));
        // a change to another note does not touch the open one
        fs::write(f.dir.path().join("other.md"), b"changed\n").unwrap();
        f.ws.update(cx, |w, cx| {
            w.apply_changes(watched(&[f.dir.path().join("other.md")], false), cx)
        });
        cx.run_until_parked();
        assert_eq!(text(&f, cx), "new\n");
        // with unsaved edits the same change is a conflict, and nothing is overwritten
        type_text(&f, "X", cx);
        fs::write(&path, b"theirs\n").unwrap();
        f.ws.update(cx, |w, cx| {
            w.apply_changes(watched(std::slice::from_ref(&path), false), cx)
        });
        cx.run_until_parked();
        assert_eq!(save_state(&f, cx), SaveState::Conflict);
        assert!(f.ws.read_with(cx, |w, _| w.dialog.is_some()));
        assert_eq!(fs::read(&path).unwrap(), b"theirs\n");
    }

    #[gpui::test]
    fn watched_new_and_removed_notes_update_the_tree(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a\n")], cx);
        let count = |f: &Fixture, cx: &VisualTestContext| {
            f.ws.read_with(cx, |w, _| w.tree.as_ref().unwrap().note_count())
        };
        assert_eq!(count(&f, cx), 1);
        // our own save of a listed note is not a reason to scan again
        let a = f.dir.path().join("a.md");
        f.ws.update(cx, |w, cx| {
            w.tree = None;
            w.apply_changes(watched(std::slice::from_ref(&a), true), cx)
        });
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.tree.is_none()));
        f.ws.update(cx, |w, cx| w.reload(cx));
        cx.run_until_parked();
        // a note made by something else shows up, one deleted by something else goes
        let b = f.dir.path().join("b.md");
        fs::write(&b, b"b\n").unwrap();
        f.ws.update(cx, |w, cx| {
            w.apply_changes(watched(std::slice::from_ref(&b), true), cx)
        });
        cx.run_until_parked();
        assert_eq!(count(&f, cx), 2);
        fs::remove_file(&a).unwrap();
        f.ws.update(cx, |w, cx| {
            w.apply_changes(watched(std::slice::from_ref(&a), true), cx)
        });
        cx.run_until_parked();
        assert_eq!(count(&f, cx), 1);
    }

    #[gpui::test]
    fn an_outside_change_without_edits_reloads_silently(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"old\n")], cx);
        open_note(&f, "n.md", cx);
        fs::write(f.dir.path().join("n.md"), b"new\n").unwrap();
        f.ws.update(cx, |w, cx| w.check_external(cx));
        cx.run_until_parked();
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().text().to_owned()),
            "new\n"
        );
        assert!(f.ws.read_with(cx, |w, _| w.dialog.is_none()));
        assert_eq!(save_state(&f, cx), SaveState::Saved);
    }

    #[gpui::test]
    fn find_in_note_highlights_steps_and_closes(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"alpha beta\nAlpha gamma\ndelta")], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
        cx.dispatch_action(FindInNote);
        cx.run_until_parked();
        let fb =
            f.ws.read_with(cx, |w, _| w.find_bar.as_ref().map(|b| b.view.clone()))
                .expect("find bar opened");

        let input = fb.read_with(cx, |b, _| b.input.clone());
        cx.update(|window, cx| {
            input.update(cx, |s, cx| s.set_value("alpha", window, cx));
        });
        fb.update(cx, |b, cx| b.refresh(true, cx));
        cx.run_until_parked();
        fb.read_with(cx, |b, _| {
            assert_eq!(b.matches, vec![0..5, 11..16]);
            assert_eq!(b.current, Some(0));
        });
        assert_eq!(selection_text(&f, cx), "alpha");

        fb.update(cx, |b, cx| b.next(cx));
        cx.run_until_parked();
        fb.read_with(cx, |b, _| assert_eq!(b.current, Some(1)));
        assert_eq!(selection_text(&f, cx), "Alpha");

        fb.update(cx, |b, cx| b.next(cx));
        cx.run_until_parked();
        fb.read_with(cx, |b, _| assert_eq!(b.current, Some(0)));

        fb.update(cx, |b, cx| b.prev(cx));
        cx.run_until_parked();
        fb.read_with(cx, |b, _| assert_eq!(b.current, Some(1)));

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.find_bar.is_none()));
    }

    #[gpui::test]
    fn opening_find_in_note_prefills_selection(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"hello world hello")], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.select_range(0..5, cx));
        cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
        cx.run_until_parked();

        cx.dispatch_action(FindInNote);
        cx.run_until_parked();
        let fb =
            f.ws.read_with(cx, |w, _| w.find_bar.as_ref().map(|b| b.view.clone()))
                .expect("find bar opened");
        fb.read_with(cx, |b, cx| {
            assert_eq!(b.input.read(cx).value(), "hello");
            assert_eq!(b.matches, vec![0..5, 12..17]);
        });
    }

    #[gpui::test]
    fn toggle_git_panel_opens_and_closes(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"hello")], cx);
        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.toggle_git_panel(window, cx)));
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.git_open && w.git_panel.is_some()));

        cx.update(|window, cx| f.ws.update(cx, |w, cx| w.toggle_git_panel(window, cx)));
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| !w.git_open));
    }

    /// Opens `a.md` with `text`, puts the caret at its end and types `typed`.
    fn open_and_type<'a>(
        text: &str,
        typed: &str,
        cx: &'a mut TestAppContext,
    ) -> (Fixture, Entity<Editor>, &'a mut VisualTestContext) {
        let (f, cx) = open_vault(&[("a.md", text.as_bytes())], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
        editor.update(cx, |e, cx| {
            let end = e.doc().text().len();
            e.select_range(end..end, cx);
        });
        cx.simulate_input(typed);
        cx.run_until_parked();
        (f, editor, cx)
    }

    fn editor_text(editor: &Entity<Editor>, cx: &VisualTestContext) -> String {
        editor.read_with(cx, |e, _| e.doc().text().to_owned())
    }

    fn slash_open(f: &Fixture, cx: &VisualTestContext) -> bool {
        f.ws.read_with(cx, |w, _| w.slash_menu.is_some())
    }

    #[gpui::test]
    fn typing_a_slash_shows_the_menu_and_enter_runs_the_command(cx: &mut TestAppContext) {
        let (f, editor, cx) = open_and_type("x\n\n", "/tab", cx);
        assert!(slash_open(&f, cx));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(editor_text(&editor, cx).starts_with("x\n\n| Column 1 |"));
        assert!(!slash_open(&f, cx));
    }

    #[gpui::test]
    fn down_moves_the_selection_and_tab_accepts(cx: &mut TestAppContext) {
        let (f, editor, cx) = open_and_type("x\n\n", "/", cx);
        assert!(slash_open(&f, cx));
        cx.simulate_keystrokes("down");
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        // the first row is Heading 1, the second Heading 2
        assert_eq!(editor_text(&editor, cx), "x\n\n## ");
        assert!(!slash_open(&f, cx));
    }

    #[gpui::test]
    fn up_wraps_to_the_last_command(cx: &mut TestAppContext) {
        let (_f, editor, cx) = open_and_type("x ", "/", cx);
        // inline-only after text: image, link, emoji; Up from the first is the last (Emoji)
        cx.simulate_keystrokes("up");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(editor_text(&editor, cx), "x ");
    }

    #[gpui::test]
    fn the_emoji_command_opens_the_picker(cx: &mut TestAppContext) {
        let (f, editor, cx) = open_and_type("x ", "/emo", cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(editor_text(&editor, cx), "x ");
        assert!(f.ws.read_with(cx, |w, _| w.emoji_picker.is_some()));
        assert!(!slash_open(&f, cx));
    }

    #[gpui::test]
    fn escape_closes_the_menu_and_leaves_the_text(cx: &mut TestAppContext) {
        let (f, editor, cx) = open_and_type("x\n\n", "/ta", cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!slash_open(&f, cx));
        assert_eq!(editor_text(&editor, cx), "x\n\n/ta");
    }

    #[gpui::test]
    fn switching_notes_closes_the_menu(cx: &mut TestAppContext) {
        let (f, _editor, cx) = open_and_type("x\n\n", "/", cx);
        assert!(slash_open(&f, cx));
        let other = Note {
            path: f.dir.path().join("b.md"),
            title: "b".into(),
        };
        fs::write(&other.path, "y").unwrap();
        f.ws.update(cx, |w, cx| w.select_note(other, cx));
        cx.run_until_parked();
        assert!(!slash_open(&f, cx));
    }

    #[test]
    fn block_menu_anchors_bottom_flush_above_block_when_narrow_and_low() {
        let view = gpui::size(px(900.0), px(700.0));
        let width = px(252.0);
        // Narrow left margin (e.g. minimal mode) and block near bottom of viewport.
        let p = place_block_menu(
            gpui::point(px(40.0), px(540.0)),
            Some((px(500.0), px(640.0))),
            view,
            width,
        );
        // Bottom edge sits 6px above block_top (500 - 6 = 494 => bottom offset 700 - 494 = 206).
        assert_eq!(p.x, px(40.0));
        assert_eq!(p.y, BlockMenuY::Bottom(px(206.0)));
        assert_eq!(p.max_height, px(486.0));
    }

    #[test]
    fn block_menu_anchors_top_below_block_when_room_below() {
        let view = gpui::size(px(900.0), px(700.0));
        let width = px(252.0);
        let p = place_block_menu(
            gpui::point(px(40.0), px(120.0)),
            Some((px(100.0), px(200.0))),
            view,
            width,
        );
        assert_eq!(p.x, px(40.0));
        assert_eq!(p.y, BlockMenuY::Top(px(206.0)));
        assert_eq!(p.max_height, px(486.0));
    }

    #[test]
    fn block_menu_pops_left_and_anchors_bottom_near_viewport_floor() {
        let view = gpui::size(px(1200.0), px(700.0));
        let width = px(252.0);
        let p = place_block_menu(
            gpui::point(px(360.0), px(620.0)),
            Some((px(600.0), px(680.0))),
            view,
            width,
        );
        assert_eq!(p.x, px(360.0 - 252.0 - 16.0));
        assert_eq!(p.y, BlockMenuY::Bottom(px(8.0)));
    }

    #[gpui::test]
    fn newline_at_end_scrolls_into_comfort_zone_with_overscroll(cx: &mut TestAppContext) {
        let long = "paragraph line\n".repeat(60);
        let (f, cx) = open_vault(&[("a.md", long.as_bytes())], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone().unwrap());

        // Jump to the end of the note and let layout settle.
        let end = editor.read_with(cx, |e, _| e.doc().text().len());
        cx.update(|window, cx| {
            editor.read(cx).focus_handle(cx).focus(window, cx);
            editor.update(cx, |e, cx| {
                e.doc.set_selection(diana_core::Selection::caret(end));
                e.on_manual_scroll();
                cx.notify();
            });
        });
        cx.run_until_parked();

        // Scroll so the last line sits right at the bottom edge of the viewport (above the
        // bottom overscroll padding), then press Enter.
        let before_y = f.ws.update(cx, |w, _| {
            let max_y = w.note_scroll.max_offset().y;
            let view_h = w.note_scroll.bounds().size.height;
            let overscroll = crate::editor::bottom_overscroll(view_h, false);
            assert!(
                max_y > overscroll,
                "note should be scrollable beyond bottom overscroll"
            );
            // Offset where the end of text is ~10px above the viewport's bottom edge.
            let start_y = -(max_y - overscroll + px(10.0)).max(Pixels::ZERO);
            w.note_scroll.set_offset(gpui::point(px(0.0), start_y));
            start_y
        });
        cx.run_until_parked();

        cx.dispatch_action(crate::editor::Enter);
        cx.run_until_parked();

        let after_y = f.ws.read_with(cx, |w, _| w.note_scroll.offset().y);
        assert!(
            after_y < before_y,
            "pressing Enter near the bottom should scroll down into the comfort zone: before={before_y:?}, after={after_y:?}"
        );
    }

    #[gpui::test]
    fn typewriter_mode_scrolls_and_yields_to_manual_scroll(cx: &mut TestAppContext) {
        let long = "typewriter line\n".repeat(120);
        let (f, cx) = open_vault(&[("a.md", long.as_bytes())], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone().unwrap());

        cx.update(|window, cx| {
            cx.set_global(crate::editor::TypewriterMode(true));
            editor.read(cx).focus_handle(cx).focus(window, cx);
            cx.refresh_windows();
        });
        cx.run_until_parked();

        // Move to a middle line and press Enter: typewriter mode should scroll toward the center.
        let mid = long.len() / 2;
        cx.update(|_, cx| {
            editor.update(cx, |e, cx| {
                e.doc.set_selection(diana_core::Selection::caret(mid));
                cx.notify();
            });
        });
        cx.dispatch_action(crate::editor::Enter);
        cx.run_until_parked();

        let scrolled_y = f.ws.read_with(cx, |w, _| w.note_scroll.offset().y);
        assert!(
            scrolled_y < px(-100.0),
            "typewriter mode should scroll to keep the edited middle line centered, got {scrolled_y:?}"
        );

        // Manual wheel scroll immediately cancels any active caret scroll and yields the
        // typewriter focus veil; resuming editing wakes the veil back up.
        cx.update(|window, cx| {
            f.ws.update(cx, |w, cx| w.smooth_scroll(px(60.0), window, cx));
        });
        assert!(!editor.read_with(cx, |e, _| e.is_caret_scrolling()));
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().focus_dim.is_yielded()));

        cx.dispatch_action(crate::editor::Enter);
        cx.run_until_parked();
        assert!(!editor.read_with(cx, |e, _| e.anim.borrow().focus_dim.is_yielded()));
    }

    #[gpui::test]
    fn smooth_outline_jump_flashes_target_and_respects_typewriter_mode(cx: &mut TestAppContext) {
        let mut text = String::from("# One\n\n");
        for i in 0..80 {
            text.push_str(&format!("paragraph {i}\n\n"));
        }
        text.push_str("# Two\n\n");
        for i in 0..80 {
            text.push_str(&format!("tail {i}\n\n"));
        }
        let (f, cx) = open_vault(&[("a.md", text.as_bytes())], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone().unwrap());
        let heading_line = 2 + 80 * 2;

        // Smart outline jump scrolls downward and arms the destination flash.
        cx.update(|_, cx| {
            cx.set_global(crate::editor::OutlineScroll(
                crate::editor::OutlineScrollStyle::Smart,
            ));
            cx.set_global(crate::editor::TypewriterMode(false));
        });
        editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
        assert!(
            editor.read_with(cx, |e, _| e
                .anim
                .borrow()
                .jump_flash
                .is_some_and(|fl| fl.line == heading_line)),
            "outline jump should arm destination heading flash"
        );
        cx.run_until_parked();
        let smart_pre_y = f.ws.read_with(cx, |w, _| w.note_scroll.offset().y);
        assert!(
            smart_pre_y < px(-200.0),
            "smart outline jump should scroll toward heading, got {smart_pre_y:?}"
        );

        // Compare settled top alignment vs typewriter centered alignment on the same heading.
        cx.update(|_, cx| {
            cx.set_global(crate::editor::OutlineScroll(
                crate::editor::OutlineScrollStyle::Instant,
            ));
            cx.set_global(crate::editor::TypewriterMode(false));
        });
        editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
        for _ in 0..4 {
            cx.run_until_parked();
        }
        let top_aligned_y = f.ws.read_with(cx, |w, _| w.note_scroll.offset().y);

        // In typewriter mode, jumping to the same heading lands closer to the viewport center
        // (i.e. less negative scroll offset than aligning the heading to the top edge).
        cx.update(|_, cx| {
            cx.set_global(crate::editor::TypewriterMode(true));
        });
        editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
        cx.run_until_parked();
        let centered_y = f.ws.read_with(cx, |w, _| w.note_scroll.offset().y);
        assert!(
            centered_y > top_aligned_y + px(80.0),
            "typewriter mode should center the heading lower in the viewport: top={top_aligned_y:?}, centered={centered_y:?}"
        );
    }

    #[gpui::test]
    fn block_menu_supports_arrow_navigation_and_enter_confirm(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("Note.md", b"First paragraph\n\nSecond paragraph\n")], cx);
        open_note(&f, "Note.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone().unwrap());
        // Focus the editor (the real state when opening the menu via double-Ctrl) and open the menu.
        cx.update(|window, cx| {
            let focus = editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        });
        f.ws.update(cx, |w, cx| {
            w.block_menu = Some((0, gpui::point(px(40.0), px(80.0))));
            w.block_menu_page = BlockMenuPage::Actions;
            w.block_menu_selected = 0;
            cx.notify();
        });
        cx.run_until_parked();
        let caret_before = editor.read_with(cx, |e, _| e.doc().selection().head);

        // Down/Up navigate the menu without moving the editor caret.
        cx.simulate_keystrokes("down up");
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().selection().head),
            caret_before,
            "arrow keys must not move the editor caret while block menu is open"
        );

        // First row on a convertible block is "Turn into": Right/Enter opens the Convert submenu.
        cx.simulate_keystrokes("right");
        assert!(f.ws.read_with(cx, |w, _| {
            w.block_menu_page == BlockMenuPage::Convert && w.block_menu_selected == 1
        }));

        // Left returns to Actions.
        cx.simulate_keystrokes("left");
        assert!(f.ws.read_with(cx, |w, _| {
            w.block_menu_page == BlockMenuPage::Actions && w.block_menu_selected == 0
        }));

        // Enter opens Convert (selected = 1 = Paragraph), Down moves to Heading 1, Enter converts
        // without also inserting a newline into the editor.
        cx.simulate_keystrokes("enter down enter");
        cx.run_until_parked();
        assert!(f.ws.read_with(cx, |w, _| w.block_menu.is_none()));
        let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
        assert_eq!(text, "# First paragraph\n\nSecond paragraph\n");
    }

    #[test]
    fn top_bar_left_pad_clears_macos_traffic_lights() {
        // macOS windowed: sidebar and minimal peek sit at x = 0 and reserve space for traffic lights.
        assert_eq!(
            top_bar_left_pad(true, false, 0.0),
            MACOS_TRAFFIC_LIGHTS_WIDTH
        );
        // Note header in normal mode starts after the sidebar, already clear of the traffic lights.
        assert_eq!(top_bar_left_pad(true, false, SIDEBAR_WIDTH), HEADER_PAD_X);
        // During minimal transition, pad keeps the header content at MACOS_TRAFFIC_LIGHTS_WIDTH.
        assert_eq!(
            top_bar_left_pad(true, false, 40.0),
            MACOS_TRAFFIC_LIGHTS_WIDTH - 40.0
        );
        // macOS native fullscreen hides the traffic lights.
        assert_eq!(top_bar_left_pad(true, true, 0.0), HEADER_PAD_X);
        // Windows and Linux put window buttons on the right.
        assert_eq!(top_bar_left_pad(false, false, 0.0), HEADER_PAD_X);
    }
}
