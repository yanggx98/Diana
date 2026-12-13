//! The note editor: an `Editor` entity owning a core `Document`, and a custom element that
//! shapes, paints and hit-tests the text. Editing logic itself lives in `diana-core`.

mod block_anim;
mod block_controls;
mod card_paint;
mod conflicts;
mod drag;
mod element;
mod image;
pub use block_anim::{BlockAnim, BlockAnimStyle};
pub use image::Enlarged;
mod input;
mod layout;
mod scroll;
mod style;
mod table;

pub(crate) use card_paint::link_card_preview;
pub use element::HighlightPreview;
pub(crate) use element::paint_list_diamond;
pub(crate) use layout::list_gutter_text;
pub use scroll::{
    FOCUS_DIM_OPACITY_DEFAULT, FOCUS_DIM_OPACITY_STEP, FOCUS_SHADE_OPACITY_DEFAULT,
    FOCUS_SHADE_OPACITY_STEP, OutlineScroll, OutlineScrollStyle, TypewriterDim, bottom_overscroll,
    clamp_focus_dim_opacity, clamp_focus_shade_opacity,
};
pub use style::{
    HighlightColor, HighlightStyle, ListStyle, Palette, Typography, callout_colors,
    default_mono_font_family,
};

use crate::diagram;

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::Duration,
    time::Instant,
};

use diana_core::{
    Document, Format, Selection, link,
    link::LinkTrigger,
    markdown,
    markdown::Span,
    motion, slash,
    slash::{SlashAction, SlashTrigger},
    table_edit,
    table_edit::TableOp,
};
use gpui::{
    App, ClipboardEntry, ClipboardItem, Context, CursorStyle, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, Global, IntoElement, KeyBinding, KeyDownEvent, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollHandle, Window, actions, div, point, prelude::*, px,
};

use self::block_controls::{Action as BlockAction, Button as BlockButton, HoveredBlocks};
use self::element::EditorElement;
use self::layout::{CardAction, DiagramView, EditorLayout, LayoutCache};
use self::style::BlockMetrics;
use diana_core::block_edit::{self, Block, BlockKind};

actions!(
    diana_editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordBackward,
        DeleteWordForward,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        SelectAll,
        Enter,
        Tab,
        OutdentLine,
        Escape,
        Copy,
        Cut,
        Paste,
        PastePlain,
        Undo,
        Redo,
        MoveBlockUp,
        MoveBlockDown,
        FormatBold,
        FormatItalic,
        FormatStrike,
        FormatHighlight,
        FormatCode,
        FormatLink,
        FormatSpacing,
    ]
);

const CONTEXT: &str = "DianaEditor";
/// Spaces inserted by Tab.
const TAB: &str = "    ";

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

/// Whether the caret blinks. The app sets it (see [`init`] for the default, on).
#[derive(Clone, Copy)]
pub struct CaretBlink(pub bool);

impl Global for CaretBlink {}

/// Whether the caret glides smoothly between nearby positions. The app sets it (see [`init`] for
/// the default, on).
#[derive(Clone, Copy)]
pub struct SmoothCaret(pub bool);

impl Global for SmoothCaret {}

/// Whether Enter formats CJK spacing on the completed line in Live mode.
/// The app sets it (see [`init`] for the default, on).
#[derive(Clone, Copy)]
pub struct AutoSpace(pub bool);

impl Global for AutoSpace {}

#[derive(Clone, Copy)]
pub struct SmartDelete(pub bool);
impl Global for SmartDelete {}

/// Whether the active line stays gently centered in the viewport while editing (typewriter mode).
/// The app sets it (see [`init`] for the default, off).
#[derive(Clone, Copy)]
pub struct TypewriterMode(pub bool);

impl Global for TypewriterMode {}

/// Paint frames a jump keeps correcting its scroll position for, while lines near the target
/// are shaped and the estimated heights above it settle.
const ALIGN_FRAMES: u8 = 12;

/// How long the caret stays solid after moving or typing before starting to breathe.
const BLINK_HOLD_INITIAL: u128 = 420;
/// Duration of one fade-out or fade-in edge in the breathing cycle (ms).
const BLINK_FADE_MS: u128 = 180;
/// Duration of the dark pause in the breathing cycle (ms).
const BLINK_OFF_MS: u128 = 340;
/// Duration of the bright pause in the breathing cycle (ms).
const BLINK_ON_MS: u128 = 380;
/// Full breathing cycle duration (ms).
const BLINK_CYCLE_MS: u128 = BLINK_FADE_MS + BLINK_OFF_MS + BLINK_FADE_MS + BLINK_ON_MS;
/// How long a code block's copy button shows its tick.
const COPIED_TICK: Duration = Duration::from_millis(1500);

/// Paint-only micro-interaction state for an [`Editor`]. Never triggers text re-shaping.
#[derive(Default)]
pub(crate) struct EditorAnim {
    pub(crate) last_frame: Option<Instant>,
    pub(crate) frame_scheduled: bool,
    /// Visual caret rectangle in editor-local coordinates (relative to editor `bounds.origin`).
    pub(crate) caret_visual: Option<gpui::Bounds<Pixels>>,
    /// Block drag handle fade: `(block_index, hovered, alpha)`.
    pub(crate) handle: Option<(usize, bool, f32)>,
    /// Selected block paper-lift transition: `(block_index, linear progress 0..=1)`.
    pub(crate) block_lift: Option<(usize, f32)>,
    /// Active task-checkbox toggle animations: `(zero_based_line, progress 0..=1, target_checked)`.
    pub(crate) checkboxes: Vec<(usize, f32, bool)>,
    /// Active entrance animation for a newly created block in Live mode.
    pub(crate) block_spawn: Option<block_anim::BlockSpawn>,
    /// Active fold/unfold transition for a Callout card in Live mode.
    pub(crate) callout_fold: Option<block_anim::CalloutFoldAnim>,
    /// Active exit animation for a deleted block in Live mode.
    pub(crate) block_delete: Option<block_anim::BlockDelete>,
    /// Smooth expansion of a callout card while dragging a block inside it:
    /// `(callout_start_byte, shift_from_line, linear progress 0..=1)`.
    pub(crate) callout_drag_expand: Option<(usize, usize, f32)>,
    /// Post-drop settle-in and neighbor FLIP animation after releasing a block drag.
    pub(crate) block_drop: Option<block_anim::BlockDropAnim>,
    /// Start time of the current async loading pulse (cards / diagrams), `None` when idle.
    pub(crate) loading_epoch: Option<Instant>,
    /// Smooth viewport scroll controller that keeps the caret in view.
    pub(crate) caret_scroll: scroll::CaretScroll,
    /// Brief paint-only highlight pulse on the target heading after an outline jump.
    pub(crate) jump_flash: Option<scroll::JumpFlash>,
    /// Brief paint-only highlight pulse over the affected range after an undo or redo.
    pub(crate) edit_flash: Option<scroll::EditFlash>,
    /// Paint-only spotlight dim state for typewriter mode.
    pub(crate) focus_dim: scroll::FocusDim,
}

impl EditorAnim {
    pub(crate) fn reset(&mut self) {
        self.last_frame = None;
        self.caret_visual = None;
        self.handle = None;
        self.block_lift = None;
        self.checkboxes.clear();
        self.block_spawn = None;
        self.callout_fold = None;
        self.block_delete = None;
        self.callout_drag_expand = None;
        self.block_drop = None;
        self.loading_epoch = None;
        self.caret_scroll.cancel();
        self.jump_flash = None;
        self.edit_flash = None;
        self.focus_dim.reset();
    }

    pub(crate) fn trigger_checkbox(&mut self, line: usize, target_checked: bool) {
        let start = if target_checked { 0.0 } else { 1.0 };
        if let Some(entry) = self.checkboxes.iter_mut().find(|(l, _, _)| *l == line) {
            entry.2 = target_checked;
        } else {
            self.checkboxes.push((line, start, target_checked));
        }
    }

    pub(crate) fn checkbox_progress(&self, line: usize, checked: bool) -> f32 {
        self.checkboxes
            .iter()
            .find(|(l, _, _)| *l == line)
            .map_or(if checked { 1.0 } else { 0.0 }, |&(_, p, _)| p)
    }
}

/// Registers the editor's key bindings and the default preferences.
pub fn init(cx: &mut App) {
    if !cx.has_global::<CaretBlink>() {
        cx.set_global(CaretBlink(true));
    }
    if !cx.has_global::<SmoothCaret>() {
        cx.set_global(SmoothCaret(true));
    }
    if !cx.has_global::<AutoSpace>() {
        cx.set_global(AutoSpace(true));
    }
    if !cx.has_global::<TypewriterMode>() {
        cx.set_global(TypewriterMode(false));
    }
    if !cx.has_global::<TypewriterDim>() {
        cx.set_global(TypewriterDim::default());
    }
    if !cx.has_global::<OutlineScroll>() {
        cx.set_global(OutlineScroll::default());
    }
    if !cx.has_global::<BlockAnim>() {
        cx.set_global(BlockAnim(BlockAnimStyle::default()));
    }
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new(command!("left"), WordLeft, c),
        KeyBinding::new(command!("right"), WordRight, c),
        KeyBinding::new(command!("shift-left"), SelectWordLeft, c),
        KeyBinding::new(command!("shift-right"), SelectWordRight, c),
        KeyBinding::new(command!("backspace"), DeleteWordBackward, c),
        KeyBinding::new(command!("delete"), DeleteWordForward, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new(command!("home"), DocStart, c),
        KeyBinding::new(command!("end"), DocEnd, c),
        KeyBinding::new(command!("shift-home"), SelectDocStart, c),
        KeyBinding::new(command!("shift-end"), SelectDocEnd, c),
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("shift-pageup", SelectPageUp, c),
        KeyBinding::new("shift-pagedown", SelectPageDown, c),
        KeyBinding::new(command!("a"), SelectAll, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("shift-tab", OutdentLine, c),
        KeyBinding::new("escape", Escape, c),
        KeyBinding::new("alt-up", MoveBlockUp, c),
        KeyBinding::new("alt-down", MoveBlockDown, c),
        KeyBinding::new(command!("c"), Copy, c),
        KeyBinding::new(command!("x"), Cut, c),
        KeyBinding::new(command!("v"), Paste, c),
        KeyBinding::new(command!("shift-v"), PastePlain, c),
        KeyBinding::new(command!("z"), Undo, c),
        KeyBinding::new(command!("y"), Redo, c),
        KeyBinding::new(command!("shift-z"), Redo, c),
        KeyBinding::new(command!("b"), FormatBold, c),
        KeyBinding::new(command!("i"), FormatItalic, c),
        KeyBinding::new(command!("shift-x"), FormatStrike, c),
        KeyBinding::new(command!("shift-h"), FormatHighlight, c),
        KeyBinding::new(command!("e"), FormatCode, c),
        KeyBinding::new(command!("k"), FormatLink, c),
        KeyBinding::new("alt-shift-f", FormatSpacing, c),
    ]);
}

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
    /// A link to a note was Ctrl/Cmd-clicked; read its address with [`Editor::take_note_link`].
    NoteLink,
    /// A `#tag` was Ctrl/Cmd-clicked; read its name with [`Editor::take_tag`].
    TagClick,
    /// Images were pasted or dropped on the note; read them with [`Editor::take_images`]. The
    /// caret is where they should go.
    Images,
    /// A picture was clicked: read it with [`Editor::take_enlarged`] to show it larger.
    ImageClick,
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

/// A mouse selection in progress.
#[derive(Clone, Copy, Debug)]
struct Drag {
    origin: Selection,
    click_count: usize,
}

/// Maximum time between the first and second solo Ctrl tap releases to trigger block selection.
const DOUBLE_CTRL_WINDOW: Duration = Duration::from_millis(320);
/// Maximum hold duration for a single Ctrl press to count as a tap.
const DOUBLE_CTRL_MAX_HOLD: Duration = Duration::from_millis(260);

/// Detects a clean double-tap of the `Ctrl` key without firing on `Ctrl+<key>`, `Ctrl+<mod>`,
/// `Ctrl+Click`, or long holds.
#[derive(Default)]
struct CtrlDoubleTap {
    down_at: Option<Instant>,
    first_tap_at: Option<Instant>,
    tainted: bool,
}

impl CtrlDoubleTap {
    fn on_modifiers(&mut self, modifiers: Modifiers, now: Instant) -> bool {
        let other = modifiers.alt || modifiers.shift || modifiers.platform || modifiers.function;
        if other {
            self.down_at = None;
            self.first_tap_at = None;
            self.tainted = modifiers.control;
            return false;
        }
        if modifiers.control {
            if self.down_at.is_none() && !self.tainted {
                self.down_at = Some(now);
            }
            return false;
        }
        // Ctrl was just released.
        let triggered = if let Some(pressed_at) = self.down_at.take()
            && !self.tainted
            && now.duration_since(pressed_at) <= DOUBLE_CTRL_MAX_HOLD
        {
            if let Some(first) = self.first_tap_at.take()
                && now.duration_since(first) <= DOUBLE_CTRL_WINDOW
            {
                true
            } else {
                self.first_tap_at = Some(now);
                false
            }
        } else {
            self.first_tap_at = None;
            false
        };
        self.tainted = false;
        triggered
    }

    fn cancel(&mut self, ctrl_down: bool) {
        self.down_at = None;
        self.first_tap_at = None;
        self.tainted = ctrl_down;
    }
}

pub struct Editor {
    pub(crate) doc: Document,
    focus: FocusHandle,
    cache: Rc<RefCell<LayoutCache>>,
    /// Bumped whenever the text or the composition range changes; keys the layout cache.
    version: u64,
    /// Live mode: render Markdown in place instead of showing the source.
    live: bool,
    conflict_operation: Option<diana_core::conflict::Operation>,
    conflicts: Vec<diana_core::conflict::Conflict>,
    /// Colors for links, code, markers, caret and selection.
    palette: Palette,
    /// Vertical rhythm and spacing parameters for Live mode.
    typography: Typography,
    /// Fixed-width font (with optional fallbacks) for inline code, code blocks and front matter.
    mono_font: gpui::Font,
    /// The images of the note (loaded from local files, never from the network).
    images: Rc<RefCell<image::ImageStore>>,
    diagrams: diagram::Diagrams,
    /// The note's spans for the text `version` they were parsed from.
    blocks_cache: RefCell<Option<(u64, Rc<Vec<Block>>)>>,
    spans_cache: RefCell<Option<(u64, Rc<Vec<Span>>)>>,
    /// The layout and bounds from the last paint, for hit testing.
    layout: Option<Rc<EditorLayout>>,
    last_bounds: Option<gpui::Bounds<Pixels>>,
    block_controls: Vec<BlockButton>,
    hovered_control: Option<BlockAction>,
    hovered_control_blocks: HoveredBlocks,
    block_control_clip: Option<gpui::Bounds<Pixels>>,
    pressed_control: Option<BlockAction>,
    /// Input-method composition range (bytes).
    marked_range: Option<Range<usize>>,
    /// The outer scroll container this editor sits in.
    scroll: Option<ScrollHandle>,
    /// Scroll the caret into view on the next paint.
    reveal_caret: bool,
    /// Paint frames left in which to keep the caret's line at the top of the view (after a jump).
    align_top: Cell<u8>,
    /// The scroll offset at the last paint, to tell how far the note has moved since.
    last_scroll_y: Pixels,
    /// When the caret last moved or the text last changed; a blinking caret starts visible.
    blink_epoch: Instant,
    /// A repaint for the next blink phase is already scheduled.
    blink_pending: Rc<Cell<bool>>,
    /// Paint-only micro-interaction state (smooth caret, hover fades, checkbox ticks).
    pub(crate) anim: Rc<RefCell<EditorAnim>>,
    /// Column kept across consecutive Up / Down presses.
    goal_x: Option<Pixels>,
    drag: Option<Drag>,
    last_mouse: Point<Pixels>,
    hovered_block: Option<(usize, bool)>,
    /// Block currently highlighted because its handle menu is open.
    pub(crate) highlighted_block: Option<usize>,
    hovered_table: Option<(usize, Option<TableHandle>)>,
    table_handle_menu_at: Option<(usize, TableHandle, Point<Pixels>)>,
    block_menu_at: Option<(usize, Point<Pixels>)>,
    ctrl_tap: CtrlDoubleTap,
    block_drag: Option<BlockDrag>,
    block_drag_focus: Option<gpui::Subscription>,
    block_drag_frame_pending: bool,
    drag_motion: Rc<drag::DragMotion>,
    /// Cached 0.80x scaled snapshot of the dragged block for the floating drag card.
    pub(crate) drag_card: RefCell<Option<Rc<element::DragCardSnapshot>>>,
    /// The block whose code was just copied (first line) and when: its button shows a tick.
    pub(crate) copied_code: Option<(usize, Instant)>,
    /// The link card whose URL was just copied (block start) and when: its button shows a tick.
    pub(crate) copied_card: Option<(usize, Instant)>,
    /// User-toggled callout fold state, keyed by the callout header line's start byte offset.
    pub(crate) callout_folds: std::collections::HashMap<usize, bool>,
    pub(crate) callout_fold_rev: u64,
    /// User-selected display mode (`Source` / `Both` / `Rendered`) per diagram/math block start.
    pub(crate) diagram_views: std::collections::HashMap<usize, DiagramView>,
    pub(crate) diagram_view_rev: u64,
    /// Link card runtime store (metadata fetch state + cached cover/favicon images).
    pub(crate) cards: Rc<RefCell<crate::link_card::CardStore>>,
    /// Start offsets of ` ```card ` blocks currently expanded for source editing.
    pub(crate) card_editing: std::collections::HashSet<usize>,
    pub(crate) card_edit_rev: u64,
    /// The rendered link card the mouse is over (fence start offset), for hover highlight & actions.
    pub(crate) hovered_card: Option<usize>,
    callout_icon_at: Option<usize>,
    /// In-note search matches (sorted, non-overlapping byte ranges).
    search_matches: Vec<Range<usize>>,
    /// Index of the active in-note search match in `search_matches`.
    active_match: Option<usize>,
    /// The slash menu that is due now (always has at least one matching command).
    slash: Option<SlashTrigger>,
    slash_has_matches: fn(&SlashTrigger) -> bool,
    /// The `/` (byte offset) the user closed the menu for with Escape.
    slash_dismissed: Option<usize>,
    /// Window position when the slash menu was opened by a right-click instead of typing `/`.
    slash_at_mouse: Option<Point<Pixels>>,
    /// Active note-link completion trigger at the caret (`[[query` or `[label](query`).
    link_suggest: Option<LinkTrigger>,
    /// Start offset of a link trigger dismissed with Escape.
    link_dismissed: Option<usize>,
    /// Whether the host currently has a visible link-completion popup for `link_suggest`.
    link_suggest_active: bool,
    /// Last non-empty selection range for which the selection menu was eligible.
    selection_menu_sig: Option<Range<usize>>,
    /// The address of a clicked note link, until the owner has taken it.
    note_link: Option<String>,
    /// The name of a clicked tag, until the owner has taken it.
    tag_click: Option<String>,
    /// Images pasted or dropped, until the owner has taken them.
    incoming_images: Vec<diana_core::attachment::ImageSource>,
    /// The picture or diagram that was double-clicked, until the owner has taken it.
    enlarged: Option<Enlarged>,
    /// The diagram hit on the first click of a potential double-click (the first click reveals
    /// the source, so the second click uses this to open the lightbox and restore the selection).
    last_diagram_click: Option<(Instant, Enlarged, Selection)>,
    /// Where the table menu was asked for (window coordinates), until the owner has taken it.
    table_menu_at: Option<Point<Pixels>>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What a mouse press did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    /// The selection was placed (a drag may follow).
    Placed,
    /// A task checkbox was toggled.
    Toggled,
    /// A web link was clicked with Ctrl/Cmd: the caller opens this address.
    Link(String),
    /// A link to a local file (a note) was clicked with Ctrl/Cmd; this is its address as
    /// written in the note.
    NoteLink(String),
    /// A `#tag` was clicked with Ctrl/Cmd; this is its name without the `#`.
    Tag(String),
}

/// The task checkbox or link at source offset `index` (a checkbox includes its far edge, a
/// link does not), preferring the smaller one when they nest.
pub(crate) fn hit_span(spans: &[Span], index: usize) -> Option<&Span> {
    spans
        .iter()
        .filter(|s| match s.kind {
            markdown::SpanKind::Task { .. } => s.range.start <= index && index <= s.range.end,
            markdown::SpanKind::Link | markdown::SpanKind::Tag => {
                s.range.start <= index && index < s.range.end
            }
            _ => false,
        })
        .min_by_key(|s| s.range.len())
}

/// The address a link points to, for inline links and autolinks; `None` for reference links.
pub(crate) fn link_destination(text: &str, link: &Span) -> Option<String> {
    let src = text.get(link.range.clone())?;
    if src.starts_with('<') && src.ends_with('>') {
        return Some(src[1..src.len() - 1].to_owned());
    }
    let at = src.rfind("](")?;
    let rest = src[at + 2..].strip_suffix(')')?.trim();
    let url = if let Some(inner) = rest.strip_prefix('<') {
        inner.split('>').next()?
    } else {
        rest.split_whitespace().next()?
    };
    Some(url.to_owned())
}

/// The selection a click makes. `extend_from` is the old selection for a shift-click.
pub(crate) fn click_selection(
    text: &str,
    index: usize,
    click_count: usize,
    extend_from: Option<Selection>,
) -> Selection {
    match click_count {
        0 | 1 => match extend_from {
            Some(old) => Selection {
                anchor: old.anchor,
                head: index,
            },
            None => Selection::caret(index),
        },
        2 => {
            let r = motion::word_range_at(text, index);
            Selection {
                anchor: r.start,
                head: r.end,
            }
        }
        _ => {
            let r = line_with_newline(text, index);
            Selection {
                anchor: r.start,
                head: r.end,
            }
        }
    }
}

fn line_with_newline(text: &str, index: usize) -> Range<usize> {
    let r = motion::line_range(text, index);
    r.start..(r.end + 1).min(text.len())
}

/// The selection while dragging from `origin` to `index`: character-wise after a single click,
/// word-wise after a double click, line-wise after a triple click.
pub(crate) fn drag_selection(
    text: &str,
    origin: Selection,
    click_count: usize,
    index: usize,
) -> Selection {
    if click_count <= 1 {
        return Selection {
            anchor: origin.anchor,
            head: index,
        };
    }
    let from = origin.range();
    let to = if click_count == 2 {
        motion::word_range_at(text, index)
    } else {
        line_with_newline(text, index)
    };
    if to.start < from.start {
        Selection {
            anchor: from.end,
            head: to.start,
        }
    } else {
        Selection {
            anchor: from.start,
            head: to.end,
        }
    }
}

/// A horizontal block edge in window coordinates (horizontal rule, code block, callout, image,
/// diagram, or link card top) that external overlays can align to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorPerch {
    pub id: u64,
    pub left_x: Pixels,
    pub right_x: Pixels,
    pub y: Pixels,
}

impl Editor {
    pub fn new(doc: Document, cx: &mut Context<Self>) -> Self {
        Self {
            doc,
            focus: cx.focus_handle(),
            cache: Rc::default(),
            version: 0,
            live: false,
            conflict_operation: None,
            conflicts: Vec::new(),
            palette: Palette::default(),
            typography: Typography::default(),
            mono_font: gpui::font(default_mono_font_family()),
            images: Rc::default(),
            diagrams: diagram::Diagrams::default(),
            blocks_cache: RefCell::new(None),
            spans_cache: RefCell::new(None),
            layout: None,
            last_bounds: None,
            block_controls: Vec::new(),
            hovered_control: None,
            hovered_control_blocks: HoveredBlocks::default(),
            block_control_clip: None,
            pressed_control: None,
            marked_range: None,
            scroll: None,
            reveal_caret: false,
            align_top: Cell::new(0),
            last_scroll_y: Pixels::ZERO,
            blink_epoch: Instant::now(),
            blink_pending: Rc::default(),
            anim: Rc::default(),
            goal_x: None,
            drag: None,
            last_mouse: point(Pixels::ZERO, Pixels::ZERO),
            hovered_block: None,
            highlighted_block: None,
            hovered_table: None,
            table_handle_menu_at: None,
            block_menu_at: None,
            ctrl_tap: CtrlDoubleTap::default(),
            block_drag: None,
            block_drag_focus: None,
            block_drag_frame_pending: false,
            drag_motion: Rc::default(),
            drag_card: RefCell::new(None),
            copied_code: None,
            copied_card: None,
            callout_folds: std::collections::HashMap::new(),
            callout_fold_rev: 0,
            diagram_views: std::collections::HashMap::new(),
            diagram_view_rev: 0,
            cards: Rc::new(RefCell::new(crate::link_card::CardStore::default())),
            card_editing: std::collections::HashSet::new(),
            card_edit_rev: 0,
            hovered_card: None,
            callout_icon_at: None,
            search_matches: Vec::new(),
            active_match: None,
            slash: None,
            slash_has_matches: |trigger| !slash::filter_for(trigger).is_empty(),
            slash_dismissed: None,
            slash_at_mouse: None,
            link_suggest: None,
            link_dismissed: None,
            link_suggest_active: false,
            selection_menu_sig: None,
            note_link: None,
            tag_click: None,
            incoming_images: Vec::new(),
            enlarged: None,
            last_diagram_click: None,
            table_menu_at: None,
        }
    }

    /// The `/query` the slash menu is open for, if it is.
    pub fn slash(&self) -> Option<&SlashTrigger> {
        self.slash.as_ref()
    }

    /// Where the open slash menu's `/` is on screen (window coordinates, from the last paint
    /// and the scroll movement since); the menu goes just below it.
    pub fn slash_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        let trigger = self.slash.as_ref()?;
        if let Some(pos) = self.slash_at_mouse {
            return Some(gpui::Bounds::new(pos, gpui::size(px(1.0), px(1.0))));
        }
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let at = layout.position_for_index(trigger.start);
        Some(gpui::Bounds::new(
            point(bounds.origin.x + at.x, bounds.origin.y + moved + at.y),
            gpui::size(px(1.0), layout.line_height_at(trigger.start)),
        ))
    }

    /// Window coordinates of the current caret, for anchoring floating popovers such as the emoji
    /// picker right beside the cursor.
    pub fn caret_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let head = self.doc.selection().head;
        let at = layout.position_for_index(head);
        Some(gpui::Bounds::new(
            point(bounds.origin.x + at.x, bounds.origin.y + moved + at.y),
            gpui::size(px(1.0), layout.line_height_at(head)),
        ))
    }

    /// Current vertical scroll offset of the editor's outer scroll container (`<= 0`).
    pub fn scroll_offset_y(&self) -> Pixels {
        self.scroll.as_ref().map_or(Pixels::ZERO, |s| s.offset().y)
    }

    /// Left and right edge of the text column in window coordinates (from the last paint), so
    /// decoration behind the text can keep clear of it.
    pub fn text_column(&self) -> Option<(Pixels, Pixels)> {
        let b = self.last_bounds?;
        Some((b.origin.x, b.origin.x + b.size.width))
    }

    /// Returns horizontal block top edges currently laid out in window coordinates (horizontal
    /// rules, code blocks, callouts, link cards, diagrams, and standalone images), excluding the
    /// block containing the caret so overlays never obscure active editing.
    pub fn visible_perches(&self) -> Vec<EditorPerch> {
        if !self.live {
            return Vec::new();
        }
        let (Some(layout), Some(bounds)) = (self.layout.as_ref(), self.last_bounds) else {
            return Vec::new();
        };
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let head = self.doc.selection().head;
        let caret_line = layout
            .lines
            .partition_point(|l| l.start + l.len < head)
            .min(layout.lines.len().saturating_sub(1));
        let mut out = Vec::new();
        let mut push = |id: u64, left_x: Pixels, right_x: Pixels, y: Pixels| {
            if right_x - left_x >= px(52.0) {
                out.push(EditorPerch {
                    id,
                    left_x,
                    right_x,
                    y,
                });
            }
        };

        for cb in &layout.code_boxes {
            if caret_line >= cb.first && caret_line <= cb.last {
                continue;
            }
            push(
                (1u64 << 56) | (cb.first as u64),
                bounds.origin.x + cb.left + px(8.0),
                bounds.origin.x + bounds.size.width - cb.right_inset - px(44.0),
                bounds.origin.y + moved + cb.top,
            );
        }

        for cb in &layout.callout_boxes {
            if caret_line >= cb.first && caret_line <= cb.last {
                continue;
            }
            push(
                (2u64 << 56) | (cb.start as u64),
                bounds.origin.x + px(8.0),
                bounds.origin.x + bounds.size.width - px(44.0),
                bounds.origin.y + moved + cb.top,
            );
        }

        for card in &layout.card_boxes {
            if caret_line == card.line {
                continue;
            }
            push(
                (3u64 << 56) | (card.start as u64),
                bounds.origin.x + card.rect.origin.x + px(8.0),
                bounds.origin.x + card.rect.right() - px(44.0),
                bounds.origin.y + moved + card.rect.origin.y,
            );
        }

        for db in &layout.diagram_boxes {
            if caret_line >= db.first && caret_line <= db.last {
                continue;
            }
            push(
                (4u64 << 56) | (db.start as u64),
                bounds.origin.x + px(8.0),
                bounds.origin.x + bounds.size.width - px(92.0),
                bounds.origin.y + moved + db.top,
            );
        }

        for (idx, line) in layout.lines.iter().enumerate() {
            if idx == caret_line || line.callout_folded {
                continue;
            }
            if line.display.as_ref().is_some_and(|d| d.block.rule) {
                push(
                    (5u64 << 56) | (idx as u64),
                    bounds.origin.x + px(8.0),
                    bounds.origin.x + bounds.size.width - px(8.0),
                    bounds.origin.y + moved + line.y + line.height * 0.5,
                );
            } else if let Some(img) = &line.image
                && line.diagram_start.is_none()
            {
                push(
                    (6u64 << 56) | (idx as u64),
                    bounds.origin.x + line.x + px(4.0),
                    bounds.origin.x + line.x + img.width - px(4.0),
                    bounds.origin.y + moved + line.y + line.pad_top,
                );
            }
        }

        out
    }

    /// Window coordinates of the current non-empty selection's first line in Live mode, for
    /// anchoring the Notion-style selection formatting menu. Returns `None` while dragging,
    /// composing with an IME, showing the slash menu, or when scrolled out of view.
    pub fn selection_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        if !self.live
            || self.marked_range.is_some()
            || self.slash.is_some()
            || self.drag.is_some()
            || self.block_drag.is_some()
        {
            return None;
        }
        let sel = self.doc.selection();
        if sel.is_empty() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let range = sel.range();
        let p_start = layout.position_for_index(range.start);
        let p_end = layout.position_for_index(range.end);
        let line_h = layout.line_height_at(range.start);
        let (left, width) = if (p_start.y - p_end.y).abs() < px(1.0) {
            (
                p_start.x.min(p_end.x),
                (p_end.x - p_start.x).abs().max(px(1.0)),
            )
        } else {
            let right = bounds.size.width.max(p_start.x + px(1.0));
            (p_start.x, (right - p_start.x).max(px(1.0)))
        };
        let top = bounds.origin.y + moved + p_start.y;
        if let Some(scroll) = &self.scroll {
            let view = scroll.bounds();
            if view.size.height > Pixels::ZERO && (top + line_h < view.top() || top > view.bottom())
            {
                return None;
            }
        }
        Some(gpui::Bounds::new(
            point(bounds.origin.x + left, top),
            gpui::size(width, line_h),
        ))
    }

    /// Emits [`EditorEvent::SelectionChanged`] whenever the selection menu should appear, move,
    /// or disappear, without notifying on ordinary caret blinks.
    fn sync_selection_menu(&mut self, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let next = if self.live
            && !sel.is_empty()
            && self.marked_range.is_none()
            && self.slash.is_none()
            && self.drag.is_none()
            && self.block_drag.is_none()
        {
            Some(sel.range())
        } else {
            None
        };
        if next != self.selection_menu_sig {
            self.selection_menu_sig = next;
            cx.emit(EditorEvent::SelectionChanged);
        }
    }

    /// Recomputes the slash menu from the text and caret; tells listeners when it changed.
    /// Only in Live mode (Source mode has no spans), and never over a selection or while an
    /// input-method composition is open.
    pub fn set_slash_matcher(
        &mut self,
        matcher: fn(&SlashTrigger) -> bool,
        cx: &mut Context<Self>,
    ) {
        self.slash_has_matches = matcher;
        self.refresh_slash(cx);
    }

    pub fn refresh_slash(&mut self, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let mut next = if self.marked_range.is_some() || !sel.is_empty() {
            None
        } else {
            self.spans().and_then(|spans| {
                slash::trigger(self.doc.text(), sel.head, &spans).filter(self.slash_has_matches)
            })
        };
        match (self.slash_dismissed, &next) {
            (Some(at), Some(t)) if t.start == at => next = None,
            (Some(_), _) => self.slash_dismissed = None,
            _ => {}
        }
        if next != self.slash {
            self.slash = next;
            self.slash_at_mouse = None;
            cx.emit(EditorEvent::Slash);
        }
        self.refresh_link_suggest(cx);
        self.sync_selection_menu(cx);
    }

    /// Recomputes whether the caret is inside a `[[query` or `[label](query` link completion.
    pub fn refresh_link_suggest(&mut self, cx: &mut Context<Self>) {
        let sel = self.doc.selection();
        let mut next = if self.slash.is_some() || self.marked_range.is_some() || !sel.is_empty() {
            None
        } else {
            let spans = self.spans();
            let slice = spans.as_deref().map_or(&[][..], Vec::as_slice);
            link::link_trigger(self.doc.text(), slice, sel.head)
        };
        match (self.link_dismissed, &next) {
            (Some(at), Some(t)) if t.range.start == at => next = None,
            (Some(_), _) => self.link_dismissed = None,
            _ => {}
        }
        if next != self.link_suggest {
            if next.is_none() {
                self.link_suggest_active = false;
            }
            self.link_suggest = next;
            cx.emit(EditorEvent::LinkSuggest);
        }
    }

    /// The current note-link completion trigger, if any.
    pub fn link_trigger(&self) -> Option<&LinkTrigger> {
        self.link_suggest.as_ref()
    }

    /// Tells the editor whether the host currently displays a link completion popup (so navigation
    /// keys are only intercepted while a popup is actually open).
    pub fn set_link_suggest_active(&mut self, active: bool) {
        self.link_suggest_active = active && self.link_suggest.is_some();
    }

    /// Window coordinates of the active link trigger's start, for anchoring the completion popup.
    pub fn link_anchor(&self) -> Option<gpui::Bounds<Pixels>> {
        let trigger = self.link_suggest.as_ref()?;
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let moved = self
            .scroll
            .as_ref()
            .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
        let at = layout.position_for_index(trigger.range.start);
        Some(gpui::Bounds::new(
            point(bounds.origin.x + at.x, bounds.origin.y + moved + at.y),
            gpui::size(px(1.0), layout.line_height_at(trigger.range.start)),
        ))
    }

    /// Closes the link completion popup for its current trigger (as Escape does).
    pub fn close_link_suggest(&mut self, cx: &mut Context<Self>) {
        self.link_suggest_key(SlashKey::Close, cx);
    }

    fn link_suggest_key(&mut self, key: SlashKey, cx: &mut Context<Self>) -> bool {
        if !self.link_suggest_active || self.link_suggest.is_none() {
            return false;
        }
        if key == SlashKey::Close {
            self.link_dismissed = self.link_suggest.as_ref().map(|t| t.range.start);
            self.link_suggest = None;
            self.link_suggest_active = false;
            cx.emit(EditorEvent::LinkSuggest);
        } else {
            cx.emit(EditorEvent::LinkSuggestKey(key));
        }
        true
    }

    /// Replaces the active link trigger with a standard Markdown link to `rel_path` as one undo
    /// step.
    pub fn apply_link_completion(
        &mut self,
        title: &str,
        rel_path: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_link_completion_with_anchor(title, rel_path, None, cx)
    }

    /// Replaces the active link trigger with a standard Markdown link (with optional `#anchor`
    /// and honoring any `|label` alias in the trigger) as one undo step.
    pub fn apply_link_completion_with_anchor(
        &mut self,
        title: &str,
        rel_path: &str,
        anchor: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(trigger) = self.link_suggest.take() else {
            return false;
        };
        self.link_suggest_active = false;
        self.link_dismissed = None;
        let edit = link::apply_link_completion_with_anchor(
            self.doc.text(),
            &trigger,
            title,
            rel_path,
            anchor,
        );
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        true
    }

    /// Applies byte-exact link rewrites (e.g. after renaming a linked note) to the open document.
    pub fn apply_link_rewrites(
        &mut self,
        rewrites: &[link::LinkRewrite],
        cx: &mut Context<Self>,
    ) -> bool {
        if rewrites.is_empty() {
            return false;
        }
        let updated = link::apply_link_rewrites(self.doc.text(), rewrites);
        let len = self.doc.text().len();
        let caret = self.doc.selection().head.min(updated.len());
        let edit = diana_core::FormatEdit {
            range: 0..len,
            replacement: updated,
            selection: diana_core::Selection::caret(caret),
        };
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        true
    }

    /// Closes the slash menu for its `/` (as Escape does), e.g. when the window loses the focus.
    pub fn close_slash(&mut self, cx: &mut Context<Self>) {
        self.slash_key(SlashKey::Close, cx);
    }

    /// Passes `key` to the slash menu when it is open. Returns whether it was taken.
    fn slash_key(&mut self, key: SlashKey, cx: &mut Context<Self>) -> bool {
        if self.slash.is_none() {
            return false;
        }
        if key == SlashKey::Close {
            self.slash_dismissed = if self.slash_at_mouse.is_some() {
                None
            } else {
                self.slash.as_ref().map(|t| t.start)
            };
            self.slash = None;
            self.slash_at_mouse = None;
            cx.emit(EditorEvent::Slash);
            cx.notify();
        } else {
            cx.emit(EditorEvent::SlashKey(key));
        }
        true
    }

    /// Runs a slash command on the open menu's `/query`: it is replaced by what the command
    /// writes, as one undo step. For [`SlashAction::Emoji`] only the `/query` is removed (the
    /// caller then opens the picker). Returns whether anything was done.
    pub fn run_slash(&mut self, action: SlashAction, cx: &mut Context<Self>) -> bool {
        let Some(trigger) = self.slash.clone() else {
            return false;
        };
        let caret = self.doc.selection().head;
        if action == SlashAction::FormatSpacing {
            self.slash = None;
            self.slash_at_mouse = None;
            cx.emit(EditorEvent::Slash);
            self.sync_selection_menu(cx);
            self.format_spacing(cx);
            return true;
        }
        if matches!(
            action,
            SlashAction::Emoji | SlashAction::Attachment | SlashAction::Properties
        ) {
            if trigger.start < caret {
                self.edit(cx, |d, now| {
                    d.replace(trigger.start..caret, "", diana_core::EditKind::Other, now)
                });
            } else {
                self.slash = None;
                self.slash_at_mouse = None;
                cx.emit(EditorEvent::Slash);
                self.sync_selection_menu(cx);
                cx.notify();
            }
            return true;
        }
        let Some(edit) = slash::apply(self.doc.text(), &trigger, caret, action) else {
            return false;
        };
        let prev_total = self.layout.as_ref().map(|l| l.total_height);
        let old_line_h = self
            .layout
            .as_ref()
            .and_then(|l| l.line_for_index(trigger.start).map(|i| l.lines[i].height))
            .unwrap_or(px(28.0));
        let edit_start = edit.range.start;
        let edit_len = edit.replacement.len();
        if action == SlashAction::LinkCard {
            self.card_editing.insert(edit_start);
            self.card_edit_rev += 1;
        }
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        if self.live && action.is_block() {
            let style = cx
                .try_global::<BlockAnim>()
                .map_or_else(BlockAnimStyle::default, |b| b.0);
            let text = self.doc.text();
            let spawn_start = if action == SlashAction::Divider {
                let end = (edit_start + edit_len).min(text.len());
                let dash = text
                    .get(edit_start..end)
                    .and_then(|s| s.find("---"))
                    .unwrap_or(0);
                motion::line_range(text, (edit_start + dash).min(text.len())).start
            } else {
                motion::line_range(text, edit_start.min(text.len())).start
            };
            let kind = match action {
                SlashAction::Callout
                | SlashAction::CodeBlock
                | SlashAction::Mermaid
                | SlashAction::PlantUml
                | SlashAction::Math
                | SlashAction::LinkCard
                | SlashAction::Table => block_anim::SpawnKind::Container,
                SlashAction::Divider => block_anim::SpawnKind::Rule,
                _ => block_anim::SpawnKind::InlineBlock,
            };
            self.anim.borrow_mut().block_spawn =
                block_anim::BlockSpawn::new(spawn_start, kind, prev_total, old_line_h, style);
        }
        true
    }

    /// The note's Markdown spans in Live mode (parsed once per text version), `None` in
    /// Source mode.
    pub(crate) fn spans(&self) -> Option<Rc<Vec<Span>>> {
        if !self.live {
            return None;
        }
        let mut cache = self.spans_cache.borrow_mut();
        match cache.as_ref() {
            Some((version, spans)) if *version == self.version => Some(spans.clone()),
            _ => {
                let spans = Rc::new(markdown::parse(self.doc.text()));
                *cache = Some((self.version, spans.clone()));
                Some(spans)
            }
        }
    }

    fn blocks(&self) -> Option<Rc<Vec<Block>>> {
        let mut cache = self.blocks_cache.borrow_mut();
        let spans = self.spans()?;
        if let Some((version, blocks)) = cache.as_ref()
            && *version == self.version
        {
            return Some(blocks.clone());
        }
        let blocks = Rc::new(block_edit::blocks(self.doc.text(), &spans));
        *cache = Some((self.version, blocks.clone()));
        Some(blocks)
    }

    fn handles_visible(&self) -> bool {
        self.live && self.marked_range.is_none() && self.drag.is_none()
    }

    fn table_under_pointer(&self, position: Point<Pixels>) -> Option<(usize, Option<TableHandle>)> {
        if !self.handles_visible() {
            return None;
        }
        let bounds = self.last_bounds?;
        if self
            .scroll
            .as_ref()
            .is_some_and(|scroll| !scroll.bounds().contains(&position))
        {
            return None;
        }
        let local = position - bounds.origin;
        let table = self.layout.as_ref()?.table_at(local)?;
        Some((table.start, table.handle_at(local)))
    }

    fn handle_under_pointer(&self, position: Point<Pixels>) -> Option<Handle> {
        if let Some((start, Some(handle))) = self.table_under_pointer(position) {
            return Some(Handle::Table(start, handle));
        }
        self.block_under_pointer(position)
            .and_then(|(index, on_handle)| on_handle.then_some(Handle::Block(index)))
    }

    /// Takes the table start, selected row or column, and window position of a handle click.
    pub fn take_table_handle_menu(&mut self) -> Option<(usize, TableHandle, Point<Pixels>)> {
        self.table_handle_menu_at.take()
    }

    /// Applies a table operation to the handle's row or column without moving the caret first.
    pub fn table_handle_op(
        &mut self,
        start: usize,
        handle: TableHandle,
        op: TableOp,
        cx: &mut Context<Self>,
    ) {
        let (row, column) = match handle {
            TableHandle::Row(row) => (row, 0),
            TableHandle::Column(column) => (0, column),
        };
        let pending_delete = (op == TableOp::DeleteTable)
            .then(|| {
                let layout = self.layout.as_ref()?;
                let table = layout.table_starting_at(start)?;
                let first = layout.line_for_index(table.start)?;
                let last = first + table.rows.len();
                let last = last.min(layout.lines.len().saturating_sub(1));
                self.capture_block_delete(first, last, first, table.top(), table.bottom(), cx)
            })
            .flatten();
        let prev_version = self.version;
        self.edit_block(cx, |text, spans| {
            table_edit::apply_at_cell(text, spans, start, row, column, op)
        });
        if self.version != prev_version {
            self.install_block_delete(pending_delete);
        }
    }

    fn block_under_pointer(&self, position: Point<Pixels>) -> Option<(usize, bool)> {
        if !self.handles_visible() {
            return None;
        }
        let bounds = self.last_bounds?;
        if self
            .scroll
            .as_ref()
            .is_some_and(|scroll| !scroll.bounds().contains(&position))
        {
            return None;
        }
        let local = position - bounds.origin;
        if local.x < -px(BlockMetrics::HANDLE_WIDTH) || local.x >= bounds.size.width {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let block = layout.block_at(local.y)?;
        if self.blocks()?.get(block.index)?.kind == BlockKind::FrontMatter {
            return None;
        }
        let (h_top, h_bottom) = layout.handle_band(block);
        let on_handle = local.x < Pixels::ZERO && local.y >= h_top && local.y < h_bottom;
        (local.x >= Pixels::ZERO || on_handle).then_some((block.index, on_handle))
    }

    /// Highlights (or clears the highlight of) a top-level block while its handle menu is open.
    pub fn set_highlighted_block(&mut self, block: Option<usize>, cx: &mut Context<Self>) {
        if self.highlighted_block != block {
            self.highlighted_block = block;
            cx.notify();
        }
    }

    /// Takes the block index and window position of a handle click.
    pub fn take_block_menu(&mut self) -> Option<(usize, Point<Pixels>)> {
        self.block_menu_at.take()
    }

    /// Which directions a block can move from its current position.
    pub fn block_moves(&self, index: usize) -> (bool, bool) {
        let Some(blocks) = self.blocks() else {
            return (false, false);
        };
        if blocks
            .get(index)
            .is_none_or(|block| block.kind == BlockKind::FrontMatter)
        {
            return (false, false);
        }
        let up = index
            .checked_sub(1)
            .is_some_and(|i| blocks[i].kind != BlockKind::FrontMatter);
        (up, index + 1 < blocks.len())
    }

    /// Moves a block before the given destination as one undo step.
    pub fn move_block(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.edit_block(cx, |text, spans| {
            block_edit::move_block(text, spans, from, to)
        });
    }

    /// Moves a block to an explicit [`block_edit::DropTarget`] as one undo step.
    pub fn move_block_to(
        &mut self,
        from: usize,
        target: block_edit::DropTarget,
        cx: &mut Context<Self>,
    ) {
        self.edit_block(cx, |text, spans| {
            block_edit::move_block_to(text, spans, from, target)
        });
    }

    /// Puts a block's Markdown on the clipboard (without its trailing line break).
    pub fn copy_block(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(range) = self
            .blocks()
            .and_then(|blocks| blocks.get(index).map(|block| block.range.clone()))
        else {
            return false;
        };
        let Some(text) = self.doc.text().get(range) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(
            text.trim_end_matches('\n').to_owned(),
        ));
        true
    }

    /// Whether top-level block `index` can be converted via "Turn into".
    pub fn block_can_turn_into(&self, index: usize) -> bool {
        self.blocks()
            .and_then(|blocks| blocks.get(index).map(|b| block_edit::can_turn_into(b.kind)))
            .unwrap_or(false)
    }

    /// Window-coordinate `(top, bottom)` of top-level block `index`, if currently laid out.
    pub fn block_vertical_bounds(&self, index: usize) -> Option<(Pixels, Pixels)> {
        let bounds = self.last_bounds?;
        let layout = self.layout.as_ref()?;
        let (_, _, top, bottom) = layout.block_visual_span(index)?;
        Some((bounds.origin.y + top, bounds.origin.y + bottom))
    }

    /// Converts top-level block `index` into `target` as one undo step.
    pub fn turn_block_into(
        &mut self,
        index: usize,
        target: block_edit::TurnInto,
        cx: &mut Context<Self>,
    ) {
        self.edit_block(cx, |text, spans| {
            block_edit::turn_into(text, spans, index, target)
        });
    }

    /// Deletes a block as one undo step.
    pub fn delete_block(&mut self, index: usize, cx: &mut Context<Self>) {
        let pending_delete = self.layout.as_ref().and_then(|layout| {
            let (first, last, span_top, span_bottom) = layout.block_visual_span(index)?;
            let top = layout
                .lines
                .get(first)
                .map_or(span_top, |l| l.y.min(span_top));
            let bottom = layout
                .lines
                .get(last)
                .map_or(span_bottom, |l| (l.y + l.height).max(span_bottom));
            self.capture_block_delete(first, last, first, top, bottom, cx)
        });
        let prev_version = self.version;
        self.edit_block(cx, |text, spans| {
            block_edit::delete_block(text, spans, index)
        });
        if self.version != prev_version {
            self.install_block_delete(pending_delete);
        }
    }

    fn capture_block_delete(
        &self,
        first: usize,
        last: usize,
        after_line: usize,
        span_top: Pixels,
        span_bottom: Pixels,
        cx: &App,
    ) -> Option<block_anim::BlockDelete> {
        if !self.live {
            return None;
        }
        let layout = self.layout.as_ref()?.clone();
        let style = cx
            .try_global::<block_anim::BlockAnim>()
            .map(|b| b.0)
            .unwrap_or_default();
        block_anim::BlockDelete::new(
            layout,
            first,
            last,
            after_line,
            span_top,
            span_bottom,
            style,
        )
    }

    fn capture_block_delete_range(
        &self,
        start_byte: usize,
        end_byte: usize,
        keep_empty_line: bool,
        cx: &App,
    ) -> Option<block_anim::BlockDelete> {
        let layout = self.layout.as_ref()?;
        let first = layout.line_for_index(start_byte)?;
        let last_probe = end_byte.saturating_sub(1).max(start_byte);
        let last = layout
            .line_for_index(last_probe)
            .unwrap_or(first)
            .max(first);
        let top = layout.lines.get(first)?.y;
        let last_line = layout.lines.get(last)?;
        let bottom = last_line.y + last_line.height;
        let after_line = if keep_empty_line { first + 1 } else { first };
        self.capture_block_delete(first, last, after_line, top, bottom, cx)
    }

    fn install_block_delete(&self, delete: Option<block_anim::BlockDelete>) {
        if let Some(delete) = delete {
            let mut anim = self.anim.borrow_mut();
            anim.block_spawn = None;
            anim.callout_fold = None;
            anim.block_delete = Some(delete);
        }
    }

    /// If a block menu is open (`highlighted_block.is_some()`), hands `key` to the workspace
    /// instead of moving the editor caret or editing text.
    fn block_menu_key(&mut self, key: BlockMenuKey, cx: &mut Context<Self>) -> bool {
        if self.highlighted_block.is_none() {
            return false;
        }
        cx.emit(EditorEvent::BlockMenuKey(key));
        true
    }

    /// Selects the top-level block containing the caret (opening its block menu and lift
    /// highlight), or closes it if a block is already selected.
    fn select_current_block(&mut self, cx: &mut Context<Self>) {
        if self.highlighted_block.is_some() {
            self.block_menu_at = None;
            cx.emit(EditorEvent::BlockMenu);
            return;
        }
        if !self.handles_visible() || self.marked_range.is_some() {
            return;
        }
        let (Some(bounds), Some(layout)) = (self.last_bounds, self.layout.as_ref()) else {
            return;
        };
        let Some(line) = layout.line_for_index(self.doc.selection().head) else {
            return;
        };
        let Some(block) = layout
            .block_boxes
            .iter()
            .find(|b| b.first <= line && line <= b.last)
        else {
            return;
        };
        if self
            .blocks()
            .and_then(|blocks| blocks.get(block.index).map(|b| b.kind))
            == Some(BlockKind::FrontMatter)
        {
            return;
        }
        let (h_top, h_bottom) = layout.handle_band(block);
        let position = point(
            bounds.origin.x - px(BlockMetrics::HANDLE_WIDTH * 0.5 + 3.0),
            bounds.origin.y + (h_top + h_bottom) * 0.5,
        );
        self.block_menu_at = Some((block.index, position));
        cx.emit(EditorEvent::BlockMenu);
    }

    fn move_block_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let caret = self.doc.selection().head;
        let operation = if delta < 0 {
            block_edit::move_block_up
        } else {
            block_edit::move_block_down
        };
        self.edit_block(cx, |text, spans| operation(text, spans, caret));
    }

    fn edit_block(
        &mut self,
        cx: &mut Context<Self>,
        operation: impl FnOnce(&str, &[Span]) -> Option<diana_core::FormatEdit>,
    ) {
        if self.marked_range.is_none()
            && let Some(spans) = self.spans()
            && let Some(edit) = operation(self.doc.text(), &spans)
        {
            self.edit(cx, |d, now| d.apply_edit(edit, now));
        }
    }

    /// Sets the folder relative image addresses are resolved against (the note's folder).
    pub fn set_base_dir(&mut self, dir: Option<std::path::PathBuf>, cx: &mut Context<Self>) {
        {
            let mut images = self.images.borrow_mut();
            images.base_dir = dir;
            images.clear();
        }
        self.version += 1;
        cx.notify();
    }

    /// Sets the colors the editor draws with (see [`Palette`]).
    pub fn set_palette(&mut self, palette: Palette, cx: &mut Context<Self>) {
        if self.palette != palette {
            self.palette = palette;
            self.version += 1;
            cx.notify();
        }
    }

    /// Sets the vertical rhythm and spacing parameters for Live mode (see [`Typography`]).
    pub fn set_typography(&mut self, typography: Typography, cx: &mut Context<Self>) {
        if self.typography != typography {
            self.typography = typography;
            self.version += 1;
            cx.notify();
        }
    }

    /// Sets the fixed-width font (and its fallbacks) used for inline code, code blocks and front
    /// matter.
    pub fn set_mono_font(&mut self, font: gpui::Font, cx: &mut Context<Self>) {
        if self.mono_font != font {
            self.mono_font = font;
            self.version += 1;
            cx.notify();
        }
    }

    /// Switches between Live rendering and Source mode. The text is never touched.
    pub fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        if self.live != live {
            self.cancel_block_drag(cx);
            self.anim.borrow_mut().block_spawn = None;
            self.live = live;
            self.clamp_selection_to_visible();
            self.version += 1;
            self.clamp_callout_selection();
            self.refresh_slash(cx);
            cx.notify();
        }
    }

    /// Byte offset where the visible body starts in Live mode (past hidden front matter).
    fn visible_start(&self) -> usize {
        if !self.live {
            return 0;
        }
        layout::hidden_front_matter_len(self.doc.text())
    }

    /// Keeps the caret and selection out of front matter hidden in Live mode.
    fn clamp_selection_to_visible(&mut self) {
        let min = self.visible_start();
        if min == 0 {
            return;
        }
        let sel = self.doc.selection();
        if sel.anchor < min || sel.head < min {
            self.doc.set_selection(Selection {
                anchor: sel.anchor.max(min),
                head: sel.head.max(min),
            });
        }
    }

    /// When a note consists solely of hidden front matter with no trailing newline, starts a new
    /// line below it before typing so edits never corrupt the closing `---`.
    pub(crate) fn ensure_body_line_after_front_matter(&mut self) {
        let min = self.visible_start();
        if min == 0 || min != self.doc.text().len() {
            return;
        }
        let sel = self.doc.selection();
        if sel.head < min {
            return;
        }
        self.marked_range = None;
        self.doc
            .replace(min..min, "\n", diana_core::EditKind::Other, Instant::now());
        self.doc.set_selection(Selection::caret(min + 1));
    }

    /// Jumps to `line` (zero-based; past the end means the last line): the caret goes to its start
    /// and the next few frames keep that line at the top of the view. The position is worked out
    /// from the layout of each frame, so it is right even where line heights were only guessed.
    pub fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let (offset, _) = self.line_start_offset(line);
        self.doc.set_selection(Selection::caret(offset));
        self.align_top.set(ALIGN_FRAMES);
        {
            let mut anim = self.anim.borrow_mut();
            anim.caret_visual = None;
            anim.caret_scroll.cancel();
            anim.jump_flash = None;
        }
        self.moved(cx);
    }

    /// Navigates to `line` inside the current note (e.g. clicking an outline heading), honoring
    /// [`OutlineScroll`] and [`TypewriterMode`] and flashing a subtle highlight on the destination
    /// line.
    pub fn go_to_line_smooth(&mut self, line: usize, cx: &mut Context<Self>) {
        let (offset, target_line) = self.line_start_offset(line);
        self.doc.set_selection(Selection::caret(offset));
        let style = cx
            .try_global::<OutlineScroll>()
            .map_or_else(OutlineScrollStyle::default, |s| s.0);
        let typewriter = cx.try_global::<TypewriterMode>().is_some_and(|t| t.0);
        {
            let mut anim = self.anim.borrow_mut();
            anim.caret_visual = None;
            anim.jump_flash = Some(scroll::JumpFlash::new(target_line, Instant::now()));
            if style == OutlineScrollStyle::Instant && !typewriter {
                anim.caret_scroll.cancel();
                self.align_top.set(ALIGN_FRAMES);
            } else {
                self.align_top.set(0);
                anim.caret_scroll.start_jump(style);
            }
        }
        self.moved(cx);
        if self.align_top.get() == 0 {
            // Let CaretScroll keep its Jump goal rather than reverting to FollowCaret.
            self.reveal_caret = false;
        }
    }

    /// Byte offset of the start of `line` (clamped to `text.len()`) and the resolved line index.
    fn line_start_offset(&self, line: usize) -> (usize, usize) {
        let text = self.doc.text();
        let mut offset = 0;
        let mut last_line = 0;
        for (i, l) in text.split('\n').enumerate() {
            last_line = i;
            if i < line {
                offset += l.len() + 1;
            }
        }
        (offset.min(text.len()), line.min(last_line))
    }

    /// Called when the user scrolls manually (wheel or touchpad): cancels any caret-follow scroll
    /// and gently fades out the typewriter focus veil so the user can browse freely.
    pub fn on_manual_scroll(&self) {
        let mut anim = self.anim.borrow_mut();
        anim.caret_scroll.cancel();
        anim.focus_dim.yield_to_browse();
    }

    /// Whether the editor is currently scrolling to keep the caret in view.
    pub fn is_caret_scrolling(&self) -> bool {
        self.reveal_caret || self.anim.borrow().caret_scroll.is_active()
    }

    /// The line (zero-based) at the top of the visible part of the note, from the last paint.
    /// `None` before the first paint or without a scroll container.
    pub fn top_line(&self) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let bounds = self.last_bounds?;
        let scroll = self.scroll.as_ref()?;
        // where the editor's top is now: it moves with the scroll offset since the last paint
        let top = bounds.origin.y + (scroll.offset().y - self.last_scroll_y);
        let probe = (scroll.bounds().top() + px(24.0) - top).max(Pixels::ZERO);
        let index = layout.lines.partition_point(|l| l.y + l.height <= probe);
        Some(index.min(layout.lines.len().saturating_sub(1)))
    }

    /// A number that changes whenever the text changes (and for some display changes too), for
    /// caching what is derived from the text.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Caret opacity (`0.0..=1.0`) for smooth breathing blink, and how long until the next wake:
    /// - `None`: blinking is off (no wake needed);
    /// - `Some(Duration::ZERO)`: currently fading (needs the next animation frame);
    /// - `Some(d)`: holding solid on or off (sleep `d` before waking).
    pub(crate) fn caret_blink_state(&self, cx: &App) -> (f32, Option<Duration>) {
        let blinking = cx.try_global::<CaretBlink>().is_none_or(|b| b.0);
        if !blinking {
            return (1.0, None);
        }
        let elapsed = self.blink_epoch.elapsed().as_millis();
        if elapsed < BLINK_HOLD_INITIAL {
            let rem = (BLINK_HOLD_INITIAL - elapsed).max(16) as u64;
            return (1.0, Some(Duration::from_millis(rem)));
        }
        let t = (elapsed - BLINK_HOLD_INITIAL) % BLINK_CYCLE_MS;
        let off_end = BLINK_FADE_MS + BLINK_OFF_MS;
        let fade_in_end = off_end + BLINK_FADE_MS;
        if t < BLINK_FADE_MS {
            let p = t as f32 / BLINK_FADE_MS as f32;
            let alpha = 0.5 * (1.0 + (std::f32::consts::PI * p).cos());
            (alpha, Some(Duration::ZERO))
        } else if t < off_end {
            let rem = (off_end - t).max(16) as u64;
            (0.0, Some(Duration::from_millis(rem)))
        } else if t < fade_in_end {
            let p = (t - off_end) as f32 / BLINK_FADE_MS as f32;
            let alpha = 0.5 * (1.0 - (std::f32::consts::PI * p).cos());
            (alpha, Some(Duration::ZERO))
        } else {
            let rem = (BLINK_CYCLE_MS - t).max(16) as u64;
            (1.0, Some(Duration::from_millis(rem)))
        }
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn doc_mut(&mut self) -> &mut Document {
        &mut self.doc
    }

    /// The scroll container the editor sits in, used to keep the caret visible.
    pub fn set_scroll_handle(&mut self, handle: ScrollHandle) {
        self.scroll = Some(handle);
    }

    /// Records a programmatic scroll adjustment made by the workspace (such as compensating for
    /// minimal-mode chrome transitions) so it is not treated as a manual scrollbar drag.
    pub fn sync_scroll_y(&mut self, y: Pixels) {
        self.last_scroll_y = y;
    }

    #[cfg(test)]
    pub(crate) fn last_bounds(&self) -> Option<gpui::Bounds<Pixels>> {
        self.last_bounds
    }

    /// Replaces the document (for example after the file was reloaded from disk).
    pub fn set_document(&mut self, doc: Document, cx: &mut Context<Self>) {
        self.block_controls.clear();
        self.pressed_control = None;
        self.copied_code = None;
        self.copied_card = None;
        let caret = self.doc.selection().head;
        self.cancel_block_drag(cx);
        self.hovered_block = None;
        self.hovered_table = None;
        self.anim.borrow_mut().reset();
        self.doc = doc;
        self.set_conflict_operation(None, cx);
        let len = self.doc.text().len();
        let mut at = caret.min(len);
        while !self.doc.text().is_char_boundary(at) {
            at -= 1;
        }
        self.doc.set_selection(Selection::caret(at));
        self.clamp_selection_to_visible();
        self.marked_range = None;
        self.images.borrow_mut().clear();
        self.version += 1;
        self.reveal_caret = true;
        self.slash_dismissed = None;
        self.link_dismissed = None;
        self.refresh_slash(cx);
        cx.notify();
    }

    // ---- change notification -----------------------------------------------------------

    /// Ends an input-method composition without changing the text.
    pub(crate) fn unmark(&mut self) {
        if self.marked_range.take().is_some() {
            self.version += 1;
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.changed_with(None, cx);
    }

    fn changed_with(&mut self, callout_settings: Option<usize>, cx: &mut Context<Self>) {
        self.refresh_conflicts();
        self.cancel_block_drag(cx);
        {
            let mut anim = self.anim.borrow_mut();
            anim.callout_fold = None;
            anim.block_delete = None;
            anim.edit_flash = None;
            anim.focus_dim.wake();
        }
        self.hovered_block = None;
        self.hovered_table = None;
        self.version += 1;
        self.clamp_callout_selection();
        self.reveal_caret = true;
        self.blink_epoch = Instant::now();
        self.goal_x = None;
        self.sync_card_editing();
        cx.emit(EditorEvent::Changed { callout_settings });
        self.refresh_slash(cx);
        self.queue_card_metadata(cx);
        cx.notify();
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        self.clamp_callout_selection();
        self.anim.borrow_mut().focus_dim.wake();
        self.reveal_caret = true;
        self.blink_epoch = Instant::now();
        self.goal_x = None;
        self.sync_card_editing();
        self.refresh_slash(cx);
        self.queue_card_metadata(cx);
        cx.notify();
    }

    /// Replaces a raw byte range (such as a front matter edit) as one undo step while keeping the
    /// caret anchored to the same spot in the visible body.
    pub fn replace_raw_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let sel = self.doc.selection();
        let old_end = range.end;
        let delta = replacement.len() as isize - (range.end - range.start) as isize;
        self.marked_range = None;
        self.doc.replace(
            range,
            replacement,
            diana_core::EditKind::Other,
            Instant::now(),
        );
        let len = self.doc.text().len();
        let shift = |pos: usize| {
            if pos >= old_end {
                ((pos as isize) + delta).clamp(0, len as isize) as usize
            } else {
                pos.min(len)
            }
        };
        self.doc.set_selection(Selection {
            anchor: shift(sel.anchor),
            head: shift(sel.head),
        });
        self.clamp_selection_to_visible();
        self.changed(cx);
    }

    fn callout_title_at(&self, at: usize) -> Option<(usize, Range<usize>)> {
        if !self.live {
            return None;
        }
        let line = motion::line_range(self.doc.text(), at);
        let title = diana_core::callout::title_range(&self.doc.text()[line.clone()])?;
        self.spans()?
            .iter()
            .any(|span| span.range.start == line.start && span.callout.is_some())
            .then_some((line.start, line.start + title.start..line.end))
    }

    /// For a blockquote (or callout body) line in Live mode, returns `(line_start, content_range)`
    /// where `content_range` begins right after the hidden leading `> ` / `>> ` marker(s).
    fn quote_content_at(&self, index: usize) -> Option<(usize, Range<usize>)> {
        if !self.live || self.callout_title_at(index).is_some() {
            return None;
        }
        let text = self.doc.text();
        let line = motion::line_range(text, index);
        let spans = self.spans()?;
        let content_start = spans
            .iter()
            .filter(|span| {
                matches!(span.kind, markdown::SpanKind::BlockQuote { .. })
                    && span.range.start <= line.end
                    && line.start <= span.range.end
            })
            .flat_map(|span| span.markers.iter())
            .find_map(|marker| {
                (marker.range.start >= line.start && marker.range.end <= line.end)
                    .then_some(marker.range.end)
            })?;
        Some((line.start, content_start..line.end))
    }

    /// Backspace inside an empty fenced code block deletes both the opening and closing fences
    /// together, leaving an empty line at the block's start with a delete animation.
    fn backspace_empty_code_block(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.doc.selection();
        if !self.live || !selection.is_empty() {
            return false;
        }
        let head = selection.head;
        let Some(span_range) = self.spans().and_then(|spans| {
            spans
                .iter()
                .find(|s| {
                    s.kind == markdown::SpanKind::CodeBlock
                        && head >= s.range.start
                        && head <= s.range.end
                })
                .map(|s| s.range.clone())
        }) else {
            return false;
        };
        let text = self.doc.text();
        let start = span_range.start;
        let block_end = text[start..span_range.end].trim_end_matches('\n').len() + start;
        let block = &text[start..block_end];
        let Some(first_nl) = block.find('\n') else {
            return false;
        };
        let open_end = start + first_nl;
        let close_rel = block.rfind('\n').map_or(0, |i| i + 1);
        let close_start = start + close_rel;
        if close_start <= open_end {
            return false;
        }
        let open_trimmed = block[..first_nl].trim_start();
        let fence_char = if open_trimmed.starts_with("```") {
            '`'
        } else if open_trimmed.starts_with("~~~") {
            '~'
        } else {
            return false;
        };
        let close_trimmed = block[close_rel..].trim();
        if close_trimmed.len() < 3 || !close_trimmed.chars().all(|c| c == fence_char) {
            return false;
        }
        // Only trigger when the caret is in the body (or at the very start of the opening fence)
        // so Backspace on the language tag still edits the language normally.
        if !(head == start || (head > open_end && head <= close_start)) {
            return false;
        }
        let body = &text[open_end + 1..close_start];
        if !body.trim().is_empty() {
            return false;
        }
        let pending_delete = self.capture_block_delete_range(start, block_end, true, cx);
        self.edit(cx, |d, now| {
            d.replace(start..block_end, "", diana_core::EditKind::Delete, now);
            d.set_selection(Selection::caret(start));
        });
        self.install_block_delete(pending_delete);
        true
    }

    fn backspace_list_or_code(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.live {
            return false;
        }
        let Some(edit) =
            diana_core::list_edit::backspace_edit(self.doc.text(), self.doc.selection())
        else {
            return false;
        };
        self.edit(cx, |d, now| {
            d.replace(
                edit.range,
                &edit.replacement,
                diana_core::EditKind::Other,
                now,
            );
            d.set_selection(edit.selection);
        });
        true
    }

    fn backspace_quote_prefix(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.doc.selection();
        if !selection.is_empty() {
            return false;
        }
        let Some((line, content)) = self.quote_content_at(selection.head) else {
            return false;
        };
        if selection.head != content.start {
            return false;
        }
        let prefix = &self.doc.text()[line..content.start];
        let Some(gt) = prefix.rfind('>') else {
            return false;
        };
        let remove = if prefix[..gt].contains('>') {
            // Nested quote: peel one `>` level while keeping a space after the outer `>`.
            if prefix[..gt].ends_with('>') {
                (line + gt)..(line + gt + 1)
            } else {
                (line + gt)..content.start
            }
        } else {
            line..content.start
        };
        self.edit(cx, |d, now| {
            d.replace(remove, "", diana_core::EditKind::Delete, now)
        });
        true
    }

    fn clamp_callout_selection(&mut self) {
        let selection = self.doc.selection();
        if !selection.is_empty() && selection.range() == (0..self.doc.text().len()) {
            return;
        }
        let Some((line, content)) = self
            .callout_title_at(selection.head)
            .or_else(|| self.quote_content_at(selection.head))
        else {
            return;
        };
        if (line..=content.end).contains(&selection.anchor)
            && selection.range().start < content.start
        {
            self.doc.set_selection(Selection {
                head: selection.head.max(content.start),
                anchor: selection.anchor.max(content.start),
            });
        }
    }

    fn prepare_callout_input<'a>(
        &self,
        range: &mut Range<usize>,
        text: &'a str,
    ) -> (std::borrow::Cow<'a, str>, usize) {
        if range.start < range.end && *range == (0..self.doc.text().len()) {
            return (text.into(), 0);
        }
        let Some((line, title)) = self
            .callout_title_at(range.start)
            .filter(|(_, title)| range.end <= title.end)
        else {
            return (text.into(), 0);
        };
        range.start = range.start.max(title.start);
        range.end = range.end.max(range.start);
        let mut text = if text.contains(['\r', '\n']) {
            text.replace("\r\n", " ").replace(['\r', '\n'], " ").into()
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let needs_separator = !text.is_empty()
            && range.start == title.start
            && !self.doc.text()[line..title.start].ends_with(char::is_whitespace);
        if needs_separator {
            text.to_mut().insert(0, ' ');
        }
        (text, usize::from(needs_separator))
    }

    fn delete_pair(&self, backward: bool, cx: &App) -> Option<diana_core::typing::DeletePair> {
        let sel = self.doc.selection();
        if !self.live
            || !sel.is_empty()
            || self.marked_range.is_some()
            || cx.try_global::<SmartDelete>().is_some_and(|v| !v.0)
        {
            return None;
        }
        diana_core::typing::delete_pair(self.doc.text(), &self.spans()?, sel.head, backward)
    }

    fn try_delete_pair(&mut self, backward: bool, cx: &mut Context<Self>) -> bool {
        let Some(pair) = self.delete_pair(backward, cx) else {
            return false;
        };
        let edit = pair.edit(self.doc.text(), self.doc.selection().head);
        self.edit(cx, |doc, now| doc.apply_edit(edit, now));
        true
    }

    fn delete_in_callout_title(
        &mut self,
        step: fn(&str, usize) -> usize,
        allow_delete_empty: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = self.doc.selection();
        let Some((line, title)) = self.callout_title_at(selection.head) else {
            return false;
        };
        let mut range = selection.range();
        if range.start < line
            || range.end > title.end
            || (!range.is_empty() && range == (0..self.doc.text().len()))
        {
            return false;
        }
        if allow_delete_empty && range.is_empty() && selection.head == title.start {
            let text = self.doc.text();
            if text[title.clone()].trim().is_empty()
                && let Some(span_end) = self.spans().and_then(|spans| {
                    spans
                        .iter()
                        .find(|s| s.range.start == line && s.callout.is_some())
                        .map(|s| s.range.end)
                })
            {
                let block_end = text[line..span_end].trim_end_matches('\n').len() + line;
                let body = text.get(title.end..block_end).unwrap_or("");
                let body_empty = body
                    .lines()
                    .all(|l| l.trim().trim_start_matches('>').trim().is_empty());
                if body_empty {
                    let pending_delete = self.capture_block_delete_range(line, block_end, true, cx);
                    self.callout_folds.remove(&line);
                    self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
                    self.edit(cx, |d, now| {
                        d.replace(line..block_end, "", diana_core::EditKind::Delete, now);
                        d.set_selection(Selection::caret(line));
                    });
                    self.install_block_delete(pending_delete);
                    return true;
                }
            }
        }
        if range.is_empty() {
            let other = step(self.doc.text(), selection.head).clamp(title.start, title.end);
            range = other.min(selection.head)..other.max(selection.head);
        }
        range.start = range.start.max(title.start);
        if !range.is_empty() {
            self.edit(cx, |d, now| {
                d.replace(range, "", diana_core::EditKind::Delete, now)
            });
        }
        true
    }

    fn enter_callout_body(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.doc.selection();
        let Some((line, title)) = self.callout_title_at(selection.head) else {
            return false;
        };
        if selection.range().start < line || selection.range().end > title.end {
            return false;
        }
        let has_body = self.spans().is_some_and(|spans| {
            spans.iter().any(|span| {
                span.range.start == line && span.callout.is_some() && span.range.end > title.end + 1
            })
        });
        self.unmark();
        if has_body {
            let text = self.doc.text();
            let start = title.end + 1;
            let body = &text[motion::line_range(text, start)];
            let trimmed = body.trim_start_matches([' ', '\t']);
            let content = trimmed
                .strip_prefix('>')
                .map_or(body, |rest| rest.strip_prefix(' ').unwrap_or(rest));
            self.doc
                .set_selection(Selection::caret(start + body.len() - content.len()));
            self.start_callout_fold_anim(line, false);
            self.callout_folds.insert(line, false);
            self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
            self.moved(cx);
        } else {
            self.edit(cx, |d, now| {
                d.replace(
                    title.end..title.end,
                    "\n> ",
                    diana_core::EditKind::Other,
                    now,
                )
            });
        }
        true
    }

    /// Runs an edit on the document.
    pub(crate) fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Document, Instant)) {
        // whatever is done to the text from a picture happens on a new line below it
        self.open_line_below_picture();
        self.ensure_body_line_after_front_matter();
        self.marked_range = None;
        f(&mut self.doc, Instant::now());
        self.changed(cx);
    }

    /// Moves the caret to the next (previous) table cell when it is in a table. Returns whether
    /// it was in a table at all (Tab then does nothing else).
    fn table_tab(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        let head = self.doc.selection().head;
        let Some(layout) = self.layout.as_ref().filter(|l| l.on_table(head)) else {
            return false;
        };
        match layout.table_tab(head, back) {
            Some(to) => {
                self.doc.set_selection(Selection::caret(to));
                self.moved(cx);
            }
            // Tab in the last cell of the last row adds a row
            None if !back => {
                self.table_op(TableOp::AppendRow, cx);
            }
            None => {}
        }
        true
    }

    /// Whether the caret is in a cell of a rendered table.
    pub(crate) fn in_table_cell(&self) -> bool {
        let head = self.doc.selection().head;
        self.layout.as_ref().is_some_and(|l| l.on_table_cell(head))
    }

    /// Applies a structural edit (rows, columns, alignment) to the table the caret is in, as
    /// one undo step. Returns whether there was a table and the edit made sense there.
    pub fn table_op(&mut self, op: TableOp, cx: &mut Context<Self>) -> bool {
        let Some(spans) = self.spans() else {
            return false;
        };
        let Some(edit) = table_edit::apply(self.doc.text(), &spans, self.doc.selection().head, op)
        else {
            return false;
        };
        let pending_delete = (op == TableOp::DeleteTable)
            .then(|| self.capture_block_delete_range(edit.range.start, edit.range.end, false, cx))
            .flatten();
        let prev_version = self.version;
        self.edit(cx, |d, now| d.apply_edit(edit, now));
        if self.version != prev_version {
            self.install_block_delete(pending_delete);
        }
        true
    }

    /// Enter in a table cell: the caret goes to the same column of the next row, and a row is
    /// added when it was the last one. Returns whether the caret was in a table.
    fn table_enter(&mut self, cx: &mut Context<Self>) -> bool {
        let head = self.doc.selection().head;
        if !self.layout.as_ref().is_some_and(|l| l.on_table_cell(head)) {
            return false;
        }
        let Some(spans) = self.spans() else {
            return false;
        };
        match table_edit::cell_below(self.doc.text(), &spans, head) {
            Some(to) => {
                self.doc.set_selection(Selection::caret(to));
                self.moved(cx);
            }
            None => {
                self.table_op(TableOp::InsertRowBelow, cx);
            }
        }
        true
    }

    /// Tab: next cell in a table, indents list lines (or selected lines in Source mode), anywhere
    /// else inserts spaces.
    fn tab(&mut self, cx: &mut Context<Self>) {
        if self.slash_key(SlashKey::Accept, cx) || self.link_suggest_key(SlashKey::Accept, cx) {
            return;
        }
        if self.table_tab(false, cx) {
            cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
            return;
        }
        self.unmark();
        if self.doc.selection().is_empty() {
            let head = self.doc.selection().head;
            let spans = self.spans().unwrap_or_default();
            if let Some(target) = diana_core::typing::tab_out_target(self.doc.text(), &spans, head)
            {
                self.doc.set_selection(Selection::caret(target));
                self.moved(cx);
                cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
                return;
            }
        }
        if self.doc.indent(false, Instant::now())
            || (!self.live
                && !self.doc.selection().is_empty()
                && self.doc.indent_lines(false, Instant::now()))
        {
            self.changed(cx);
        } else {
            self.edit(cx, |d, now| d.insert(TAB, now));
        }
        cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
    }

    /// Shift+Tab: previous cell in a table, outdents list lines (or arbitrary lines in Source
    /// mode), does nothing elsewhere.
    fn outdent(&mut self, cx: &mut Context<Self>) {
        if self.table_tab(true, cx) {
            cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
            return;
        }
        self.unmark();
        if self.doc.indent(true, Instant::now())
            || (!self.live
                && !self.doc.selection().is_empty()
                && self.doc.indent_lines(true, Instant::now()))
        {
            self.changed(cx);
            cx.emit(EditorEvent::TypeSound(TypeSoundKind::Space));
        }
    }

    /// One step left or right. Inside a table the caret jumps over the pipes and spaces
    /// between cells instead of stopping on each of them.
    fn step(&mut self, right: bool, extend: bool, cx: &mut Context<Self>) {
        // from a picture the caret goes to the neighbouring line, not through its hidden Markdown
        if !extend && let Some(line) = self.picture_line() {
            let to = if right {
                (line.end + 1).min(self.doc.text().len())
            } else {
                line.start.saturating_sub(1)
            };
            self.doc.set_selection(Selection::caret(to));
            self.moved(cx);
            return;
        }
        let selection = self.doc.selection();
        if !right
            && (extend || selection.is_empty())
            && let Some((line, content)) = self
                .callout_title_at(selection.head)
                .or_else(|| self.quote_content_at(selection.head))
            && selection.head == content.start
        {
            let to = if line > 0 { line - 1 } else { content.start };
            self.doc.set_selection(Selection {
                anchor: if extend { selection.anchor } else { to },
                head: to,
            });
            self.moved(cx);
            return;
        }
        if right {
            self.doc.move_right(extend);
        } else {
            self.doc.move_left(extend);
        }
        let sel = self.doc.selection();
        if let Some(to) = self
            .layout
            .as_ref()
            .and_then(|l| l.table_snap(sel.head, right))
        {
            self.doc.set_selection(Selection {
                anchor: if extend { sel.anchor } else { to },
                head: to,
            });
        }
        self.clamp_selection_to_visible();
        self.moved(cx);
    }

    /// Runs a caret movement on the document.
    fn motion(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Document)) {
        f(&mut self.doc);
        self.clamp_selection_to_visible();
        self.moved(cx);
    }

    // ---- vertical movement (needs the layout) ------------------------------------------

    fn vertical(&mut self, down: bool, extend: bool, pages: bool, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else {
            return;
        };
        let sel = self.doc.selection();
        let at = layout.position_for_index(sel.head);
        let x = self.goal_x.unwrap_or(at.x);
        let len = self.doc.text().len();
        let target = if pages {
            let page = self
                .scroll
                .as_ref()
                .map_or(px(400.0), |s| s.bounds().size.height);
            let y = if down { at.y + page } else { at.y - page };
            if y < Pixels::ZERO {
                layout.first_visible_offset()
            } else if y >= layout.total_height {
                len
            } else {
                layout.index_for_position(point(x, y))
            }
        } else if down {
            layout.index_below(sel.head, x, len)
        } else {
            layout.index_above(sel.head, x)
        };
        let anchor = if extend { sel.anchor } else { target };
        self.doc.set_selection(Selection {
            anchor,
            head: target,
        });
        self.moved(cx);
        self.goal_x = Some(x);
    }

    fn row_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let Some(layout) = &self.layout else {
            return;
        };
        let sel = self.doc.selection();
        let row = layout.row_range(sel.head);
        let target = if end { row.end } else { row.start };
        let anchor = if extend { sel.anchor } else { target };
        self.doc.set_selection(Selection {
            anchor,
            head: target,
        });
        self.moved(cx);
    }

    // ---- clipboard ---------------------------------------------------------------------

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.doc.selection().range();
        if !range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.doc.text()[range].to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.doc.selection().range();
        if range.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.doc.text()[range.clone()].to_owned(),
        ));
        self.edit(cx, |d, now| {
            d.replace(range, "", diana_core::EditKind::Other, now)
        });
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_inner(true, cx);
    }

    fn paste_plain(&mut self, _: &PastePlain, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_inner(false, cx);
    }

    fn paste_inner(&mut self, smart: bool, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        // text wins: a browser copies the picture next to the words it copied
        if let Some(text) = item.text() {
            let mut range = self.doc.selection().range();
            if smart {
                let spans = self.spans().unwrap_or_default();
                if let Some(edit) =
                    diana_core::typing::smart_paste(self.doc.text(), &spans, range.clone(), &text)
                {
                    self.edit(cx, |d, now| d.apply_edit(edit, now));
                    return;
                }
            }
            let (text, _) = self.prepare_callout_input(&mut range, &text);
            self.edit(cx, |d, now| {
                d.replace(range, &text, diana_core::EditKind::Other, now)
            });
            return;
        }
        let images = clipboard_images(&item);
        if !images.is_empty() {
            self.request_images(images, cx);
        }
    }

    /// The picture or rendered diagram drawn at `at` (editor coordinates), as it would be shown
    fn enlarged_for_line(&self, line: &layout::LineLayout) -> Option<Enlarged> {
        if line.diagram_start.is_some() {
            let slot = line.image.as_ref()?;
            let natural = slot.data.size(0);
            return Some(Enlarged {
                data: slot.data.clone(),
                size: (natural.width.0 as f32, natural.height.0 as f32),
                alt: String::new(),
                surface: true,
            });
        }
        let image = line.display.as_ref()?.block.image.as_ref()?;
        let image::ImageState::Ready { data, size } =
            self.images.borrow().get(&image.source).cloned()?
        else {
            return None;
        };
        Some(Enlarged {
            data,
            size,
            alt: image.alt.clone(),
            surface: false,
        })
    }

    /// The decoded picture or diagram under `at` (editor coordinates), ready to be shown
    /// larger.
    pub(crate) fn picture_at_local(&self, at: Point<Pixels>) -> Option<Enlarged> {
        let layout = self.layout.as_ref()?;
        let line = &layout.lines[layout.image_at(at)?];
        self.enlarged_for_line(line)
    }

    /// All currently laid-out images and diagrams in the open note, in document order, for
    /// next/previous navigation inside the lightbox.
    pub fn enlarged_gallery(&self) -> Vec<Enlarged> {
        let Some(layout) = self.layout.as_ref() else {
            return Vec::new();
        };
        layout
            .lines
            .iter()
            .filter_map(|line| self.enlarged_for_line(line))
            .collect()
    }

    /// A double click at `position` (window coordinates) on a drawn picture: asks the owner to
    /// show it larger. Returns whether there was one.
    fn enlarge_picture_at(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(bounds) = self.last_bounds else {
            return false;
        };
        self.enlarge_picture_at_local(position - bounds.origin, cx)
    }

    /// [`Editor::enlarge_picture_at`] for a point in editor coordinates.
    pub(crate) fn enlarge_picture_at_local(
        &mut self,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picture) = self.picture_at_local(at) else {
            return false;
        };
        self.enlarged = Some(picture);
        cx.emit(EditorEvent::ImageClick);
        true
    }

    // ---- a picture on its own line -----------------------------------------------------
    //
    // Such a line is shown as the picture, never as Markdown, so the caret cannot be seen on it:
    // it stands for "the picture is selected" (drawn with a ring). The keys then act on the
    // picture as a whole, and text typed there starts on a new line below it.

    /// The source range of the picture or rendered diagram/math block the caret is on (Live mode,
    /// no selection).
    fn picture_line(&self) -> Option<Range<usize>> {
        let selection = self.doc.selection();
        if !self.live || !selection.is_empty() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        if let Some(range) = layout.rendered_diagram_range(selection.head) {
            return Some(range);
        }
        let line = &layout.lines[layout.picture_line_index(selection.head)?];
        Some(line.start..line.start + line.len)
    }

    /// Puts the caret at the start of the picture's line when it is on one (a click can land
    /// anywhere in the hidden Markdown).
    fn snap_to_picture(&mut self) {
        if let Some(line) = self.picture_line() {
            self.doc.set_selection(Selection::caret(line.start));
        }
    }

    /// Backspace or Delete on a picture: the whole picture goes, the (empty) line stays.
    fn delete_picture(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(line) = self.picture_line() else {
            return false;
        };
        let pending_delete = self.capture_block_delete_range(line.start, line.end, true, cx);
        self.marked_range = None;
        self.doc.replace(
            line.clone(),
            "",
            diana_core::EditKind::Other,
            Instant::now(),
        );
        self.doc.set_selection(Selection::caret(line.start));
        self.changed(cx);
        self.install_block_delete(pending_delete);
        true
    }

    /// Opens a new line below the picture the caret is on and moves the caret there (so that
    /// what is typed or pasted does not land in the hidden Markdown). Returns whether it did.
    pub(crate) fn open_line_below_picture(&mut self) -> bool {
        let Some(line) = self.picture_line() else {
            return false;
        };
        self.marked_range = None;
        self.doc.replace(
            line.end..line.end,
            "\n",
            diana_core::EditKind::Other,
            Instant::now(),
        );
        self.doc.set_selection(Selection::caret(line.end + 1));
        true
    }

    /// A point (window coordinates) inside the first cell of the first table body row, for
    /// tests of whoever hosts the editor.
    #[cfg(test)]
    pub(crate) fn table_cell_position_for_test(&self) -> Option<Point<Pixels>> {
        let layout = self.layout.as_ref()?;
        let origin = self.last_bounds?.origin;
        layout.lines.iter().find_map(|line| {
            let table = line.table.as_ref()?;
            (!line.cells.is_empty() && !table.header).then(|| {
                origin + point(table.columns[0] + px(1.0), line.y + line.pad_top + px(1.0))
            })
        })
    }

    /// The middle of the first picture that is drawn, in editor coordinates (for tests of
    /// whoever hosts the editor).
    #[cfg(test)]
    pub(crate) fn picture_middle_for_test(&self) -> Option<Point<Pixels>> {
        let layout = self.layout.as_ref()?;
        layout.lines.iter().find_map(|line| {
            let slot = line.image.as_ref()?;
            Some(point(
                line.x + px(image::INSET) + slot.width * 0.5,
                line.y + line.pad_top + slot.height * 0.5,
            ))
        })
    }

    /// The picture that was just clicked (see [`EditorEvent::ImageClick`]).
    pub fn take_enlarged(&mut self) -> Option<Enlarged> {
        self.enlarged.take()
    }

    /// Tells the owner that `images` came in (see [`EditorEvent::Images`]).
    pub(crate) fn request_images(
        &mut self,
        images: Vec<diana_core::attachment::ImageSource>,
        cx: &mut Context<Self>,
    ) {
        self.incoming_images = images;
        cx.emit(EditorEvent::Images);
    }

    /// The images that were just pasted or dropped (see [`EditorEvent::Images`]).
    pub fn take_images(&mut self) -> Vec<diana_core::attachment::ImageSource> {
        std::mem::take(&mut self.incoming_images)
    }

    /// Files were dropped on the note (the owner receives the drop over the whole note area,
    /// see `Workspace::on_files_dropped`): the caret goes where they were let go, and the owner
    /// is asked to store them. Directories are left alone.
    pub(crate) fn drop_files(
        &mut self,
        files: &ExternalPaths,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let sources: Vec<_> = files
            .paths()
            .iter()
            .filter(|p| !p.is_dir())
            .map(|p| diana_core::attachment::ImageSource::File(p.clone()))
            .collect();
        if sources.is_empty() {
            return;
        }
        let index = self.index_for_mouse(window.mouse_position());
        self.doc.set_selection(Selection::caret(index));
        self.moved(cx);
        self.request_images(sources, cx);
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.anim.borrow_mut().block_spawn = None;
        if let Some(range) = self.doc.undo_range() {
            self.changed(cx);
            self.anim.borrow_mut().edit_flash = Some(scroll::EditFlash::new(range, Instant::now()));
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.anim.borrow_mut().block_spawn = None;
        if let Some(range) = self.doc.redo_range() {
            self.changed(cx);
            self.anim.borrow_mut().edit_flash = Some(scroll::EditFlash::new(range, Instant::now()));
        }
    }

    // ---- mouse -------------------------------------------------------------------------

    fn index_for_mouse(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(layout)) = (self.last_bounds.as_ref(), self.layout.as_ref()) else {
            return 0;
        };
        layout.index_for_position(position - bounds.origin)
    }

    /// A right click in a table cell opens the table menu; on a callout header opens the callout
    /// style menu; elsewhere in Live mode opens the slash command menu at the pointer.
    pub(crate) fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(bounds), Some(layout)) = (self.last_bounds, self.layout.as_ref()) {
            let local = event.position - bounds.origin;
            if let Some(cbox) = layout.card_box_at(local) {
                let start = cbox.start;
                if let Some(index) = self
                    .blocks()
                    .and_then(|blocks| blocks.iter().position(|block| block.range.start == start))
                {
                    window.focus(&self.focus, cx);
                    self.unmark();
                    self.doc.set_selection(Selection::caret(start));
                    self.moved(cx);
                    self.block_menu_at = Some((index, event.position));
                    cx.emit(EditorEvent::BlockMenu);
                    return;
                }
            }
            if let Some(callout) = layout
                .callout_box_at(local, bounds.size.width)
                .filter(|b| local.y >= b.top && local.y <= b.header_bottom)
                && let Some(index) = self.blocks().and_then(|blocks| {
                    blocks
                        .iter()
                        .position(|block| block.range.start == callout.start)
                })
            {
                self.block_menu_at = Some((index, event.position));
                cx.emit(EditorEvent::BlockMenu);
                return;
            }
        }
        let index = self.index_for_mouse(event.position);
        if self.layout.as_ref().is_some_and(|l| l.on_table_cell(index)) {
            window.focus(&self.focus, cx);
            self.unmark();
            // a selection that holds the click stays, as in any menu
            if !self.doc.selection().range().contains(&index) || self.doc.selection().is_empty() {
                self.doc.set_selection(Selection::caret(index));
            }
            self.moved(cx);
            self.table_menu_at = Some(event.position);
            cx.emit(EditorEvent::TableMenu);
            return;
        }
        if !self.live {
            return;
        }
        window.focus(&self.focus, cx);
        self.unmark();
        if self.doc.selection().is_empty() || !self.doc.selection().range().contains(&index) {
            self.doc.set_selection(Selection::caret(index));
        }
        self.moved(cx);
        if let Some(trigger) = self
            .spans()
            .and_then(|spans| slash::trigger_at(self.doc.text(), index, &spans))
            .filter(self.slash_has_matches)
        {
            self.slash_dismissed = None;
            self.slash = Some(trigger);
            self.slash_at_mouse = Some(event.position);
            cx.emit(EditorEvent::Slash);
            self.sync_selection_menu(cx);
            cx.notify();
        }
    }

    /// Where the table menu was asked for (see [`EditorEvent::TableMenu`]).
    pub fn take_table_menu(&mut self) -> Option<Point<Pixels>> {
        self.table_menu_at.take()
    }

    /// The callout header offset whose icon was clicked (see [`EditorEvent::CalloutIcon`]).
    pub fn take_callout_icon(&mut self) -> Option<usize> {
        self.callout_icon_at.take()
    }

    pub fn callout_for_block(
        &self,
        index: usize,
    ) -> Option<(usize, diana_core::callout::CalloutHeader)> {
        let blocks = self.blocks()?;
        let block = blocks
            .get(index)
            .filter(|block| block.kind == BlockKind::Quote)?;
        let start = block.range.start;
        Some((start, self.callout_header_at(start)?))
    }

    /// Parsed callout header at `line_start`, if that line is a callout header.
    pub fn callout_header_at(
        &self,
        line_start: usize,
    ) -> Option<diana_core::callout::CalloutHeader> {
        let text = self.doc.text();
        if line_start > text.len() || !text.is_char_boundary(line_start) {
            return None;
        }
        let range = motion::line_range(text, line_start);
        diana_core::callout::parse_header_line(&text[range])
    }

    /// Rewrites a callout's header line (`color=`, `icon=`, type, fold) as one undo step.
    pub fn update_callout(
        &mut self,
        line_start: usize,
        update: diana_core::callout::CalloutUpdate,
        cx: &mut Context<Self>,
    ) -> bool {
        let new_fold = update.fold;
        let Some(edit) = diana_core::callout::update_header(self.doc.text(), line_start, update)
        else {
            return false;
        };
        let mut edit = edit;
        let old = &self.doc.text()[edit.range.clone()];
        if old == edit.replacement {
            return false;
        }
        let old_title = diana_core::callout::title_range(old).unwrap_or(0..0);
        let new_title = diana_core::callout::title_range(&edit.replacement).unwrap_or(0..0);
        let map = |at: usize| {
            if at < edit.range.start {
                at
            } else if at > edit.range.end {
                edit.range.start + edit.replacement.len() + (at - edit.range.end)
            } else {
                let old_index = (at - edit.range.start).saturating_sub(old_title.start);
                let new_text = &edit.replacement[new_title.clone()];
                let mut index = old_index.min(new_text.len());
                while !new_text.is_char_boundary(index) {
                    index -= 1;
                }
                edit.range.start + new_title.start + index
            }
        };
        let selection = self.doc.selection();
        edit.selection = Selection {
            anchor: map(selection.anchor),
            head: map(selection.head),
        };
        self.doc.apply_edit(edit, Instant::now());
        self.unmark();
        if new_fold.is_some() && self.callout_folds.remove(&line_start).is_some() {
            self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
        }
        self.changed_with(Some(line_start), cx);
        true
    }

    fn start_callout_fold_anim(&self, line_start: usize, folding: bool) {
        if !self.live {
            return;
        }
        let Some(prev_layout) = self.layout.clone() else {
            return;
        };
        let Some(prev_card) = prev_layout
            .callout_boxes
            .iter()
            .find(|c| c.start == line_start)
        else {
            return;
        };
        if prev_card.folded == folding || prev_card.last <= prev_card.first {
            return;
        }
        let mut anim = self.anim.borrow_mut();
        let (from_bottom, prev_total) =
            match anim.callout_fold.as_ref().filter(|a| a.start == line_start) {
                Some(active) => {
                    let e = block_anim::ease_out_cubic(active.progress.clamp(0.0, 1.0));
                    let cur_b = active.from_bottom + (prev_card.bottom - active.from_bottom) * e;
                    let cur_t = active.prev_total_height
                        + (prev_layout.total_height - active.prev_total_height) * e;
                    (cur_b, cur_t)
                }
                None => (prev_card.bottom, prev_layout.total_height),
            };
        anim.callout_fold = Some(block_anim::CalloutFoldAnim::new(
            line_start,
            folding,
            prev_layout,
            from_bottom,
            prev_total,
        ));
    }

    fn toggle_callout_fold(&mut self, line_start: usize, cx: &mut Context<Self>) {
        let Some((layout, card)) = self.layout.as_ref().and_then(|layout| {
            layout
                .callout_boxes
                .iter()
                .find(|card| card.start == line_start)
                .map(|card| (layout, card))
        }) else {
            return;
        };
        let folded = !card.folded;
        let header_end = layout.lines[card.first].start + layout.lines[card.first].len;
        let last = &layout.lines[card.last];
        let selection = self.doc.selection().range();
        let selection_inside =
            selection.end > header_end && selection.start <= last.start + last.len;
        self.start_callout_fold_anim(line_start, folded);
        self.callout_folds.insert(line_start, folded);
        self.callout_fold_rev = self.callout_fold_rev.wrapping_add(1);
        if folded && selection_inside {
            self.doc.set_selection(Selection::caret(header_end));
            self.moved(cx);
        } else {
            cx.notify();
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ctrl_tap.cancel(event.modifiers.control);
        if let Some(action) = BlockButton::hit(&self.block_controls, event.position) {
            self.pressed_control = Some(action);
            self.last_diagram_click = None;
            cx.notify();
            return;
        }
        window.focus(&self.focus, cx);
        if let Some(source) = self.handle_under_pointer(event.position)
            && let Some(bounds) = self.last_bounds
            && let Some(geometry) = self
                .layout
                .as_ref()
                .and_then(|layout| layout.drag_geometry(source, bounds.size.width))
        {
            let grab = event.position - bounds.origin - geometry.bounds.origin;
            self.block_drag = Some(BlockDrag {
                source,
                slot: 0,
                target: None,
                start: event.position,
                grab,
                active: false,
            });
            let focus = self.focus.clone();
            self.block_drag_focus = Some(cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.cancel_block_drag(cx);
            }));
            return;
        }
        self.unmark();
        if self.press_card(event.position, event.modifiers.secondary(cx), cx) {
            return;
        }
        // a double click on a picture or diagram shows it larger
        if event.click_count == 2 && !event.modifiers.shift {
            if self.enlarge_picture_at(event.position, cx) {
                self.last_diagram_click = None;
                return;
            }
            if let Some((at_time, enlarged, prev_selection)) = self.last_diagram_click.take()
                && at_time.elapsed() <= Duration::from_millis(500)
            {
                self.doc.set_selection(prev_selection);
                self.enlarged = Some(enlarged);
                self.moved(cx);
                cx.emit(EditorEvent::ImageClick);
                return;
            }
        }
        self.last_diagram_click = if event.click_count == 1 && !event.modifiers.shift {
            self.last_bounds.and_then(|bounds| {
                let local = event.position - bounds.origin;
                let enlarged = self.picture_at_local(local).filter(|e| e.surface)?;
                Some((Instant::now(), enlarged, self.doc.selection()))
            })
        } else {
            None
        };
        let index = self.index_for_mouse(event.position);
        let press = self.press(
            index,
            event.click_count,
            event.modifiers.shift,
            event.modifiers.secondary(cx),
            cx,
        );
        match press {
            Press::Placed => {
                // a click on a picture selects it: the caret stands at its line's start
                self.snap_to_picture();
                self.drag = Some(Drag {
                    origin: self.doc.selection(),
                    click_count: event.click_count,
                });
                self.last_mouse = event.position;
                self.start_autoscroll(cx);
            }
            Press::Toggled => {}
            Press::Link(url) => cx.open_url(&url),
            Press::NoteLink(address) => self.request_note_link(address, cx),
            Press::Tag(name) => self.request_tag(name, cx),
        }
    }

    /// Tells the owner that the note link `address` was clicked (see [`EditorEvent::NoteLink`]).
    pub(crate) fn request_note_link(&mut self, address: String, cx: &mut Context<Self>) {
        self.note_link = Some(address);
        cx.emit(EditorEvent::NoteLink);
    }

    /// The address of the note link that was just clicked (see [`EditorEvent::NoteLink`]).
    pub fn take_note_link(&mut self) -> Option<String> {
        self.note_link.take()
    }

    /// Tells the owner that the tag `name` (no `#`) was clicked (see [`EditorEvent::TagClick`]).
    pub(crate) fn request_tag(&mut self, name: String, cx: &mut Context<Self>) {
        self.tag_click = Some(name);
        cx.emit(EditorEvent::TagClick);
    }

    /// The name of the tag that was just clicked (see [`EditorEvent::TagClick`]).
    pub fn take_tag(&mut self) -> Option<String> {
        self.tag_click.take()
    }

    /// A mouse press at source offset `index`. In Live mode a plain click on a task checkbox
    /// toggles it (the selection stays where it was) and a Ctrl/Cmd click on a web link asks
    /// the caller to open it; anything else places the selection.
    pub(crate) fn press(
        &mut self,
        index: usize,
        click_count: usize,
        shift: bool,
        link_click: bool,
        cx: &mut Context<Self>,
    ) -> Press {
        if self.live
            && click_count <= 1
            && !shift
            && let Some(spans) = self.spans()
            && let Some(span) = hit_span(&spans, index)
        {
            match span.kind {
                markdown::SpanKind::Task { checked } => {
                    let line = self.doc.text()[..span.range.start]
                        .bytes()
                        .filter(|&b| b == b'\n')
                        .count();
                    let (range, replacement) =
                        diana_core::toggle_task(self.doc.text(), span.range.clone());
                    let before = self.doc.selection();
                    self.edit(cx, |d, now| {
                        d.replace(range, replacement, diana_core::EditKind::Other, now)
                    });
                    self.doc.set_selection(before);
                    // the caret did not move: do not scroll back to it
                    self.reveal_caret = false;
                    self.anim.borrow_mut().trigger_checkbox(line, !checked);
                    return Press::Toggled;
                }
                markdown::SpanKind::Tag if link_click => {
                    let name = self.doc.text()[span.range.start + 1..span.range.end].to_owned();
                    return Press::Tag(name);
                }
                markdown::SpanKind::Link if link_click => {
                    if let Some(url) = link_destination(self.doc.text(), span) {
                        if url.starts_with("http://") || url.starts_with("https://") {
                            return Press::Link(url);
                        }
                        // other schemes (mailto:, ...) are not opened; the rest is a file
                        if !diana_core::link::has_scheme(&url) && !url.trim().is_empty() {
                            return Press::NoteLink(url);
                        }
                    }
                }
                _ => {}
            }
        }
        let extend = shift.then_some(self.doc.selection());
        let selection = click_selection(self.doc.text(), index, click_count, extend);
        self.doc.set_selection(selection);
        self.moved(cx);
        Press::Placed
    }

    /// Applies a toolbar format to the selection (one undo step).
    pub fn apply_format(&mut self, format: diana_core::Format, cx: &mut Context<Self>) {
        self.edit(cx, |d, now| d.apply_format(format, now));
    }

    /// Formats CJK ↔ ASCII letter/digit spacing in the selection (or the whole note when the
    /// selection is empty) as one undo step. Returns the number of spaces inserted.
    pub fn format_spacing(&mut self, cx: &mut Context<Self>) -> usize {
        let spans = self
            .spans()
            .unwrap_or_else(|| Rc::new(markdown::parse(self.doc.text())));
        let Some(res) =
            diana_core::spacing::format_spacing(self.doc.text(), &spans, self.doc.selection())
        else {
            return 0;
        };
        let insertions = res.insertions;
        self.edit(cx, |d, now| {
            d.replace(
                res.edit.range,
                &res.edit.replacement,
                diana_core::EditKind::Other,
                now,
            );
            d.set_selection(res.edit.selection);
        });
        insertions
    }

    /// Selects `range` (clamped to the text, moved to character boundaries) and scrolls it into
    /// view; the way to show a search result.
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let text = self.doc.text();
        let floor = |mut at: usize| {
            at = at.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let (start, end) = (floor(range.start), floor(range.end));
        self.doc.set_selection(Selection {
            anchor: start,
            head: end,
        });
        self.moved(cx);
    }

    /// Sets the in-note search matches to highlight and which one is active.
    pub fn set_search_matches(
        &mut self,
        matches: Vec<Range<usize>>,
        active: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.search_matches = matches;
        self.active_match = active;
        cx.notify();
    }

    /// Clears all in-note search match highlights.
    pub fn clear_search_matches(&mut self, cx: &mut Context<Self>) {
        if !self.search_matches.is_empty() || self.active_match.is_some() {
            self.search_matches.clear();
            self.active_match = None;
            cx.notify();
        }
    }

    /// The currently selected text, or `None` when the selection is empty.
    pub fn selected_text(&self) -> Option<&str> {
        let sel = self.doc.selection();
        if sel.is_empty() {
            return None;
        }
        self.doc.text().get(sel.range())
    }

    /// Inserts `text` over the selection as its own undo step (an emoji from the picker, say).
    /// Does nothing and returns `false` while an input-method composition is open, so the
    /// composition is never torn apart.
    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if self.marked_range.is_some() || text.is_empty() {
            return false;
        }
        let mut range = self.doc.selection().range();
        let (text, _) = self.prepare_callout_input(&mut range, text);
        self.edit(cx, |d, now| {
            d.replace(range, &text, diana_core::EditKind::Other, now)
        });
        true
    }

    /// Inserts stored attachment Markdown lines (`![alt](...)` or `[name](...)`) as one undo step
    /// and triggers a block creation animation when standalone image line(s) are inserted.
    pub fn insert_attachments(&mut self, lines: &[String], cx: &mut Context<Self>) -> bool {
        if self.marked_range.is_some() || lines.is_empty() {
            return false;
        }
        let joined = lines.join("\n");
        if joined.is_empty() {
            return false;
        }
        let prev_total = self.layout.as_ref().map(|l| l.total_height);
        let caret_before = self.doc.selection().range().start;
        let old_line_h = self
            .layout
            .as_ref()
            .and_then(|l| l.line_for_index(caret_before).map(|i| l.lines[i].height))
            .unwrap_or(px(28.0));
        if !self.insert_text(&joined, cx) {
            return false;
        }
        if self.live && lines.iter().any(|l| l.trim_start().starts_with("![")) {
            let doc_text = self.doc.text();
            let caret_after = self.doc.selection().head;
            let start_approx = caret_after.saturating_sub(joined.len());
            let mut safe = start_approx.min(doc_text.len());
            while !doc_text.is_char_boundary(safe) {
                safe -= 1;
            }
            let line_range = motion::line_range(doc_text, safe);
            if doc_text[line_range.clone()].trim().starts_with("![") {
                let style = cx
                    .try_global::<BlockAnim>()
                    .map_or_else(BlockAnimStyle::default, |b| b.0);
                self.anim.borrow_mut().block_spawn = block_anim::BlockSpawn::new(
                    line_range.start,
                    block_anim::SpawnKind::Image {
                        line_count: lines.len(),
                        decoded_seen: false,
                    },
                    prev_total,
                    old_line_h,
                    style,
                );
            }
        }
        true
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.release_block_control(event, cx) {
            return;
        }
        self.finish_block_drag(event.position, cx);
        self.drag = None;
        self.sync_selection_menu(cx);
        cx.notify();
    }

    /// Cancels a handle gesture when its editor loses focus or its document changes.
    pub fn cancel_block_drag(&mut self, cx: &mut Context<Self>) -> bool {
        self.block_drag_focus = None;
        let drag = self.block_drag.take();
        *self.drag_card.borrow_mut() = None;
        Rc::make_mut(&mut self.drag_motion).clear();
        if let Some(drag) = drag {
            let mut anim = self.anim.borrow_mut();
            anim.callout_drag_expand = None;
            if drag.active
                && let Handle::Block(from) = drag.source
                && let Some(layout) = self.layout.as_ref()
                && let Some(block) = layout.block_boxes.get(from)
            {
                let release_origin = element::block_drag_card_origin(self.last_mouse, drag.grab);
                let start_byte = layout.lines[block.first].start;
                anim.block_drop = Some(block_anim::BlockDropAnim::new(
                    release_origin,
                    start_byte,
                    Vec::new(),
                    false,
                ));
            }
            drop(anim);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn finish_block_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.update_block_slot(position, cx);
        Rc::make_mut(&mut self.drag_motion).clear();
        let Some(drag) = self.block_drag.take() else {
            return;
        };
        *self.drag_card.borrow_mut() = None;
        self.block_drag_focus = None;
        self.anim.borrow_mut().callout_drag_expand = None;
        if drag.active {
            if self
                .scroll
                .as_ref()
                .is_none_or(|scroll| scroll.bounds().contains(&position))
            {
                match drag.source {
                    Handle::Block(from) => {
                        if let Some(target) = drag.target {
                            let release_origin =
                                element::block_drag_card_origin(position, drag.grab);
                            let old_neighbors = self.capture_drop_neighbors(from);
                            let prev_version = self.version;
                            self.move_block_to(from, target, cx);
                            if self.version != prev_version {
                                let moved_start = self.doc.selection().head;
                                let mut anim = self.anim.borrow_mut();
                                anim.block_spawn = None;
                                anim.block_delete = None;
                                anim.block_drop = Some(block_anim::BlockDropAnim::new(
                                    release_origin,
                                    moved_start,
                                    old_neighbors,
                                    true,
                                ));
                            } else if let Some(layout) = self.layout.as_ref()
                                && let Some(block) = layout.block_boxes.get(from)
                            {
                                // No-op drop: spring the card smoothly back home.
                                let start_byte = layout.lines[block.first].start;
                                self.anim.borrow_mut().block_drop =
                                    Some(block_anim::BlockDropAnim::new(
                                        release_origin,
                                        start_byte,
                                        Vec::new(),
                                        false,
                                    ));
                            }
                        }
                    }
                    Handle::Table(start, handle) => {
                        let op = match handle {
                            TableHandle::Row(from) => TableOp::MoveRow {
                                from,
                                to: drag.slot,
                            },
                            TableHandle::Column(from) => TableOp::MoveColumn {
                                from,
                                to: drag.slot,
                            },
                        };
                        self.edit_block(cx, |text, spans| {
                            table_edit::apply_at(text, spans, start, op)
                        });
                    }
                }
            } else if let Handle::Block(from) = drag.source
                && let Some(layout) = self.layout.as_ref()
                && let Some(block) = layout.block_boxes.get(from)
            {
                let release_origin = element::block_drag_card_origin(position, drag.grab);
                let start_byte = layout.lines[block.first].start;
                self.anim.borrow_mut().block_drop = Some(block_anim::BlockDropAnim::new(
                    release_origin,
                    start_byte,
                    Vec::new(),
                    false,
                ));
            }
        } else if self.handle_under_pointer(position) == Some(drag.source) {
            match drag.source {
                Handle::Block(index) => {
                    self.block_menu_at = Some((index, position));
                    cx.emit(EditorEvent::BlockMenu);
                }
                Handle::Table(start, handle) => {
                    self.table_handle_menu_at = Some((start, handle, position));
                    cx.emit(EditorEvent::TableHandleMenu);
                }
            }
        }
        cx.notify();
    }

    fn capture_drop_neighbors(&self, from: usize) -> Vec<(u64, Pixels)> {
        let Some(layout) = self.layout.as_ref() else {
            return Vec::new();
        };
        let Some((m_first, m_last, _, _)) = layout.block_visual_span(from) else {
            return Vec::new();
        };
        let text = self.doc.text();
        layout
            .block_boxes
            .iter()
            .filter(|b| !(b.first >= m_first && b.last <= m_last))
            .map(|b| {
                let start = layout.lines[b.first].start;
                let last = &layout.lines[b.last];
                let end = (last.start + last.len).min(text.len());
                (block_anim::block_text_hash(&text[start..end]), b.top)
            })
            .collect()
    }

    fn update_block_slot(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(mut drag), Some(layout), Some(bounds)) =
            (self.block_drag, self.layout.as_ref(), self.last_bounds)
        else {
            return;
        };
        let movement = position - drag.start;
        drag.active |= movement.x.abs().max(movement.y.abs()) > px(4.0);
        if drag.active {
            let scroll_delta = self
                .scroll
                .as_ref()
                .map_or(Pixels::ZERO, |s| s.offset().y - self.last_scroll_y);
            let local = position - bounds.origin - point(Pixels::ZERO, scroll_delta);
            match drag.source {
                Handle::Block(from) => {
                    let protect_front = self.blocks().is_some_and(|blocks| {
                        blocks
                            .first()
                            .is_some_and(|block| block.kind == BlockKind::FrontMatter)
                    });
                    drag.target = layout.hit_drop_target(local.y, from, protect_front);
                }
                Handle::Table(start, handle) => {
                    let Some(table) = layout.table_starting_at(start) else {
                        self.cancel_block_drag(cx);
                        return;
                    };
                    drag.slot = table.drop_slot(handle, local);
                    if let Some(geometry) = layout.drag_geometry(drag.source, bounds.size.width) {
                        Rc::make_mut(&mut self.drag_motion).retarget(
                            geometry.count,
                            geometry.from,
                            geometry.group_len,
                            drag.slot,
                            geometry.extent,
                            Instant::now(),
                        );
                    }
                }
            }
        }
        self.block_drag = Some(drag);
    }

    fn block_scroll_target(&self) -> Option<Point<Pixels>> {
        let scroll = self.scroll.as_ref()?;
        self.block_drag.filter(|drag| {
            drag.active && !matches!(drag.source, Handle::Table(_, TableHandle::Column(_)))
        })?;
        let view = scroll.bounds();
        let y = self.last_mouse.y;
        let edge = px(24.0);
        let speed = if y < view.top() + edge {
            (view.top() + edge - y).min(edge) * 0.5
        } else if y > view.bottom() - edge {
            -(y - view.bottom() + edge).min(edge) * 0.5
        } else {
            return None;
        };
        let mut offset = scroll.offset();
        offset.y = (offset.y + speed)
            .min(Pixels::ZERO)
            .max(-scroll.max_offset().y);
        (offset != scroll.offset()).then_some(offset)
    }

    fn animate_block_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.block_drag_frame_pending
            || (!self.drag_motion.moving(Instant::now()) && self.block_scroll_target().is_none())
        {
            return;
        }
        self.block_drag_frame_pending = true;
        let editor = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            editor
                .update(cx, |this, cx| {
                    this.block_drag_frame_pending = false;
                    if this.block_drag.is_none() {
                        return;
                    }
                    if !this.focus.is_focused(window) || !window.is_window_active() {
                        this.cancel_block_drag(cx);
                        return;
                    }
                    if let (Some(scroll), Some(offset)) = (&this.scroll, this.block_scroll_target())
                    {
                        scroll.set_offset(offset);
                    }
                    this.update_block_slot(this.last_mouse, cx);
                    cx.notify();
                    this.animate_block_drag(window, cx);
                })
                .ok();
        });
    }

    fn release_block_control(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) -> bool {
        let Some(action) = self.pressed_control.take() else {
            return false;
        };
        cx.notify();
        if BlockButton::hit(&self.block_controls, event.position) != Some(action) {
            return true;
        }
        match action {
            BlockAction::Copy(_) => {
                if let Some(bounds) = self.last_bounds {
                    self.copy_code_at(event.position - bounds.origin, bounds.size.width, cx);
                }
            }
            BlockAction::Diagram(start, mode) => self.set_diagram_view(start, mode, cx),
            BlockAction::CalloutIcon(start) => {
                self.callout_icon_at = Some(start);
                cx.emit(EditorEvent::CalloutIcon);
            }
            BlockAction::CalloutFold(start) => self.toggle_callout_fold(start, cx),
            BlockAction::Card(start, card_action) => match card_action {
                CardAction::Edit => self.edit_card_source(start, cx),
                CardAction::Refresh => self.refresh_card(start, cx),
                CardAction::Copy => self.copy_card_url(start, cx),
            },
        }
        true
    }

    /// Sets the display mode (`Source` / `Both` / `Rendered`) for the diagram or math block at
    /// `start`.
    pub(crate) fn set_diagram_view(
        &mut self,
        start: usize,
        mode: DiagramView,
        cx: &mut Context<Self>,
    ) {
        let prev = self
            .diagram_views
            .get(&start)
            .copied()
            .unwrap_or(DiagramView::Rendered);
        if prev == mode {
            return;
        }
        if mode == DiagramView::Rendered {
            self.diagram_views.remove(&start);
        } else {
            self.diagram_views.insert(start, mode);
        }
        self.diagram_view_rev = self.diagram_view_rev.wrapping_add(1);
        cx.notify();
    }

    pub(crate) fn copy_code_at(
        &mut self,
        at: Point<Pixels>,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(layout) = self.layout.as_ref() else {
            return false;
        };
        let Some(code_box) = layout
            .code_boxes
            .iter()
            .find(|box_| layout.copy_button_bounds(box_, width).contains(&at))
        else {
            return false;
        };
        let Some(code) = layout.code_text(self.doc.text(), code_box) else {
            return false;
        };
        let first = code_box.first;
        cx.write_to_clipboard(ClipboardItem::new_string(code));
        let stamp = Instant::now();
        self.copied_code = Some((first, stamp));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_TICK).await;
            this.update(cx, |editor, cx| {
                // a later copy has its own timer
                if editor.copied_code.is_some_and(|(_, at)| at == stamp) {
                    editor.copied_code = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
        true
    }

    fn copy_card_url(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(card.data.url));
        let stamp = Instant::now();
        self.copied_card = Some((start, stamp));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_TICK).await;
            this.update(cx, |editor, cx| {
                if editor.copied_card.is_some_and(|(_, at)| at == stamp) {
                    editor.copied_card = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn update_hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let hovered_control = BlockButton::hit(&self.block_controls, position);
        let hovered_control_blocks = match (self.last_bounds, self.layout.as_ref()) {
            (Some(bounds), Some(layout))
                if self
                    .block_control_clip
                    .is_some_and(|clip| clip.contains(&position)) =>
            {
                HoveredBlocks::at(layout, bounds, position)
            }
            _ => HoveredBlocks::default(),
        };
        let table = self.table_under_pointer(position);
        let block = self.block_under_pointer(position);
        if hovered_control != self.hovered_control
            || hovered_control_blocks != self.hovered_control_blocks
            || table != self.hovered_table
            || block != self.hovered_block
        {
            self.hovered_control = hovered_control;
            self.hovered_control_blocks = hovered_control_blocks;
            self.hovered_table = table;
            self.hovered_block = block;
            cx.notify();
        }
        let hovered_card = match (self.last_bounds, self.layout.as_ref()) {
            (Some(bounds), Some(layout)) => layout
                .card_box_at(position - bounds.origin)
                .map(|b| b.start),
            _ => None,
        };
        if hovered_card != self.hovered_card {
            self.hovered_card = hovered_card;
            cx.notify();
        }
    }

    pub(crate) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_drag.is_some() {
            if event.pressed_button != Some(MouseButton::Left) {
                self.cancel_block_drag(cx);
            } else {
                self.last_mouse = event.position;
                self.update_block_slot(event.position, cx);
                self.animate_block_drag(window, cx);
                cx.notify();
            }
            return;
        }
        if self.pressed_control.is_some() && event.pressed_button != Some(MouseButton::Left) {
            self.pressed_control = None;
            cx.notify();
        }
        let Some(drag) = self.drag else {
            self.update_hover(event.position, cx);
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            self.sync_selection_menu(cx);
            return;
        }
        self.last_mouse = event.position;
        self.extend_drag(drag, cx);
    }

    fn extend_drag(&mut self, drag: Drag, cx: &mut Context<Self>) {
        let index = self.index_for_mouse(self.last_mouse);
        let selection = drag_selection(self.doc.text(), drag.origin, drag.click_count, index);
        if selection != self.doc.selection() {
            self.doc.set_selection(selection);
            self.moved(cx);
            self.reveal_caret = false;
        }
    }

    /// While a drag is held past the top or bottom of the visible area, keep scrolling (the
    /// mouse stops sending events when it rests, so a timer drives it).
    fn start_autoscroll(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_going = this
                    .update(cx, |editor, cx| {
                        let Some(drag) = editor.drag else {
                            return false;
                        };
                        if let Some(scroll) = &editor.scroll {
                            let view = scroll.bounds();
                            let y = editor.last_mouse.y;
                            let beyond = if y < view.top() {
                                y - view.top()
                            } else if y > view.bottom() {
                                y - view.bottom()
                            } else {
                                Pixels::ZERO
                            };
                            if beyond != Pixels::ZERO {
                                let mut offset = scroll.offset();
                                let max = scroll.max_offset().y;
                                offset.y = (offset.y - beyond * 0.25).min(Pixels::ZERO).max(-max);
                                scroll.set_offset(offset);
                                editor.extend_drag(drag, cx);
                                cx.notify();
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }
}

/// A table row (header is zero) or column (leftmost is zero).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableHandle {
    Row(usize),
    Column(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Handle {
    Block(usize),
    Table(usize, TableHandle),
}

#[derive(Clone, Copy)]
struct BlockDrag {
    source: Handle,
    slot: usize,
    target: Option<block_edit::DropTarget>,
    start: Point<Pixels>,
    grab: Point<Pixels>,
    active: bool,
}

impl Editor {
    /// Configures the vault root and DB used by link card caching.
    pub fn set_card_vault(
        &mut self,
        vault_root: Option<std::path::PathBuf>,
        db: Option<diana_core::VaultDb>,
        cx: &mut Context<Self>,
    ) {
        self.cards.borrow_mut().set_vault(vault_root, db);
        self.queue_card_metadata(cx);
        cx.notify();
    }

    /// Enables or disables background network fetching for link cards.
    pub fn set_card_fetch_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.cards.borrow_mut().set_allow_network(enabled);
        if enabled {
            self.queue_card_metadata(cx);
        }
        cx.notify();
    }

    /// Clears all cached link card images and metadata rows for the current vault.
    pub fn clear_card_cache(&mut self, cx: &mut Context<Self>) {
        let (root, db) = {
            let store = self.cards.borrow();
            (store.vault_root.clone(), store.db.clone())
        };
        if let Some(root) = root {
            crate::link_card::clear_cache(&root, db.as_ref());
        }
        self.cards.borrow_mut().reset_cache();
        cx.notify();
    }

    /// Where and for which card block a right-click context menu was requested.
    /// Parsed link card for top-level block `index`, if it is a ` ```card ` block.
    pub fn card_for_block(&self, index: usize) -> Option<diana_core::card::CardBlock> {
        let blocks = self.blocks()?;
        let block = blocks.get(index)?;
        self.card_at_offset(block.range.start)
    }

    /// Finds the ` ```card ` block starting at `start` in the current note.
    pub fn card_at_offset(&self, start: usize) -> Option<diana_core::card::CardBlock> {
        let (spans, blocks) = (self.spans()?, self.blocks()?);
        let text = self.doc.text();
        spans.iter().find_map(|s| {
            let c = diana_core::card::extract(text, s, &blocks)?;
            (c.range.start == start).then_some(c)
        })
    }

    /// Expands the ` ```card ` block at `start` into editable source and places the caret inside.
    pub fn edit_card_source(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        if self.card_editing.insert(start) {
            self.card_edit_rev += 1;
        }
        self.doc
            .set_selection(Selection::caret(card.body_range.start));
        self.moved(cx);
    }

    /// Re-fetches web metadata for the card at `start` (overwriting existing fields on success).
    pub fn refresh_card(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let url = card.data.url.clone();
        if !self.cards.borrow_mut().start_meta(&url, true) {
            return;
        }
        self.spawn_card_meta_fetch(url, true, cx);
        cx.notify();
    }

    /// Sets or clears (`None`) the per-card `style:` override on the card at `start`.
    pub fn set_card_style(
        &mut self,
        start: usize,
        style: Option<diana_core::card::CardStyle>,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let edit = diana_core::card::set_style_edit(self.doc.text(), &card, style);
        self.apply_format_edit(edit, cx);
    }

    /// Converts the card block at `start` back into a standard `[title](url)` link.
    pub fn convert_card_to_link(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let edit = diana_core::card::to_plain_link_edit(&card);
        self.apply_format_edit(edit, cx);
    }

    /// Deletes the entire card block at `start` as one undo step.
    pub fn delete_card(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        let pending_delete =
            self.capture_block_delete_range(card.range.start, card.range.end, false, cx);
        let text = self.doc.text();
        let end = if text.as_bytes().get(card.range.end) == Some(&b'\n') {
            card.range.end + 1
        } else {
            card.range.end
        };
        self.doc.replace(
            card.range.start..end,
            "",
            diana_core::EditKind::Other,
            Instant::now(),
        );
        self.doc.set_selection(Selection::caret(card.range.start));
        self.changed(cx);
        self.install_block_delete(pending_delete);
    }

    fn apply_format_edit(&mut self, edit: diana_core::FormatEdit, cx: &mut Context<Self>) {
        self.unmark();
        self.doc.apply_edit(edit, Instant::now());
        self.changed(cx);
    }

    fn sync_card_editing(&mut self) {
        if self.card_editing.is_empty() {
            return;
        }
        let sel = self.doc.selection().range();
        let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) else {
            self.card_editing.clear();
            self.card_edit_rev += 1;
            return;
        };
        let text = self.doc.text();
        let before = self.card_editing.len();
        self.card_editing.retain(|&start| {
            spans.iter().any(|s| {
                if s.range.start != start {
                    return false;
                }
                let Some(card) = diana_core::card::extract(text, s, &blocks) else {
                    return false;
                };
                // Keep expanded while selection touches the block interior (or non-empty overlap).
                sel.start <= card.range.end && sel.end >= card.range.start
            })
        });
        if self.card_editing.len() != before {
            self.card_edit_rev += 1;
        }
    }

    fn selected_card_start(&self) -> Option<usize> {
        if !self.live || !self.doc.selection().is_empty() {
            return None;
        }
        let head = self.doc.selection().head;
        self.layout.as_ref()?.card_at_start(head).map(|c| c.start)
    }

    fn delete_selected_card(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(start) = self.selected_card_start() else {
            return false;
        };
        self.delete_card(start, cx);
        true
    }

    fn open_line_below_card(&mut self) -> bool {
        let Some(start) = self.selected_card_start() else {
            return false;
        };
        let Some(card) = self.card_at_offset(start) else {
            return false;
        };
        let at = card.range.end;
        self.doc
            .replace(at..at, "\n", diana_core::EditKind::Other, Instant::now());
        self.doc.set_selection(Selection::caret(at + 1));
        true
    }

    fn press_card(
        &mut self,
        position: Point<Pixels>,
        secondary: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(bounds), Some(layout)) = (self.last_bounds, self.layout.as_ref()) else {
            return false;
        };
        let local = position - bounds.origin;
        let Some(cbox) = layout.card_box_at(local) else {
            return false;
        };
        let start = cbox.start;
        if secondary {
            if let Some(card) = self.card_at_offset(start)
                && card.data.is_http()
            {
                cx.open_url(&card.data.url);
            }
            return true;
        }
        self.doc.set_selection(Selection::caret(start));
        self.moved(cx);
        true
    }

    pub(crate) fn queue_card_images(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        let root = self.cards.borrow().vault_root.clone();
        let Some(root) = root else {
            return;
        };
        for url in urls {
            let root = root.clone();
            let u = url.clone();
            let task = cx
                .background_executor()
                .spawn(async move { crate::link_card::download_image_to_cache(&root, &u) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |editor, cx| {
                    editor.cards.borrow_mut().finish_image(url, result);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn queue_card_metadata(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) else {
            return;
        };
        let text = self.doc.text();
        let mut to_fetch = Vec::new();
        for span in spans.iter() {
            let Some(card) = diana_core::card::extract(text, span, &blocks) else {
                continue;
            };
            if self.card_editing.contains(&card.range.start) || !card.data.needs_metadata() {
                continue;
            }
            if self.cards.borrow_mut().start_meta(&card.data.url, false) {
                to_fetch.push(card.data.url);
            }
        }
        for url in to_fetch {
            self.spawn_card_meta_fetch(url, false, cx);
        }
    }

    fn spawn_card_meta_fetch(&mut self, url: String, overwrite: bool, cx: &mut Context<Self>) {
        let db = self.cards.borrow().db.clone();
        let u = url.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::link_card::fetch_metadata(&u, db.as_ref(), overwrite) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |editor, cx| match result {
                Ok(meta) => {
                    editor.cards.borrow_mut().finish_meta(&url, true);
                    editor.apply_fetched_card_meta(&url, &meta, overwrite, cx);
                }
                Err(_) => {
                    editor.cards.borrow_mut().finish_meta(&url, false);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn apply_fetched_card_meta(
        &mut self,
        url: &str,
        meta: &diana_core::card::PageMetadata,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) else {
            return;
        };
        let text = self.doc.text();
        let target = spans.iter().find_map(|s| {
            let card = diana_core::card::extract(text, s, &blocks)?;
            (card.data.url == url).then_some(card)
        });
        let Some(card) = target else {
            return;
        };
        if let Some(edit) =
            diana_core::card::apply_metadata_edit(self.doc.text(), &card, meta, overwrite)
        {
            let prev_sel = self.doc.selection();
            let delta =
                edit.replacement.len() as isize - (edit.range.end - edit.range.start) as isize;
            let shift = |p: usize| -> usize {
                if p >= edit.range.end {
                    (p as isize + delta).max(0) as usize
                } else if p > edit.range.start {
                    edit.range.start
                } else {
                    p
                }
            };
            let new_sel = Selection {
                anchor: shift(prev_sel.anchor),
                head: shift(prev_sel.head),
            };
            self.doc.replace(
                edit.range,
                &edit.replacement,
                diana_core::EditKind::Other,
                Instant::now(),
            );
            self.doc.set_selection(new_sel);
            self.changed(cx);
        }
    }

    fn queue_diagrams(&mut self, cx: &mut Context<Self>) {
        let (Some(spans), Some(blocks)) = (self.spans(), self.blocks()) else {
            return;
        };
        let dark = self.palette.dark;
        let text = self.doc.text();
        let sources = spans
            .iter()
            .filter_map(|span| diagram::extract(text, span, &blocks));
        let Some((kind, source)) = self.diagrams.next(dark, sources) else {
            return;
        };
        let svg = cx.svg_renderer();
        let input = source.clone();
        let render = cx
            .background_executor()
            .spawn(async move { diagram::render(kind, &input, dark, &svg) });
        cx.spawn(async move |this, cx| {
            let result = render.await;
            let _ = this.update(cx, |editor, cx| {
                editor.diagrams.finish(dark, kind, source, result);
                if let (Some(scroll), Some(layout), Some(bounds)) =
                    (&editor.scroll, &editor.layout, editor.last_bounds)
                {
                    let caret = layout.position_for_index(editor.doc.selection().head);
                    let y = bounds.origin.y + caret.y;
                    let viewport = scroll.bounds();
                    editor.reveal_caret |= y >= viewport.top() && y < viewport.bottom();
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.live && !self.conflicts.is_empty() {
            return self.review(cx);
        }
        self.queue_diagrams(cx);
        self.queue_card_metadata(cx);
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .min_h(px(240.0))
            .pl(px(if self.live {
                BlockMetrics::HANDLE_WIDTH
            } else {
                0.0
            }))
            .on_action(cx.listener(|t, _: &MoveBlockUp, _, cx| t.move_block_by(-1, cx)))
            .on_action(cx.listener(|t, _: &MoveBlockDown, _, cx| t.move_block_by(1, cx)))
            .capture_key_down(cx.listener(|t, e: &KeyDownEvent, _, _| {
                if e.keystroke.key != "control" {
                    t.ctrl_tap.cancel(e.keystroke.modifiers.control);
                }
            }))
            .on_modifiers_changed(cx.listener(|t, e: &ModifiersChangedEvent, _, cx| {
                if t.ctrl_tap.on_modifiers(e.modifiers, Instant::now()) {
                    t.select_current_block(cx);
                }
            }))
            .on_action(cx.listener(|t, _: &Backspace, _, cx| {
                let min = t.visible_start();
                let sel = t.doc.selection();
                if min > 0 && sel.is_empty() && sel.head <= min {
                    return;
                }
                let before = t.version();
                if !t.try_delete_pair(true, cx)
                    && !t.delete_in_callout_title(motion::prev_grapheme, true, cx)
                    && !t.backspace_empty_code_block(cx)
                    && !t.backspace_list_or_code(cx)
                    && !t.backspace_quote_prefix(cx)
                    && !t.delete_picture(cx)
                    && !t.delete_selected_card(cx)
                {
                    let pending_delete = (!sel.is_empty())
                        .then(|| {
                            let r = sel.range();
                            let selected = &t.doc.text()[r.clone()];
                            selected.contains('\n').then(|| {
                                let keep_empty = !selected.ends_with('\n');
                                t.capture_block_delete_range(r.start, r.end, keep_empty, cx)
                            })
                        })
                        .flatten()
                        .flatten();
                    t.edit(cx, |d, n| d.backspace(n));
                    if t.version() != before {
                        t.install_block_delete(pending_delete);
                    }
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &Delete, _, cx| {
                let sel = t.doc.selection();
                let before = t.version();
                if !t.try_delete_pair(false, cx)
                    && !t.delete_in_callout_title(motion::next_grapheme, false, cx)
                    && !t.delete_picture(cx)
                    && !t.delete_selected_card(cx)
                {
                    let pending_delete = (!sel.is_empty())
                        .then(|| {
                            let r = sel.range();
                            let selected = &t.doc.text()[r.clone()];
                            selected.contains('\n').then(|| {
                                let keep_empty = !selected.ends_with('\n');
                                t.capture_block_delete_range(r.start, r.end, keep_empty, cx)
                            })
                        })
                        .flatten()
                        .flatten();
                    t.edit(cx, |d, n| d.delete_forward(n));
                    if t.version() != before {
                        t.install_block_delete(pending_delete);
                    }
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &DeleteWordBackward, _, cx| {
                let min = t.visible_start();
                let sel = t.doc.selection();
                if min > 0 && sel.is_empty() && sel.head <= min {
                    return;
                }
                let before = t.version();
                if !t.delete_in_callout_title(motion::prev_word, false, cx) {
                    t.edit(cx, |d, n| d.delete_word_backward(n));
                    t.clamp_selection_to_visible();
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &DeleteWordForward, _, cx| {
                let before = t.version();
                if !t.delete_in_callout_title(motion::next_word, false, cx) {
                    t.edit(cx, |d, n| d.delete_word_forward(n));
                }
                if t.version() != before {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Backspace));
                }
            }))
            .on_action(cx.listener(|t, _: &Enter, _, cx| {
                if t.block_menu_key(BlockMenuKey::Accept, cx)
                    || t.slash_key(SlashKey::Accept, cx)
                    || t.link_suggest_key(SlashKey::Accept, cx)
                {
                    return;
                }
                if t.enter_callout_body(cx) {
                    cx.emit(EditorEvent::TypeSound(TypeSoundKind::Enter));
                    return;
                }
                // Enter on a picture or selected link card opens the next line
                if t.open_line_below_picture() || t.open_line_below_card() {
                    t.changed(cx);
                } else if !t.table_enter(cx) {
                    let auto_space = t.live
                        && t.marked_range.is_none()
                        && cx.try_global::<AutoSpace>().is_none_or(|a| a.0);
                    t.edit(cx, |d, n| d.enter_with_spacing(n, auto_space));
                }
                cx.emit(EditorEvent::TypeSound(TypeSoundKind::Enter));
            }))
            .on_action(cx.listener(|t, _: &Escape, _, cx| {
                // without a menu Escape is not ours: let the window handle it
                if !t.cancel_block_drag(cx)
                    && !t.block_menu_key(BlockMenuKey::Close, cx)
                    && !t.slash_key(SlashKey::Close, cx)
                    && !t.link_suggest_key(SlashKey::Close, cx)
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|t, _: &Tab, _, cx| t.tab(cx)))
            .on_action(cx.listener(|t, _: &OutdentLine, _, cx| t.outdent(cx)))
            .on_action(cx.listener(|t, _: &Left, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Left, cx) {
                    t.step(false, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &Right, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Right, cx) {
                    t.step(true, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &SelectLeft, _, cx| t.step(false, true, cx)))
            .on_action(cx.listener(|t, _: &SelectRight, _, cx| t.step(true, true, cx)))
            .on_action(
                cx.listener(|t, _: &WordLeft, _, cx| t.motion(cx, |d| d.move_word_left(false))),
            )
            .on_action(
                cx.listener(|t, _: &WordRight, _, cx| t.motion(cx, |d| d.move_word_right(false))),
            )
            .on_action(
                cx.listener(|t, _: &SelectWordLeft, _, cx| {
                    t.motion(cx, |d| d.move_word_left(true))
                }),
            )
            .on_action(cx.listener(|t, _: &SelectWordRight, _, cx| {
                t.motion(cx, |d| d.move_word_right(true))
            }))
            .on_action(
                cx.listener(|t, _: &DocStart, _, cx| t.motion(cx, |d| d.move_doc_start(false))),
            )
            .on_action(cx.listener(|t, _: &DocEnd, _, cx| t.motion(cx, |d| d.move_doc_end(false))))
            .on_action(
                cx.listener(|t, _: &SelectDocStart, _, cx| {
                    t.motion(cx, |d| d.move_doc_start(true))
                }),
            )
            .on_action(
                cx.listener(|t, _: &SelectDocEnd, _, cx| t.motion(cx, |d| d.move_doc_end(true))),
            )
            .on_action(cx.listener(|t, _: &SelectAll, _, cx| t.motion(cx, |d| d.select_all())))
            .on_action(cx.listener(|t, _: &Up, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Up, cx)
                    && !t.slash_key(SlashKey::Up, cx)
                    && !t.link_suggest_key(SlashKey::Up, cx)
                {
                    t.vertical(false, false, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &Down, _, cx| {
                if !t.block_menu_key(BlockMenuKey::Down, cx)
                    && !t.slash_key(SlashKey::Down, cx)
                    && !t.link_suggest_key(SlashKey::Down, cx)
                {
                    t.vertical(true, false, false, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &SelectUp, _, cx| t.vertical(false, true, false, cx)))
            .on_action(cx.listener(|t, _: &SelectDown, _, cx| t.vertical(true, true, false, cx)))
            .on_action(cx.listener(|t, _: &PageUp, _, cx| t.vertical(false, false, true, cx)))
            .on_action(cx.listener(|t, _: &PageDown, _, cx| t.vertical(true, false, true, cx)))
            .on_action(cx.listener(|t, _: &SelectPageUp, _, cx| t.vertical(false, true, true, cx)))
            .on_action(cx.listener(|t, _: &SelectPageDown, _, cx| t.vertical(true, true, true, cx)))
            .on_action(cx.listener(|t, _: &Home, _, cx| t.row_edge(false, false, cx)))
            .on_action(cx.listener(|t, _: &End, _, cx| t.row_edge(true, false, cx)))
            .on_action(cx.listener(|t, _: &SelectHome, _, cx| t.row_edge(false, true, cx)))
            .on_action(cx.listener(|t, _: &SelectEnd, _, cx| t.row_edge(true, true, cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::paste_plain))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(|t, _: &FormatBold, _, cx| t.apply_format(Format::Bold, cx)))
            .on_action(cx.listener(|t, _: &FormatItalic, _, cx| t.apply_format(Format::Italic, cx)))
            .on_action(cx.listener(|t, _: &FormatStrike, _, cx| t.apply_format(Format::Strike, cx)))
            .on_action(
                cx.listener(|t, _: &FormatHighlight, _, cx| t.apply_format(Format::Highlight, cx)),
            )
            .on_action(cx.listener(|t, _: &FormatCode, _, cx| t.apply_format(Format::Code, cx)))
            .on_action(cx.listener(|t, _: &FormatLink, _, cx| t.apply_format(Format::Link, cx)))
            .on_action(cx.listener(|t, _: &FormatSpacing, _, cx| {
                t.format_spacing(cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(EditorElement {
                editor: cx.entity(),
            })
            .into_any_element()
    }
}

/// The images on the clipboard: pictures it holds, and image files that were copied.
fn clipboard_images(item: &ClipboardItem) -> Vec<diana_core::attachment::ImageSource> {
    use diana_core::attachment::{ImageSource, image_extension};
    let mut out = Vec::new();
    for entry in item.entries() {
        match entry {
            ClipboardEntry::Image(image) => out.push(ImageSource::Bytes {
                extension: image.format.extension().to_owned(),
                bytes: image.bytes.clone(),
            }),
            ClipboardEntry::ExternalPaths(paths) => out.extend(
                paths
                    .paths()
                    .iter()
                    .filter(|p| image_extension(p).is_some())
                    .map(|p| ImageSource::File(p.clone())),
            ),
            ClipboardEntry::String(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The editor must stay independent of the UI component library: colors come in through
    /// `Palette`, set by the code that hosts the editor.
    #[test]
    fn the_editor_does_not_depend_on_the_ui_component_library() {
        let needles = [
            concat!("gpui", "_kit"),
            concat!("gpui", "_component"),
            concat!("material", "_for_gpui"),
        ];
        for (name, source) in [
            ("mod.rs", include_str!("mod.rs")),
            ("block_anim.rs", include_str!("block_anim.rs")),
            ("conflicts.rs", include_str!("conflicts.rs")),
            ("element.rs", include_str!("element.rs")),
            ("drag.rs", include_str!("drag.rs")),
            ("input.rs", include_str!("input.rs")),
            ("layout.rs", include_str!("layout.rs")),
            ("style.rs", include_str!("style.rs")),
        ] {
            for needle in needles {
                assert!(
                    !source.contains(needle),
                    "{name} uses the UI component library"
                );
            }
        }
    }

    #[test]
    fn hit_span_finds_checkboxes_and_links() {
        let text = "- [ ] a **[x](u)** b";
        let spans = markdown::parse(text);
        // the checkbox, including its far edge
        assert!(matches!(
            hit_span(&spans, 3).map(|s| s.kind),
            Some(markdown::SpanKind::Task { .. })
        ));
        assert!(hit_span(&spans, 5).is_some());
        assert!(hit_span(&spans, 6).is_none());
        // a link nested in bold: the link, not the bold
        let inside = text.find("x]").unwrap();
        assert_eq!(
            hit_span(&spans, inside).map(|s| s.kind),
            Some(markdown::SpanKind::Link)
        );
        // the end of a link is not part of it
        let end = spans
            .iter()
            .find(|s| s.kind == markdown::SpanKind::Link)
            .unwrap()
            .range
            .end;
        assert!(hit_span(&spans, end).is_none());
    }

    #[test]
    fn link_destination_reads_the_url() {
        let dest = |text: &str| {
            let spans = markdown::parse(text);
            let link = spans.iter().find(|s| s.kind == markdown::SpanKind::Link)?;
            link_destination(text, link)
        };
        assert_eq!(
            dest("[a](https://x.y \"t\")").as_deref(),
            Some("https://x.y")
        );
        assert_eq!(dest("[a](<https://x.y>)").as_deref(), Some("https://x.y"));
        assert_eq!(dest("<https://x.y>").as_deref(), Some("https://x.y"));
        assert_eq!(
            dest(
                "[a][ref]

[ref]: https://x.y"
            ),
            None
        );
    }

    #[test]
    fn single_click_places_caret_and_shift_click_extends() {
        assert_eq!(click_selection("abc", 2, 1, None), Selection::caret(2));
        let old = Selection { anchor: 1, head: 1 };
        assert_eq!(
            click_selection("abcdef", 4, 1, Some(old)),
            Selection { anchor: 1, head: 4 }
        );
    }

    #[test]
    fn double_click_selects_word() {
        assert_eq!(
            click_selection("foo bar", 5, 2, None),
            Selection { anchor: 4, head: 7 }
        );
    }

    #[test]
    fn triple_click_selects_line_with_newline() {
        assert_eq!(
            click_selection("ab\ncd\nef", 4, 3, None),
            Selection { anchor: 3, head: 6 }
        );
        // the last line has no newline to include
        assert_eq!(
            click_selection("ab\ncd", 4, 3, None),
            Selection { anchor: 3, head: 5 }
        );
    }

    #[test]
    fn drag_after_single_click_keeps_the_anchor() {
        let origin = Selection::caret(2);
        assert_eq!(
            drag_selection("abcdef", origin, 1, 5),
            Selection { anchor: 2, head: 5 }
        );
        assert_eq!(
            drag_selection("abcdef", origin, 1, 0),
            Selection { anchor: 2, head: 0 }
        );
    }

    #[test]
    fn drag_after_double_click_extends_by_words() {
        let text = "one two three";
        let origin = click_selection(text, 5, 2, None); // "two" = 4..7
        assert_eq!(origin, Selection { anchor: 4, head: 7 });
        assert_eq!(
            drag_selection(text, origin, 2, 10),
            Selection {
                anchor: 4,
                head: 13
            }
        );
        assert_eq!(
            drag_selection(text, origin, 2, 1),
            Selection { anchor: 7, head: 0 }
        );
    }

    #[test]
    fn drag_after_triple_click_extends_by_lines() {
        let text = "ab\ncd\nef";
        let origin = click_selection(text, 4, 3, None); // "cd\n" = 3..6
        assert_eq!(
            drag_selection(text, origin, 3, 7),
            Selection { anchor: 3, head: 8 }
        );
        assert_eq!(
            drag_selection(text, origin, 3, 0),
            Selection { anchor: 6, head: 0 }
        );
    }
}

#[cfg(test)]
mod gpui_tests {
    use std::cell::Cell;

    use diana_core::display::CodeLine;
    use gpui::{EntityInputHandler, TestAppContext, VisualTestContext};

    use super::*;

    fn setup<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (gpui::Entity<Editor>, &'a mut VisualTestContext) {
        cx.update(init);
        let doc = Document::from_bytes(text.as_bytes()).unwrap();
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(doc, cx));
        cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
        (editor, cx)
    }

    fn text(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> String {
        editor.read_with(cx, |e, _| e.doc().text().to_owned())
    }

    fn text_of(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> String {
        editor.read_with(cx, |e, _| e.doc().text().to_owned())
    }

    fn redraw(cx: &mut VisualTestContext) {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn live_block_actions_and_handle_click(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("# First\n\n# Second\n", cx);
        cx.simulate_keystrokes("alt-down");
        assert_eq!(text(&editor, cx), "# Second\n\n# First\n");
        cx.simulate_keystrokes("alt-up");
        assert_eq!(text(&editor, cx), "# First\n\n# Second\n");
        editor.update(cx, |e, cx| e.delete_block(1, cx));
        assert_eq!(text(&editor, cx), "# First\n");
        editor.update(cx, |e, _| assert!(e.doc.undo()));
        assert_eq!(text(&editor, cx), "# First\n\n# Second\n");
        redraw(cx);
        let position = editor.read_with(cx, |e, _| {
            e.last_bounds.unwrap().origin + point(px(-10.0), px(5.0))
        });
        let head = editor.read_with(cx, |e, _| e.doc.selection().head);
        let clicked = Rc::new(Cell::new(false));
        let seen = clicked.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&editor, move |_, event, _| {
                if matches!(event, EditorEvent::BlockMenu) {
                    seen.set(true);
                }
            })
        });
        cx.simulate_mouse_down(position, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Left, gpui::Modifiers::none());
        assert!(clicked.get());
        assert_eq!(
            editor.update(cx, |e, _| e.take_block_menu()),
            Some((0, position))
        );
        assert_eq!(editor.read_with(cx, |e, _| e.doc.selection().head), head);
    }

    #[gpui::test]
    fn double_ctrl_toggles_block_menu_and_ignores_chords(cx: &mut TestAppContext) {
        // State machine unit checks: solo double-tap triggers; chords, holds, and timeouts do not.
        let t0 = Instant::now();
        let ctrl = Modifiers::control();
        let none = Modifiers::none();
        let mut tap = CtrlDoubleTap::default();
        assert!(!tap.on_modifiers(ctrl, t0));
        assert!(!tap.on_modifiers(none, t0 + Duration::from_millis(60)));
        assert!(!tap.on_modifiers(ctrl, t0 + Duration::from_millis(140)));
        assert!(tap.on_modifiers(none, t0 + Duration::from_millis(200)));

        // Ctrl+C chord taints the press and never triggers double-Ctrl.
        let mut chord = CtrlDoubleTap::default();
        assert!(!chord.on_modifiers(ctrl, t0));
        chord.cancel(true);
        assert!(!chord.on_modifiers(none, t0 + Duration::from_millis(60)));
        assert!(!chord.on_modifiers(ctrl, t0 + Duration::from_millis(140)));
        assert!(!chord.on_modifiers(none, t0 + Duration::from_millis(200)));

        // Too slow between taps does not trigger.
        let mut slow = CtrlDoubleTap::default();
        assert!(!slow.on_modifiers(ctrl, t0));
        assert!(!slow.on_modifiers(none, t0 + Duration::from_millis(50)));
        assert!(!slow.on_modifiers(ctrl, t0 + Duration::from_millis(500)));
        assert!(!slow.on_modifiers(none, t0 + Duration::from_millis(560)));

        // End-to-end Editor test: double-tap Ctrl selects the block under the caret and toggles off.
        let (editor, cx) = setup_live("# First\n\nSecond paragraph\n", cx);
        cx.simulate_keystrokes("down down");
        redraw(cx);
        let events = Rc::new(Cell::new(0usize));
        let seen = events.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&editor, move |_, event, _| {
                if matches!(event, EditorEvent::BlockMenu) {
                    seen.set(seen.get() + 1);
                }
            })
        });
        cx.simulate_modifiers_change(ctrl);
        cx.simulate_modifiers_change(none);
        cx.simulate_modifiers_change(ctrl);
        cx.simulate_modifiers_change(none);
        assert_eq!(events.get(), 1);
        let opened = editor.update(cx, |e, _| e.take_block_menu());
        assert_eq!(opened.map(|(index, _)| index), Some(1));

        editor.update(cx, |e, cx| e.set_highlighted_block(Some(1), cx));
        cx.simulate_modifiers_change(ctrl);
        cx.simulate_modifiers_change(none);
        cx.simulate_modifiers_change(ctrl);
        cx.simulate_modifiers_change(none);
        assert_eq!(events.get(), 2);
        assert_eq!(editor.update(cx, |e, _| e.take_block_menu()), None);
    }

    #[gpui::test]
    fn block_drag_commits_once_and_escape_and_reload_cancel(cx: &mut TestAppContext) {
        let original = "# First\n\n# Second\n\n# Third\n";
        let (editor, cx) = setup_live(original, cx);
        let (start, end) = editor.read_with(cx, |e, _| {
            let bounds = e.last_bounds.unwrap();
            let layout = e.layout.as_ref().unwrap();
            (
                bounds.origin + point(px(-10.0), px(5.0)),
                bounds.origin + point(px(30.0), layout.total_height),
            )
        });
        let settled = || Instant::now() + Duration::from_secs(1);
        editor.update(cx, |e, cx| {
            e.block_drag = Some(BlockDrag {
                source: Handle::Block(0),
                slot: 0,
                target: None,
                start,
                grab: Point::default(),
                active: false,
            });
            e.update_block_slot(end, cx);
            assert_eq!(
                e.block_drag.unwrap().target,
                Some(block_edit::DropTarget::TopLevel { before: 3 })
            );
        });
        cx.simulate_keystrokes("escape");
        editor.read_with(cx, |e, _| {
            assert!(e.block_drag.is_none());
            assert_eq!(e.drag_motion.offset(1, settled()), Pixels::ZERO);
        });
        editor.update(cx, |e, cx| {
            e.block_drag = Some(BlockDrag {
                source: Handle::Block(0),
                slot: 3,
                target: None,
                start,
                grab: Point::default(),
                active: true,
            });
            e.update_block_slot(end, cx);
            assert_eq!(
                e.block_drag.unwrap().target,
                Some(block_edit::DropTarget::TopLevel { before: 3 })
            );
            e.set_document(Document::from_bytes(original.as_bytes()).unwrap(), cx);
            assert!(e.block_drag.is_none());
            assert_eq!(e.drag_motion.offset(1, settled()), Pixels::ZERO);
        });
        redraw(cx);
        editor.update(cx, |e, cx| {
            e.block_drag = Some(BlockDrag {
                source: Handle::Block(0),
                slot: 0,
                target: None,
                start,
                grab: Point::default(),
                active: false,
            });
            e.update_block_slot(end, cx);
            assert_eq!(
                e.block_drag.unwrap().target,
                Some(block_edit::DropTarget::TopLevel { before: 3 })
            );
            e.finish_block_drag(end, cx);
            assert!(e.block_drag.is_none());
            assert_eq!(e.drag_motion.offset(1, settled()), Pixels::ZERO);
        });
        assert_eq!(text(&editor, cx), "# Second\n\n# Third\n\n# First\n");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), original);
    }

    #[gpui::test]
    fn copy_block_puts_the_blocks_markdown_on_the_clipboard(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("# Title\n\nfirst line\nsecond line\n\n- a\n- b\n", cx);
        settle(cx);
        assert!(editor.update(cx, |e, cx| e.copy_block(1, cx)));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("first line\nsecond line")
        );
        assert!(editor.update(cx, |e, cx| e.copy_block(2, cx)));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("- a")
        );
        assert!(editor.update(cx, |e, cx| e.copy_block(3, cx)));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("- b")
        );
        assert!(!editor.update(cx, |e, cx| e.copy_block(9, cx)));
        // the note itself is untouched
        assert!(editor.read_with(cx, |e, _| !e.doc.is_modified()));
    }

    fn setup_live<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (gpui::Entity<Editor>, &'a mut VisualTestContext) {
        let (editor, cx) = setup(text, cx);
        editor.update(cx, |e, cx| e.set_live(true, cx));
        redraw(cx);
        (editor, cx)
    }

    #[gpui::test]
    fn conflict_review_preserves_source_and_undo(cx: &mut TestAppContext) {
        use diana_core::conflict::{Choice, Operation};
        let raw = "before\n<<<<<<< HEAD\nupstream\n=======\nlocal\n>>>>>>> commit\nafter";
        let (editor, cx) = setup_live(raw, cx);
        editor.update(cx, |e, cx| {
            e.set_conflict_operation(Some(Operation::Rebase), cx)
        });
        redraw(cx);
        editor.update(cx, |e, cx| {
            e.set_live(false, cx);
            e.resolve_section(0, e.version(), Choice::Local, cx);
            assert_eq!(e.doc.text(), raw);
            e.set_live(true, cx);
            e.resolve_section(0, e.version(), Choice::Both, cx);
        });
        assert_eq!(text(&editor, cx), "before\nlocal\nupstream\nafter");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), raw);
    }

    /// What each line shows: its display text, or the source line when it is plain.
    fn shown(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> Vec<String> {
        editor.read_with(cx, |e, _| {
            let text = e.doc().text();
            let layout = e.layout.as_ref().unwrap();
            layout
                .lines
                .iter()
                .map(|l| {
                    l.display.as_ref().map_or_else(
                        || text[l.start..l.start + l.len].to_owned(),
                        |d| d.text.clone(),
                    )
                })
                .collect()
        })
    }

    fn caret_to(editor: &gpui::Entity<Editor>, at: usize, cx: &mut VisualTestContext) {
        editor.update(cx, |e, cx| {
            e.doc_mut().set_selection(Selection::caret(at));
            e.moved(cx);
        });
        redraw(cx);
    }

    fn selection_of(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> Selection {
        editor.read_with(cx, |e, _| e.doc.selection())
    }

    #[gpui::test]
    fn mermaid_preview_stays_rendered_on_focus_and_switches_modes(cx: &mut TestAppContext) {
        let original = "Before\n\n```mermaid\nflowchart LR\nA --> B\n```\n\nAfter";
        let (editor, cx) = setup_live(original, cx);
        settle(cx);
        redraw(cx);
        let (target, block_start) = editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            let line = &layout.lines[2];
            assert!(line.image.is_some());
            assert_eq!(layout.lines[3].height, Pixels::ZERO);
            assert_eq!(layout.lines[5].height, Pixels::ZERO);
            (
                layout.index_for_position(point(line.x + px(10.0), line.y + px(10.0))),
                line.start,
            )
        });
        // Focusing/placing caret on the diagram selects it as a whole (ring, no caret) instead of
        // jumping to source.
        caret_to(&editor, target, cx);
        editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            assert!(layout.lines[2].image.is_some());
            assert_eq!(layout.picture_line_index(target), Some(2));
            assert!(!editor.doc.is_modified());
        });
        // Right steps cleanly past the whole rendered diagram block onto the next line.
        cx.dispatch_action(Right);
        assert_eq!(
            selection_of(&editor, cx).head,
            original.find("\n\nAfter").unwrap() + 1
        );
        caret_to(&editor, target, cx);
        // Switching to Source reveals editable lines with no preview image and normal caret.
        editor.update(cx, |e, cx| {
            e.set_diagram_view(block_start, DiagramView::Source, cx)
        });
        redraw(cx);
        editor.read_with(cx, |editor, _| {
            assert_eq!(
                editor.layout.as_ref().unwrap().picture_line_index(target),
                None
            );
        });
        redraw(cx);
        assert_eq!(shown(&editor, cx)[3], "flowchart LR");
        editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            assert!(layout.lines[2].image.is_none());
            assert!(layout.lines[5].diagram_preview.is_none());
        });
        // Switching to Both shows editable source and the rendered preview beneath the closing line.
        editor.update(cx, |e, cx| {
            e.set_diagram_view(block_start, DiagramView::Both, cx)
        });
        redraw(cx);
        assert_eq!(shown(&editor, cx)[3], "flowchart LR");
        editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            assert!(layout.lines[2].image.is_none());
            assert!(layout.lines[5].diagram_preview.is_some());
        });
        // Switching back to Rendered hides source lines again.
        editor.update(cx, |e, cx| {
            e.set_diagram_view(block_start, DiagramView::Rendered, cx)
        });
        redraw(cx);
        editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            assert!(layout.lines[2].image.is_some());
            assert_eq!(layout.lines[3].height, Pixels::ZERO);
        });
        caret_to(&editor, 0, cx);
        editor.update(cx, |editor, cx| editor.set_live(false, cx));
        redraw(cx);
        assert_eq!(shown(&editor, cx)[2], "```mermaid");
        assert_eq!(text(&editor, cx), original);
    }

    #[gpui::test]
    fn plantuml_preview_stays_rendered_on_focus_and_enlarges(cx: &mut TestAppContext) {
        let original = "Before\n\n```plantuml\nAlice -> Bob: Hi\n```\n\nAfter";
        let (editor, cx) = setup_live(original, cx);
        settle(cx);
        redraw(cx);
        let (target, block_start, inside) = editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            let line = &layout.lines[2];
            assert!(line.image.is_some());
            assert_eq!(layout.lines[3].height, Pixels::ZERO);
            assert_eq!(layout.lines[4].height, Pixels::ZERO);
            let inside = point(
                line.x + px(image::INSET) + px(10.0),
                line.y + line.pad_top + px(10.0),
            );
            (
                layout.index_for_position(point(line.x + px(10.0), line.y + px(10.0))),
                line.start,
                inside,
            )
        });
        assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(inside, cx)));
        let enlarged = editor.update(cx, |e, _| e.take_enlarged()).unwrap();
        assert!(enlarged.surface);
        caret_to(&editor, target, cx);
        editor.read_with(cx, |editor, _| {
            assert!(editor.layout.as_ref().unwrap().lines[2].image.is_some());
            assert!(!editor.doc.is_modified());
        });
        editor.update(cx, |e, cx| {
            e.set_diagram_view(block_start, DiagramView::Source, cx)
        });
        redraw(cx);
        assert_eq!(shown(&editor, cx)[3], "Alice -> Bob: Hi");
        editor.read_with(cx, |editor, _| {
            assert!(editor.layout.as_ref().unwrap().lines[2].image.is_none());
            assert!(!editor.doc.is_modified());
        });
        caret_to(&editor, 0, cx);
        editor.update(cx, |editor, cx| editor.set_live(false, cx));
        redraw(cx);
        assert_eq!(shown(&editor, cx)[2], "```plantuml");
        assert_eq!(text(&editor, cx), original);
    }

    #[gpui::test]
    fn live_hides_front_matter_source_and_protects_it_from_editing(cx: &mut TestAppContext) {
        let original = "---\ntags: test\nauthor: pulis\n---\nHello";
        let body_start = "---\ntags: test\nauthor: pulis\n---\n".len();
        let (editor, cx) = setup_live(original, cx);
        editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            assert!(layout.lines[0].front_matter_hidden);
            assert!(layout.lines[3].front_matter_hidden);
            assert!(!layout.lines[4].front_matter_hidden);
            assert_eq!(layout.lines[0].height, Pixels::ZERO);
            assert_eq!(layout.lines[3].height, Pixels::ZERO);
            assert_eq!(layout.lines[4].y, Pixels::ZERO);
            assert_eq!(editor.doc.selection().head, body_start);
            assert_eq!(
                layout.index_for_position(point(px(0.0), px(0.0))),
                body_start
            );
        });
        cx.dispatch_action(Left);
        cx.dispatch_action(Up);
        cx.dispatch_action(Backspace);
        cx.run_until_parked();
        assert_eq!(text(&editor, cx), original);
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc.selection().head),
            body_start
        );
        // Source mode reveals the front matter lines again.
        editor.update(cx, |editor, cx| editor.set_live(false, cx));
        redraw(cx);
        editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            assert!(!layout.lines[0].front_matter_hidden);
            assert!(layout.lines[0].height > Pixels::ZERO);
        });
    }

    #[gpui::test]
    fn typing_with_only_hidden_front_matter_starts_a_new_body_line(cx: &mut TestAppContext) {
        let original = "---\ntags: test\n---";
        let (editor, cx) = setup_live(original, cx);
        editor.update(cx, |e, cx| e.edit(cx, |d, now| d.insert("Hello", now)));
        assert_eq!(text(&editor, cx), "---\ntags: test\n---\nHello");
    }

    #[gpui::test]
    fn live_hides_markers_until_the_caret_touches(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(
            "x
**b** y",
            cx,
        );
        assert_eq!(shown(&editor, cx), ["x", "b y"]);
        caret_to(&editor, 4, cx);
        assert_eq!(shown(&editor, cx), ["x", "**b** y"]);
        caret_to(&editor, 0, cx);
        assert_eq!(shown(&editor, cx), ["x", "b y"]);
    }

    #[gpui::test]
    fn source_mode_shows_everything(cx: &mut TestAppContext) {
        let (editor, cx) = setup(
            "x
**b** y
# H",
            cx,
        );
        assert_eq!(shown(&editor, cx), ["x", "**b** y", "# H"]);
        editor.read_with(cx, |e, _| {
            assert!(
                e.layout
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .all(|l| l.display.is_none())
            );
        });
    }

    #[gpui::test]
    fn typing_a_closing_marker_keeps_the_caret(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("**bold*", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("*");
        redraw(cx);
        assert_eq!(text(&editor, cx), "**bold**");
        let head = editor.read_with(cx, |e, _| e.doc().selection().head);
        assert_eq!(head, 8);
        // the caret touches the element, so its markers are showing
        assert_eq!(shown(&editor, cx), ["**bold**"]);
        caret_to(&editor, 0, cx);
        caret_to(&editor, 8, cx);
        assert_eq!(shown(&editor, cx), ["**bold**"]);
    }

    #[gpui::test]
    fn go_to_line_puts_the_caret_at_the_start_of_the_line(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("# T\n\nbody\nline4", cx);
        editor.update(cx, |e, cx| e.go_to_line(3, cx));
        editor.read_with(cx, |e, _| assert_eq!(e.doc().selection().head, 10));
        editor.update(cx, |e, cx| e.go_to_line(99, cx));
        editor.read_with(cx, |e, _| assert_eq!(e.doc().selection().head, 15));
    }

    #[gpui::test]
    fn heading_line_is_taller(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(
            "# T
body", cx,
        );
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            let base = lines[1].line_height;
            assert!(lines[0].line_height > base);
            assert!(lines[0].line_height <= base * 1.75);
            let total = e.layout.as_ref().unwrap().total_height;
            assert_eq!(total, lines[0].height + lines[1].height);
        });
    }

    #[gpui::test]
    fn typography_spacing_applies_to_paragraphs_and_lists(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("para one\npara two\n- item 1\n- item 2", cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            let t = Typography::default();
            assert_eq!(
                lines[0].pad_bottom + lines[1].pad_top,
                px(t.paragraph_spacing)
            );
            assert_eq!(
                lines[1].pad_bottom + lines[2].pad_top,
                px(t.block_margin) * 0.5
            );
            assert_eq!(
                lines[2].pad_bottom + lines[3].pad_top,
                px(t.list_item_spacing)
            );
        });
    }

    #[gpui::test]
    fn rhythm_keeps_headings_close_to_body_and_respects_blank_lines(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("intro\n## Title\nbody\n\n## Next\ntext", cx);
        editor.read_with(cx, |editor, _| {
            let lines = &editor.layout.as_ref().unwrap().lines;
            assert_eq!(lines[0].pad_bottom, Pixels::ZERO);
            assert!(lines[1].pad_top > lines[2].pad_top);
            assert!(lines[2].pad_top > Pixels::ZERO);
            assert_eq!(lines[2].pad_bottom, Pixels::ZERO);
            assert_eq!(lines[3].height, lines[3].line_height);
            assert_eq!(lines[4].pad_top, Pixels::ZERO);
        });
    }

    #[gpui::test]
    fn adjacent_code_boxes_share_one_margin(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("intro\n```\na\n```\n```\nb\n```\nend", cx);
        editor.read_with(cx, |editor, _| {
            let layout = editor.layout.as_ref().unwrap();
            let boxes = &layout.code_boxes;
            assert_eq!(boxes.len(), 2);
            let margin = px(Typography::default().block_margin);
            assert_eq!(boxes[1].top - boxes[0].bottom, margin);
            assert_eq!(
                layout.lines[7].y + layout.lines[7].pad_top - boxes[1].bottom,
                margin
            );
        });
    }

    #[gpui::test]
    fn select_all_copy_gives_the_source_text(cx: &mut TestAppContext) {
        let source = "**b** y
# H
[a](b)";
        let (editor, cx) = setup_live(source, cx);
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Copy);
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some(source)
        );
        cx.dispatch_action(Cut);
        assert_eq!(text(&editor, cx), "");
    }

    #[gpui::test]
    fn moving_between_modes_never_modifies_the_note(cx: &mut TestAppContext) {
        let original = [
            &[0xEF, 0xBB, 0xBF][..],
            b"# T
**b** x
",
        ]
        .concat();
        cx.update(init);
        let doc = Document::from_bytes(&original).unwrap();
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(doc, cx));
        cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
        for live in [true, false, true] {
            editor.update(cx, |e, cx| e.set_live(live, cx));
            redraw(cx);
            cx.dispatch_action(DocEnd);
            cx.dispatch_action(Left);
            cx.dispatch_action(SelectAll);
            cx.dispatch_action(DocStart);
        }
        editor.read_with(cx, |e, _| {
            assert!(!e.doc().is_modified());
            assert_eq!(e.doc().to_bytes(), original);
        });
    }

    #[gpui::test]
    fn chinese_and_emoji_inside_bold(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("**你好😀** t", cx);
        cx.dispatch_action(DocStart);
        let mut offsets = Vec::new();
        for _ in 0..4 {
            cx.dispatch_action(Right);
            offsets.push(editor.read_with(cx, |e, _| e.doc().selection().head));
        }
        assert_eq!(offsets, [1, 2, 5, 8]);
        cx.simulate_input("x");
        assert_eq!(text(&editor, cx), "**你好x😀** t");
        redraw(cx);
        assert_eq!(shown(&editor, cx), ["**你好x😀** t"]);
        caret_to(&editor, "**你好x😀** t".len(), cx);
        assert_eq!(shown(&editor, cx), ["你好x😀 t"]);
    }

    #[gpui::test]
    fn ime_commit_waits_for_a_real_line_break(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("Rust", cx);
        caret_to(&editor, 4, cx);
        editor.update_in(cx, |e, window, cx| {
            e.replace_and_mark_text_in_range(None, "yu", None, window, cx);
            e.replace_text_in_range(None, "语言2", window, cx);
        });
        assert_eq!(text(&editor, cx), "Rust语言2");
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "Rust 语言 2\n");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "Rust语言2");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "Rust");
    }

    #[gpui::test]
    fn enter_at_line_start_does_not_format_the_note(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("第1章", cx);
        caret_to(&editor, 0, cx);
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "\n第1章");
    }

    #[gpui::test]
    fn auto_space_only_on_enter(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("第1章\n- 使用语言2", cx);
        caret_to(&editor, "第1章\n- 使用".len(), cx);
        cx.simulate_input("Rust");
        assert_eq!(text(&editor, cx), "第1章\n- 使用Rust语言2");
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "第1章\n- 使用 Rust\n- 语言2");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "第1章\n- 使用Rust语言2");

        cx.update(|_, app| app.set_global(AutoSpace(false)));
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "第1章\n- 使用Rust\n- 语言2");
    }

    #[gpui::test]
    fn format_spacing_action_and_single_undo(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("用Rust写第1个程序，跳过`msvc-build-tools`。", cx);
        cx.dispatch_action(FormatSpacing);
        assert_eq!(
            text(&editor, cx),
            "用 Rust 写第 1 个程序，跳过 `msvc-build-tools`。"
        );
        cx.dispatch_action(Undo);
        assert_eq!(
            text(&editor, cx),
            "用Rust写第1个程序，跳过`msvc-build-tools`。"
        );

        // Slash typing does not expose FormatSpacing; right-click context menu does.
        let spans = markdown::parse("hello");
        let typed = slash::trigger("/space", 6, &spans).unwrap();
        assert!(
            !slash::filter_for(&typed)
                .iter()
                .any(|c| c.action == SlashAction::FormatSpacing)
        );
        let ctx_menu = slash::trigger_at("hello", 0, &spans).unwrap();
        assert!(
            slash::filter_for(&ctx_menu)
                .iter()
                .any(|c| c.action == SlashAction::FormatSpacing)
        );
    }

    #[gpui::test]
    fn a_long_note_in_live_mode_still_shapes_only_the_screen(cx: &mut TestAppContext) {
        let long: String = (0..3000)
            .map(|i| {
                format!(
                    "line **{i}**
"
                )
            })
            .collect();
        let (editor, cx) = setup_live(&long, cx);
        let (shaped, total) = editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            (
                lines.iter().filter(|l| l.shaped.is_some()).count(),
                lines.len(),
            )
        });
        assert_eq!(total, 3001);
        assert!(
            shaped > 0 && shaped < total / 4,
            "shaped {shaped} of {total}"
        );
    }

    #[gpui::test]
    fn smart_delete_skips_source_composition_and_selection(cx: &mut TestAppContext) {
        let (editor, cx) = setup("（）尾", cx);
        caret_to(&editor, 3, cx);
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "）尾");
        cx.dispatch_action(Undo);
        editor.update(cx, |e, cx| {
            e.set_live(true, cx);
            e.marked_range = Some(0..3);
            assert!(e.delete_pair(true, cx).is_none());
            e.unmark();
            e.doc_mut().set_selection(Selection { anchor: 0, head: 3 });
            assert!(e.delete_pair(true, cx).is_none());
        });
        caret_to(&editor, 3, cx);
        editor.read_with(cx, |e, _| {
            let line = &e.layout.as_ref().unwrap().lines[0];
            let runs = &line.display.as_ref().unwrap().runs;
            assert!(runs[0].style.delete_hint);
            assert_eq!(runs[0].range, 0..6);
            assert!(!runs[1].style.delete_hint);
        });
        cx.dispatch_action(Delete);
        assert_eq!(text(&editor, cx), "尾");
    }

    #[gpui::test]
    fn smart_delete_preview_tracks_caret_and_undo(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("**你好**", cx);
        let hints = |cx: &VisualTestContext| {
            editor.read_with(cx, |e, _| {
                let display = e.layout.as_ref().unwrap().lines[0]
                    .display
                    .as_ref()
                    .unwrap();
                display
                    .runs
                    .iter()
                    .filter(|r| r.style.delete_hint)
                    .map(|r| r.range.clone())
                    .collect::<Vec<_>>()
            })
        };
        caret_to(&editor, 2, cx);
        assert_eq!(hints(cx), [0..2, 8..10]);
        caret_to(&editor, 5, cx);
        assert!(hints(cx).is_empty());
        caret_to(&editor, 2, cx);
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "你好");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "**你好**");
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc.selection()),
            Selection::caret(2)
        );
        caret_to(&editor, 8, cx);
        cx.dispatch_action(Delete);
        assert_eq!(text(&editor, cx), "你好");
        cx.dispatch_action(Undo);
        cx.update(|_, app| app.set_global(SmartDelete(false)));
        caret_to(&editor, 2, cx);
        assert!(hints(cx).is_empty());
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "*你好**");
    }

    #[gpui::test]
    fn layout_is_reused_while_the_caret_stays_in_one_span(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(
            "a **b** c
**d**",
            cx,
        );
        caret_to(&editor, 4, cx);
        let first = editor.read_with(cx, |e, _| e.layout.clone().unwrap());
        caret_to(&editor, 5, cx);
        let second = editor.read_with(cx, |e, _| e.layout.clone().unwrap());
        assert!(Rc::ptr_eq(&first, &second));
        caret_to(&editor, 0, cx);
        let third = editor.read_with(cx, |e, _| e.layout.clone().unwrap());
        assert!(!Rc::ptr_eq(&second, &third));
    }

    #[gpui::test]
    fn clicking_a_checkbox_toggles_it(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("- [ ] a", cx);
        let press = editor.update(cx, |e, cx| e.press(3, 1, false, false, cx));
        assert_eq!(press, Press::Toggled);
        assert_eq!(text(&editor, cx), "- [x] a");
        let (modified, sel) =
            editor.read_with(cx, |e, _| (e.doc().is_modified(), e.doc().selection()));
        assert!(modified);
        assert_eq!(sel, Selection::caret(0), "the caret stays where it was");
        assert!(
            !editor.read_with(cx, |e, _| e.reveal_caret),
            "the view must not scroll back to the caret"
        );
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "- [ ] a");
    }

    #[gpui::test]
    fn shift_click_on_a_checkbox_only_selects(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("- [ ] a", cx);
        let press = editor.update(cx, |e, cx| e.press(3, 1, true, false, cx));
        assert_eq!(press, Press::Placed);
        assert_eq!(text(&editor, cx), "- [ ] a");
        assert_eq!(editor.read_with(cx, |e, _| e.doc().selection().head), 3);
    }

    #[gpui::test]
    fn ctrl_click_on_a_link_returns_its_url(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("[a](https://x.y) b", cx);
        let plain = editor.update(cx, |e, cx| e.press(1, 1, false, false, cx));
        assert_eq!(plain, Press::Placed);
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().selection()),
            Selection::caret(1)
        );
        let ctrl = editor.update(cx, |e, cx| e.press(1, 1, false, true, cx));
        assert_eq!(ctrl, Press::Link("https://x.y".to_owned()));
        // a local address is a note link; other schemes are left alone
        let (editor, cx) = setup_live("[a](notes/b.md)", cx);
        let local = editor.update(cx, |e, cx| e.press(1, 1, false, true, cx));
        assert_eq!(local, Press::NoteLink("notes/b.md".to_owned()));
        let (editor, cx) = setup_live("[a](mailto:x@y.z)", cx);
        let mail = editor.update(cx, |e, cx| e.press(1, 1, false, true, cx));
        assert_eq!(mail, Press::Placed);
    }

    #[gpui::test]
    fn ctrl_click_on_a_tag_returns_its_name(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("text #rust/async more `#code`", cx);
        let plain = editor.update(cx, |e, cx| e.press(8, 1, false, false, cx));
        assert_eq!(plain, Press::Placed);
        let ctrl = editor.update(cx, |e, cx| e.press(8, 1, false, true, cx));
        assert_eq!(ctrl, Press::Tag("rust/async".to_owned()));
        // the end of the tag is not part of it, and a `#` in code is no tag
        let after = editor.update(cx, |e, cx| e.press(16, 1, false, true, cx));
        assert_eq!(after, Press::Placed);
        let code = editor.update(cx, |e, cx| e.press(26, 1, false, true, cx));
        assert_eq!(code, Press::Placed);
    }

    #[gpui::test]
    fn checkboxes_do_not_toggle_in_source_mode(cx: &mut TestAppContext) {
        let (editor, cx) = setup("- [ ] a", cx);
        let press = editor.update(cx, |e, cx| e.press(3, 1, false, false, cx));
        assert_eq!(press, Press::Placed);
        assert_eq!(text(&editor, cx), "- [ ] a");
    }

    #[gpui::test]
    fn list_lines_are_indented_and_get_a_gutter(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("- a\n  - b\n\nplain", cx);
        caret_to(&editor, 11, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            assert!(lines[0].x > Pixels::ZERO);
            assert!(lines[1].x > lines[0].x, "nested items sit further right");
            assert_eq!(lines[3].x, Pixels::ZERO);
            assert!(lines[0].gutter.is_some() && lines[1].gutter.is_some());
            assert!(lines[3].gutter.is_none());
        });
        assert_eq!(shown(&editor, cx), ["a", "b", "", "plain"]);
        // the line the caret is in shows its source and loses the indent
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let line = &e.layout.as_ref().unwrap().lines[0];
            assert_eq!(line.x, Pixels::ZERO);
            assert!(line.gutter.is_none());
        });
        assert_eq!(shown(&editor, cx)[0], "- a");
    }

    #[gpui::test]
    fn list_guides_reach_the_next_sibling_or_last_child(cx: &mut TestAppContext) {
        let source = "- parent\n  - child\n    - grandchild\n\n- sibling\n\nplain";
        let (editor, cx) = setup_live(source, cx);
        caret_to(&editor, source.len(), cx);
        editor.read_with(cx, |e, _| {
            assert!(e.layout.as_ref().unwrap().list_guides.is_empty());
        });

        editor.update(cx, |e, cx| {
            e.set_typography(
                Typography {
                    list_style: ListStyle::DiamondGuides,
                    ..Typography::default()
                },
                cx,
            );
        });
        cx.run_until_parked();
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let guides: Vec<_> = layout
                .list_guides
                .iter()
                .map(|g| (g.first, g.last, g.ends_at_marker))
                .collect();
            assert_eq!(guides, [(0, 4, true), (1, 2, false)]);
        });
        assert_eq!(text(&editor, cx), source);
    }

    #[gpui::test]
    fn quote_code_and_rule_decorations(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("> q\n\n```\nc\n```\n\n---", cx);
        caret_to(&editor, 15, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            assert_eq!(lines[0].quote, 1);
            assert!(lines[0].x > Pixels::ZERO);
            for line in &lines[2..=4] {
                assert_ne!(line.code, CodeLine::None);
            }
            assert_eq!(lines[5].code, CodeLine::None);
            assert!(lines[2].pad_top > Pixels::ZERO && lines[3].pad_top == Pixels::ZERO);
            assert!(lines[4].pad_bottom > Pixels::ZERO && lines[3].pad_bottom == Pixels::ZERO);
            assert!(lines[6].rule);
        });
    }

    #[gpui::test]
    fn code_and_diagram_source_controls_share_the_opening_row(cx: &mut TestAppContext) {
        let source = concat!(
            "Before\n\n",
            "```rust\nlet x = 1;\n```\n\n",
            "```math\nE = mc^2\n```\n\n",
            "```mermaid\nflowchart LR\nA --> B\n```"
        );
        let (editor, cx) = setup_live(source, cx);
        let math = source.find("```math").unwrap();
        let mermaid = source.find("```mermaid").unwrap();
        editor.update(cx, |e, cx| {
            e.set_diagram_view(math, DiagramView::Source, cx);
            e.set_diagram_view(mermaid, DiagramView::Both, cx);
        });
        let rust = source.find("```rust").unwrap();
        for start in [rust, math, mermaid] {
            caret_to(&editor, start + 4, cx);
            editor.read_with(cx, |e, _| {
                let layout = e.layout.as_ref().unwrap();
                let width = e.last_bounds.unwrap().size.width;
                let code = layout
                    .code_boxes
                    .iter()
                    .find(|code| layout.lines[code.first].start == start)
                    .unwrap();
                let line = &layout.lines[code.first];
                let copy = layout.copy_button_bounds(code, width);
                assert_eq!(line.code, CodeLine::Fence);
                assert!(line.y + line.pad_top < copy.bottom());
                assert!(line.x + line.wrap_width <= copy.left());
                if start != rust {
                    let diagram = layout
                        .diagram_boxes
                        .iter()
                        .find(|diagram| diagram.start == start)
                        .unwrap();
                    let switcher = diagram.switcher_bounds(width);
                    assert_eq!(switcher.top(), copy.top());
                    assert!(copy.right() < switcher.left());
                }
            });
        }
    }

    #[gpui::test]
    fn fences_take_no_room_until_the_caret_enters_the_block(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\n\n```rust\nlet x = 1;\n```\n\nb", cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            for i in [2, 4] {
                assert_eq!(lines[i].code, CodeLine::HiddenFence);
                // only the block's padding is left of a hidden fence
                assert_eq!(lines[i].height, lines[i].pad_top + lines[i].pad_bottom);
            }
            assert_eq!(lines[3].code, CodeLine::Content);
            assert!(lines[3].height > Pixels::ZERO);
            let label = lines[2].display.as_ref().unwrap().block.code_label.clone();
            assert_eq!(label.as_deref(), Some("rust"));
        });
        // the caret in the code brings the fences back as source
        caret_to(&editor, 14, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            assert_eq!(lines[2].code, CodeLine::Fence);
            assert!(lines[2].height > lines[2].pad_top + lines[2].pad_bottom);
        });
        assert_eq!(shown(&editor, cx)[2], "```rust");
    }

    #[gpui::test]
    fn up_and_down_leave_a_code_block_across_its_padding(cx: &mut TestAppContext) {
        let src = "before\n```rust\nlet x = 1;\n```\nafter";
        let (editor, cx) = setup_live(src, cx);
        let code_pos = src.find("let").unwrap();
        let close_fence = src.rfind("```").unwrap();
        let after_pos = src.find("after").unwrap();
        let open_fence = src.find("```rust").unwrap();

        // Down from code -> closing fence -> line after the code block
        caret_to(&editor, code_pos, cx);
        cx.dispatch_action(Down);
        cx.run_until_parked();
        let head = editor.read_with(cx, |e, _| e.doc.selection().head);
        assert!(
            head >= close_fence && head < after_pos,
            "expected caret on closing fence, got {head}"
        );
        cx.dispatch_action(Down);
        cx.run_until_parked();
        let head = editor.read_with(cx, |e, _| e.doc.selection().head);
        assert!(
            head >= after_pos,
            "expected caret to leave code block onto 'after', got {head}"
        );

        // Up from code -> opening fence -> line before the code block
        caret_to(&editor, code_pos, cx);
        cx.dispatch_action(Up);
        cx.run_until_parked();
        let head = editor.read_with(cx, |e, _| e.doc.selection().head);
        assert!(
            head >= open_fence && head < code_pos,
            "expected caret on opening fence, got {head}"
        );
        cx.dispatch_action(Up);
        cx.run_until_parked();
        let head = editor.read_with(cx, |e, _| e.doc.selection().head);
        assert!(
            head < open_fence,
            "expected caret to leave code block onto 'before', got {head}"
        );

        // A code block that starts at 0 and ends at EOF reaches both ends
        let only = "```rust\nlet x = 1;\n```";
        let (editor, cx) = setup_live(only, cx);
        caret_to(&editor, only.rfind("```").unwrap(), cx);
        cx.dispatch_action(Down);
        cx.run_until_parked();
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc.selection().head),
            only.len()
        );

        caret_to(&editor, 3, cx);
        cx.dispatch_action(Up);
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, _| e.doc.selection().head), 0);
    }

    #[gpui::test]
    fn focusing_callout_keeps_rendered_title_and_controls_in_place(cx: &mut TestAppContext) {
        let source = "intro\n\n> [!tip]+ A tip\n> Body";
        let (editor, cx) = setup_live(source, cx);
        caret_to(&editor, 0, cx);
        let geometry = |e: &Editor| {
            let bounds = e.last_bounds.unwrap();
            let layout = e.layout.as_ref().unwrap();
            let card = &layout.callout_boxes[0];
            let header = &layout.lines[card.first];
            let fold = card.fold_button(bounds.size.width).unwrap();
            assert!(header.x + header.wrap_width <= fold.left());
            (fold, card.header_top, layout.lines[card.last].y)
        };
        let rendered = editor.read_with(cx, |e, _| geometry(e));
        caret_to(&editor, source.find("A tip").unwrap(), cx);
        editor.read_with(cx, |e, _| {
            assert_eq!(
                e.layout.as_ref().unwrap().lines[2]
                    .display
                    .as_ref()
                    .unwrap()
                    .text,
                "A tip"
            );
            assert_eq!(geometry(e), rendered);
        });
    }

    #[gpui::test]
    fn callout_title_accepts_ime_and_protects_its_marker(cx: &mut TestAppContext) {
        let source = "Before\n\n> [!tip|c=blue]-\n> Body";
        let (editor, cx) = setup_live(source, cx);
        let line_start = source.find('>').unwrap();
        let title_start = source.find("\n> Body").unwrap();
        caret_to(&editor, line_start, cx);
        assert_eq!(selection_of(&editor, cx).head, title_start);
        assert_eq!(shown(&editor, cx)[2], "Tip");
        cx.dispatch_action(Backspace);
        cx.dispatch_action(DeleteWordBackward);
        assert_eq!(text(&editor, cx), source);

        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(None, "\u{4e2d}", Some(1..1), window, cx);
                assert_eq!(editor.marked_range, Some(title_start + 1..title_start + 4));
                editor.replace_text_in_range(None, "\u{4e2d}\u{6587}", window, cx);
            });
        });
        redraw(cx);
        assert_eq!(shown(&editor, cx)[2], "\u{4e2d}\u{6587}");
        assert_eq!(
            text(&editor, cx),
            "Before\n\n> [!tip|c=blue]- \u{4e2d}\u{6587}\n> Body"
        );
        let text_before_enter = text(&editor, cx);
        cx.dispatch_action(Enter);
        redraw(cx);
        assert_eq!(text(&editor, cx), text_before_enter);
        assert_eq!(
            selection_of(&editor, cx).head,
            text_before_enter.find("Body").unwrap()
        );
        editor.read_with(cx, |e, _| {
            assert!(!e.layout.as_ref().unwrap().callout_boxes[0].folded)
        });
        cx.dispatch_action(Undo);
        redraw(cx);
        assert_eq!(text(&editor, cx), source);
        assert_eq!(shown(&editor, cx)[2], "Tip");
    }

    #[gpui::test]
    fn callout_title_can_be_selected_in_place_and_enter_adds_a_body(cx: &mut TestAppContext) {
        let source = "> [!note|unknown=keep] Existing";
        let (editor, cx) = setup_live(source, cx);
        let title = source.find("Existing").unwrap();
        let caret_target = editor.read_with(cx, |e, _| {
            let bounds = e.last_bounds.unwrap();
            bounds.origin
                + e.layout.as_ref().unwrap().position_for_index(title)
                + point(px(0.0), px(2.0))
        });
        cx.simulate_mouse_down(caret_target, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_up(caret_target, MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(selection_of(&editor, cx).head, title);
        editor.update(cx, |e, cx| e.select_range(title..source.len(), cx));
        cx.dispatch_action(Backspace);
        redraw(cx);
        assert_eq!(shown(&editor, cx)[0], "Note");
        editor.update(cx, |e, cx| {
            e.insert_text("New\r\n title", cx);
        });
        assert_eq!(text(&editor, cx), "> [!note|unknown=keep] New  title");
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "> [!note|unknown=keep] New  title\n> ");
    }

    #[gpui::test]
    fn blockquote_stays_rendered_and_backspace_peels_quote_level(cx: &mut TestAppContext) {
        let source = "top\n> > nested";
        let (editor, cx) = setup_live(source, cx);
        let nested = source.find("nested").unwrap();
        // Moving into the quote clamps past `> > ` and keeps it rendered (no raw `> ` shown).
        caret_to(&editor, 4, cx);
        assert_eq!(selection_of(&editor, cx).head, nested);
        assert_eq!(shown(&editor, cx)[1], "nested");
        // Left from the start of quote content jumps to the end of the previous line.
        cx.dispatch_action(Left);
        assert_eq!(selection_of(&editor, cx).head, 3);
        // Back to the quote: first Backspace peels one level, second turns it into plain text.
        caret_to(&editor, nested, cx);
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "top\n> nested");
        assert_eq!(shown(&editor, cx)[1], "nested");
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "top\nnested");
    }

    #[gpui::test]
    fn callout_renders_card_folds_and_updates_color_and_icon(cx: &mut TestAppContext) {
        use diana_core::callout::{CalloutColor, CalloutFold, CalloutUpdate};
        let src = "intro\n\n> [!tip|color=blue icon=🚀]- Title\n> body line\n\nafter";
        let (editor, cx) = setup_live(src, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            assert_eq!(layout.callout_boxes.len(), 1);
            let card = &layout.callout_boxes[0];
            assert_eq!(card.color, CalloutColor::Blue);
            assert_eq!(card.icon, "🚀");
            assert_eq!(card.title, "Title");
            assert!(card.folded);
            // folded body line takes zero height
            assert_eq!(layout.lines[card.first + 1].height, Pixels::ZERO);
        });

        // Toggle fold expands the body line
        let callout_start = src.find("> [!tip").unwrap();
        editor.update(cx, |e, cx| e.toggle_callout_fold(callout_start, cx));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let card = &layout.callout_boxes[0];
            assert!(!card.folded);
            assert!(layout.lines[card.first + 1].height > Pixels::ZERO);
        });

        // In-card editing: caret inside body keeps the card rendered
        let body_pos = src.find("body line").unwrap();
        caret_to(&editor, body_pos, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            assert_eq!(layout.callout_boxes.len(), 1);
        });

        // Updating color and icon rewrites the header with canonical `color=` / `icon=`
        assert!(editor.update(cx, |e, cx| {
            e.update_callout(
                callout_start,
                CalloutUpdate {
                    color: Some(Some(CalloutColor::Purple)),
                    icon: Some(Some("✨".to_owned())),
                    fold: Some(CalloutFold::Expanded),
                    ..Default::default()
                },
                cx,
            )
        }));
        assert!(
            text(&editor, cx).contains("> [!tip|color=purple icon=✨]+ Title"),
            "{}",
            text(&editor, cx)
        );

        // IME composition on either the header or a body line keeps all lines inside one card
        let cur = text(&editor, cx);
        let title_at = cur.find("Title").unwrap();
        editor.update(cx, |e, cx| {
            e.marked_range = Some(title_at..title_at + 2);
            e.version += 1;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            assert_eq!(layout.callout_boxes.len(), 1);
            let card = &layout.callout_boxes[0];
            assert_eq!(card.last, card.first + 1);
            assert!(
                layout.lines[card.first]
                    .display
                    .as_ref()
                    .unwrap()
                    .block
                    .callout
                    .is_some()
            );
            assert!(layout.lines[card.first].x > Pixels::ZERO);
        });
    }

    #[gpui::test]
    fn format_shortcuts_wrap_the_selection(cx: &mut TestAppContext) {
        for (action, expected) in [
            (0, "**hello** world"),
            (1, "*hello* world"),
            (2, "~~hello~~ world"),
            (3, "`hello` world"),
            (4, "[hello](url) world"),
        ] {
            let (editor, cx) = setup("hello world", cx);
            editor.update(cx, |e, cx| e.select_range(0..5, cx));
            match action {
                0 => cx.dispatch_action(FormatBold),
                1 => cx.dispatch_action(FormatItalic),
                2 => cx.dispatch_action(FormatStrike),
                3 => cx.dispatch_action(FormatCode),
                _ => cx.dispatch_action(FormatLink),
            }
            assert_eq!(text(&editor, cx), expected);
            // one undo step
            cx.dispatch_action(Undo);
            assert_eq!(text(&editor, cx), "hello world");
        }
    }

    #[gpui::test]
    fn block_control_click_requires_a_visible_target_and_release_over_it(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("Before\n\n```rust\nlet x = 1;\n```\n", cx);
        caret_to(&editor, 0, cx);
        redraw(cx);
        let (button, outside) = editor.read_with(cx, |e, _| {
            let bounds = e.last_bounds.unwrap();
            let layout = e.layout.as_ref().unwrap();
            let copy = layout.copy_button_bounds(&layout.code_boxes[0], bounds.size.width);
            (
                bounds.origin + copy.center(),
                bounds.origin + point(px(8.0), px(5.0)),
            )
        });
        let modifiers = gpui::Modifiers::none();

        cx.simulate_mouse_down(button, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(button, MouseButton::Left, modifiers);
        assert!(cx.read_from_clipboard().is_none());

        cx.simulate_mouse_move(button, None, modifiers);
        redraw(cx);
        let selection = editor.read_with(cx, |e, _| e.doc.selection());
        assert!(editor.read_with(cx, |e, _| matches!(
            e.hovered_control,
            Some(BlockAction::Copy(_))
        )));

        cx.simulate_mouse_down(button, MouseButton::Left, modifiers);
        assert!(cx.read_from_clipboard().is_none());
        cx.simulate_mouse_move(outside, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(outside, MouseButton::Left, modifiers);
        assert!(cx.read_from_clipboard().is_none());

        cx.simulate_mouse_move(button, None, modifiers);
        redraw(cx);
        cx.simulate_mouse_down(button, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(button, MouseButton::Left, modifiers);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("let x = 1;")
        );
        assert_eq!(editor.read_with(cx, |e, _| e.doc.selection()), selection);
    }

    #[gpui::test]
    fn copy_control_stays_visible_when_clicking_into_code(cx: &mut TestAppContext) {
        let source = "Before\n\n```rust\nlet x = 1;\n```";
        let (editor, cx) = setup_live(source, cx);
        caret_to(&editor, 0, cx);
        let mouse = editor.read_with(cx, |e, _| {
            e.last_bounds.unwrap().origin
                + e.layout
                    .as_ref()
                    .unwrap()
                    .position_for_index(source.find("let x").unwrap())
                + point(px(3.0), px(4.0))
        });
        let modifiers = gpui::Modifiers::none();
        cx.simulate_mouse_move(mouse, None, modifiers);
        redraw(cx);
        let copy_bounds = |e: &Editor| {
            e.block_controls
                .iter()
                .find(|button| matches!(button.action, BlockAction::Copy(_)))
                .map(|button| button.bounds)
        };
        let before = editor.read_with(cx, |e, _| copy_bounds(e)).unwrap();
        cx.simulate_mouse_down(mouse, MouseButton::Left, modifiers);
        redraw(cx);
        assert_eq!(editor.read_with(cx, |e, _| copy_bounds(e)), Some(before));
        cx.simulate_mouse_up(mouse, MouseButton::Left, modifiers);
        redraw(cx);
        assert_eq!(editor.read_with(cx, |e, _| copy_bounds(e)), Some(before));
    }

    #[gpui::test]
    fn the_copy_button_copies_the_code_without_its_fences(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\n\n```rust\nlet x = 1;\n\n  y\n```\n\n~~~\n~~~\n\nb", cx);
        caret_to(&editor, 0, cx);
        let width = px(600.0);
        let (button, boxes) = editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            // the empty block `~~~ ~~~` has a box too, but nothing to copy
            (
                layout.code_boxes[0].copy_button(width),
                layout.code_boxes.len(),
            )
        });
        assert_eq!(boxes, 2);
        // a click beside the button, or outside any box, copies nothing
        let outside = point(button.origin.x - px(40.0), button.origin.y + px(2.0));
        assert!(!editor.update(cx, |e, cx| e.copy_code_at(outside, width, cx)));
        assert!(!editor.update(cx, |e, cx| e.copy_code_at(
            point(px(5.0), px(0.0)),
            width,
            cx
        )));
        assert!(cx.read_from_clipboard().is_none());
        // on the button: the code lines only, as written
        let inside = button.center();
        assert!(editor.update(cx, |e, cx| e.copy_code_at(inside, width, cx)));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("let x = 1;\n\n  y")
        );
        // the tick shows, then goes by itself
        editor.read_with(cx, |e, _| assert!(e.copied_code.is_some()));
        cx.executor().advance_clock(COPIED_TICK * 2);
        cx.run_until_parked();
        editor.read_with(cx, |e, _| assert!(e.copied_code.is_none()));
        // the empty block has nothing to copy
        let empty = editor.read_with(cx, |e, _| {
            e.layout.as_ref().unwrap().code_boxes[1].copy_button(width)
        });
        assert!(!editor.update(cx, |e, cx| e.copy_code_at(empty.center(), width, cx)));
    }

    #[gpui::test]
    fn code_blocks_with_nothing_between_them_are_two_boxes(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(
            "a\n\n```rust\nfn main\n```\n```c++\nvoid main(void)\n```\n\nb",
            cx,
        );
        caret_to(&editor, 0, cx);
        settle(cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            assert_eq!(layout.code_boxes.len(), 2);
            assert!(layout.code_boxes[0].bottom <= layout.code_boxes[1].top);
        });
    }

    #[gpui::test]
    fn code_boxes_follow_the_blocks_and_their_margins(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\n\n```\nx\n```\n\nb", cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            assert_eq!(layout.code_boxes.len(), 1);
            let b = &layout.code_boxes[0];
            assert_eq!((b.first, b.last), (2, 4));
            // the box is inset by the margin the block's first and last line carry
            let (first, last) = (&layout.lines[2], &layout.lines[4]);
            assert!(b.top > first.y && b.bottom < last.y + last.height);
            assert_eq!(b.label, None);
            assert!(
                layout
                    .code_box_at(point(px(10.0), b.top + px(1.0)), px(600.0))
                    .is_some()
            );
            assert!(
                layout
                    .code_box_at(point(px(10.0), b.top - px(1.0)), px(600.0))
                    .is_none()
            );
        });
    }

    #[gpui::test]
    fn code_block_text_is_never_hidden_or_restyled(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("```\n**x**\n```", cx);
        assert_eq!(shown(&editor, cx), ["```", "**x**", "```"]);
        caret_to(&editor, 6, cx);
        assert_eq!(shown(&editor, cx), ["```", "**x**", "```"]);
    }

    #[gpui::test]
    fn hit_testing_uses_the_line_offset(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("- a\n  - b\n\nplain", cx);
        caret_to(&editor, 11, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let line = &layout.lines[1];
            let at = gpui::point(line.x, line.y + line.line_height * 0.5);
            let index = layout.index_for_position(at);
            assert!(index >= line.start && index <= line.start + line.len);
            assert!(layout.position_for_index(line.start + 4).x >= line.x);
        });
    }

    #[gpui::test]
    fn enter_continues_a_list_through_the_action(cx: &mut TestAppContext) {
        let (editor, cx) = setup("- a", cx);
        cx.dispatch_action(DocEnd);
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "- a\n- ");
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "- a\n");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "- a\n- ");
    }

    #[gpui::test]
    fn tab_and_shift_tab_on_a_list_line(cx: &mut TestAppContext) {
        let (editor, cx) = setup("- a", cx);
        cx.dispatch_action(Tab);
        assert_eq!(text(&editor, cx), "    - a");
        cx.dispatch_action(OutdentLine);
        assert_eq!(text(&editor, cx), "- a");
        cx.dispatch_action(OutdentLine);
        assert_eq!(text(&editor, cx), "- a", "nothing left to outdent");
    }

    #[gpui::test]
    fn tab_on_a_plain_line_inserts_spaces_and_shift_tab_does_nothing(cx: &mut TestAppContext) {
        let (editor, cx) = setup("x", cx);
        cx.dispatch_action(Tab);
        assert_eq!(text(&editor, cx), "    x");
        cx.dispatch_action(OutdentLine);
        assert_eq!(text(&editor, cx), "    x");
    }

    #[gpui::test]
    fn tab_over_several_list_lines(cx: &mut TestAppContext) {
        let (editor, cx) = setup("- a\n- b\n- c", cx);
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Tab);
        assert_eq!(text(&editor, cx), "    - a\n    - b\n    - c");
    }

    #[gpui::test]
    fn source_mode_selection_tab_and_shift_tab_indent_lines(cx: &mut TestAppContext) {
        let (editor, cx) = setup("alpha\nbeta", cx);
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Tab);
        assert_eq!(text(&editor, cx), "    alpha\n    beta");
        cx.dispatch_action(OutdentLine);
        assert_eq!(text(&editor, cx), "alpha\nbeta");
    }

    #[gpui::test]
    fn block_rendering_never_modifies_the_note(cx: &mut TestAppContext) {
        let original = [
            &[0xEF, 0xBB, 0xBF][..],
            b"- a\r\n> q\r\n\r\n```\r\nc\r\n```\r\n\r\n---\r\n",
        ]
        .concat();
        cx.update(init);
        let doc = Document::from_bytes(&original).unwrap();
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(doc, cx));
        cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
        for live in [true, false, true] {
            editor.update(cx, |e, cx| e.set_live(live, cx));
            redraw(cx);
            for _ in 0..8 {
                cx.dispatch_action(Down);
            }
            cx.dispatch_action(SelectAll);
            cx.dispatch_action(DocStart);
            for _ in 0..8 {
                cx.dispatch_action(Right);
            }
        }
        editor.read_with(cx, |e, _| {
            assert!(!e.doc().is_modified());
            assert_eq!(e.doc().to_bytes(), original);
        });
    }

    #[gpui::test]
    fn a_long_note_with_blocks_still_shapes_only_the_screen(cx: &mut TestAppContext) {
        let long: String = (0..3000).map(|i| format!("- item **{i}**\n")).collect();
        let (editor, cx) = setup_live(&long, cx);
        let (shaped, total) = editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            (
                lines.iter().filter(|l| l.shaped.is_some()).count(),
                lines.len(),
            )
        });
        assert_eq!(total, 3001);
        assert!(
            shaped > 0 && shaped < total / 4,
            "shaped {shaped} of {total}"
        );
    }

    const TABLE: &str = "intro\n\n| a | b |\n|---|---|\n| 1 | 2 |";

    #[gpui::test]
    fn table_rows_stay_cells_while_the_caret_is_in_them(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            assert_eq!(lines[2].cells.len(), 2);
            assert_eq!(lines[4].cells.len(), 2);
            assert!(lines[3].cells.is_empty() && lines[3].table.is_some());
        });
        // the row holding the caret is edited in place: it keeps its cells
        caret_to(&editor, 30, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            assert_eq!(lines[4].cells.len(), 2);
            assert_eq!(lines[2].cells.len(), 2);
        });
    }

    #[gpui::test]
    fn the_caret_sits_inside_its_cell(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        // before and after the `2` (33..34) in the last row
        caret_to(&editor, 33, cx);
        let (a, b) = editor.read_with(cx, |e, _| {
            let l = e.layout.as_ref().unwrap();
            (l.position_for_index(33), l.position_for_index(34))
        });
        assert!(b.x > a.x && a.y == b.y);
        let columns = editor.read_with(cx, |e, _| {
            e.layout.as_ref().unwrap().lines[4]
                .table
                .as_ref()
                .unwrap()
                .columns
                .clone()
        });
        assert!(a.x >= columns[0], "caret is in the second column");
    }

    #[gpui::test]
    fn left_and_right_jump_between_cells(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 9, cx); // in the header: cells are 9..10 and 13..14
        cx.dispatch_action(Right);
        redraw(cx);
        assert_eq!(selection_of(&editor, cx).head, 10);
        cx.dispatch_action(Right);
        redraw(cx);
        assert_eq!(
            selection_of(&editor, cx).head,
            13,
            "over ` | ` to the next cell"
        );
        cx.dispatch_action(Left);
        redraw(cx);
        assert_eq!(selection_of(&editor, cx).head, 10);
    }

    #[gpui::test]
    fn arrows_move_between_table_rows_and_skip_the_delimiter(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 9, cx); // in the header cell `a`
        editor.read_with(cx, |e, _| {
            let l = e.layout.as_ref().unwrap();
            let x = l.position_for_index(9).x;
            let below = l.index_below(9, x, TABLE.len());
            // the last row starts at 27; the delimiter row (14..23) is skipped
            assert!(below >= 27, "got {below}");
            let back = l.index_above(below, l.position_for_index(below).x);
            assert!((8..=11).contains(&back), "got {back}");
        });
    }

    #[gpui::test]
    fn selecting_across_cells_highlights_them(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let l = e.layout.as_ref().unwrap();
            assert!(l.selection_rects(8, TABLE.len(), gpui::px(500.0)).len() >= 3);
        });
    }

    #[gpui::test]
    fn delimiter_row_takes_no_space(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            assert_eq!(lines[3].height, gpui::px(0.0));
            assert_eq!(lines[3].y, lines[4].y);
        });
    }

    #[gpui::test]
    fn table_handles_drag_and_target_their_own_table(cx: &mut TestAppContext) {
        let original = "Intro\n\n| A | B |\n| --- | ---: |\n| 1 | 2 |\n| 3 | 4 |";
        let (editor, cx) = setup_live(original, cx);
        let (row, row_end, column, column_end) = editor.read_with(cx, |e, _| {
            let bounds = e.last_bounds.unwrap();
            let table = &e.layout.as_ref().unwrap().table_boxes[0];
            let (top, bottom) = table.rows[1];
            assert_eq!(
                table.handle_at(point(px(-10.0), table.top() + px(1.0))),
                None
            );
            (
                bounds.origin + point(px(-10.0), (top + bottom) / 2.0),
                bounds.origin + point(px(-10.0), table.bottom() - px(1.0)),
                bounds.origin + point(table.columns[0].1 / 2.0, table.band_top + px(5.0)),
                bounds.origin + point(table.right() - px(1.0), table.band_top + px(5.0)),
            )
        });
        let modifiers = gpui::Modifiers::none();
        cx.simulate_mouse_down(row, MouseButton::Left, modifiers);
        cx.simulate_mouse_move(row_end, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(row_end, MouseButton::Left, modifiers);
        assert_eq!(
            text(&editor, cx),
            "Intro\n\n| A | B |\n| --- | ---: |\n| 3 | 4 |\n| 1 | 2 |"
        );
        cx.dispatch_action(Undo);
        redraw(cx);
        cx.simulate_mouse_down(column, MouseButton::Left, modifiers);
        cx.simulate_mouse_move(column_end, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(column_end, MouseButton::Left, modifiers);
        assert_eq!(
            text(&editor, cx),
            "Intro\n\n| B | A |\n| ---: | --- |\n| 2 | 1 |\n| 4 | 3 |"
        );
        cx.dispatch_action(Undo);
        redraw(cx);
        cx.simulate_click(column, modifiers);
        let (start, handle, at) = editor
            .update(cx, |e, _| e.take_table_handle_menu())
            .unwrap();
        assert_eq!((start, handle, at), (7, TableHandle::Column(0), column));
        assert_eq!(editor.read_with(cx, |e, _| e.doc.selection().head), 0);
        editor.update(cx, |e, cx| {
            e.table_handle_op(start, handle, TableOp::DeleteColumn, cx)
        });
        assert_eq!(text(&editor, cx), "Intro\n\n| B |\n| ---: |\n| 2 |\n| 4 |");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), original);
    }

    #[gpui::test]
    fn a_table_fills_the_editor_width(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let columns = &layout.lines[2].table.as_ref().unwrap().columns;
            let total = columns.iter().fold(gpui::px(0.0), |a, w| a + *w);
            let width = e.last_bounds.unwrap().size.width;
            assert!(
                (f32::from(total) - f32::from(width)).abs() < 1.0,
                "{total:?} vs {width:?}"
            );
        });
    }

    #[gpui::test]
    fn a_wide_table_wraps_to_fit_the_editor_width(cx: &mut TestAppContext) {
        let long_cell = "word ".repeat(40);
        let wide = format!(
            "| OnCommissioningSessionEstablishmentError() | {long_cell} |\n|---|---|\n| MarkCommissioningComplete() | kIdle |"
        );
        let (editor, cx) = setup_live(&wide, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let header = &layout.lines[0];
            let columns = &header.table.as_ref().unwrap().columns;
            let total = columns.iter().fold(gpui::px(0.0), |a, w| a + *w);
            let width = e.last_bounds.unwrap().size.width;
            assert!(
                (f32::from(total) - f32::from(width)).abs() < 1.0,
                "{total:?} vs {width:?}"
            );
            assert!(
                header.height > header.line_height * 1.5,
                "expected wrapped header row to grow vertically, got {:?}",
                header.height
            );
        });
    }

    #[gpui::test]
    fn tab_jumps_between_cells_and_never_inserts_text(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 9, cx); // header cell `a`
        for expected in [13, 29, 33] {
            // header `b`, then the next row (skipping the delimiter), then its second cell
            cx.dispatch_action(Tab);
            redraw(cx);
            assert_eq!(selection_of(&editor, cx).head, expected);
        }
        // at the last cell Tab adds a row (the table is written out in full, as after any
        // structural edit) and the caret goes to its first cell
        assert_eq!(text_of(&editor, cx), TABLE);
        cx.dispatch_action(Tab);
        redraw(cx);
        assert_eq!(
            text_of(&editor, cx),
            "intro\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n|  |  |"
        );
        assert_eq!(selection_of(&editor, cx).head, 42);
        // Shift+Tab goes back through the cells
        cx.dispatch_action(OutdentLine);
        redraw(cx);
        assert_eq!(selection_of(&editor, cx).head, 37);
        cx.dispatch_action(OutdentLine);
        redraw(cx);
        assert_eq!(selection_of(&editor, cx).head, 33);
        // one undo takes the new row (and the tidying of the table) back
        cx.dispatch_action(Undo);
        assert_eq!(text_of(&editor, cx), TABLE);
    }

    #[gpui::test]
    fn clicking_a_cell_places_the_caret_in_its_source(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let line = &layout.lines[4];
            let columns = &line.table.as_ref().unwrap().columns;
            // a point inside the second column of the last row: the `2` is at 33..34
            let at = gpui::point(
                columns[0] + gpui::px(1.0),
                line.y + line.pad_top + gpui::px(1.0),
            );
            let index = layout.index_for_position(at);
            assert!((33..=34).contains(&index), "got {index}");
            // a point far to the right snaps into the last cell
            let far = gpui::point(gpui::px(5000.0), at.y);
            assert!((33..=34).contains(&layout.index_for_position(far)));
        });
    }

    #[gpui::test]
    fn enter_in_a_table_goes_down_a_row_and_adds_one_at_the_end(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 9, cx); // header cell `a`
        // the first body row, same column: nothing typed
        cx.dispatch_action(Enter);
        redraw(cx);
        assert_eq!(selection_of(&editor, cx).head, 29);
        assert_eq!(text_of(&editor, cx), TABLE);
        // in the last row a new row is added below, the caret in the same column
        cx.dispatch_action(Enter);
        redraw(cx);
        assert_eq!(
            text_of(&editor, cx),
            "intro\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n|  |  |"
        );
        assert_eq!(selection_of(&editor, cx).head, 42);
        // Undo takes the row (and the tidying) back in one step
        cx.dispatch_action(Undo);
        assert_eq!(text_of(&editor, cx), TABLE);
        // outside a table Enter is still a line break
        let (editor, cx) = setup_live("a\n\n| x |\n|---|", cx);
        caret_to(&editor, 1, cx);
        cx.dispatch_action(Enter);
        assert_eq!(text_of(&editor, cx), "a\n\n\n| x |\n|---|");
    }

    #[gpui::test]
    fn a_pipe_typed_in_a_cell_is_escaped_and_elsewhere_it_is_not(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 29, cx); // before the `1`
        cx.simulate_input("|");
        assert_eq!(
            text_of(&editor, cx),
            "intro\n\n| a | b |\n|---|---|\n| \\|1 | 2 |"
        );
        // in plain text it is just a pipe
        caret_to(&editor, 0, cx);
        cx.simulate_input("|");
        assert!(text_of(&editor, cx).starts_with("|intro"));
    }

    #[gpui::test]
    fn a_table_edit_is_one_undo_step(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 29, cx);
        assert!(editor.update(cx, |e, cx| e.table_op(TableOp::InsertColumnRight, cx)));
        assert_eq!(
            text_of(&editor, cx),
            "intro\n\n| a |  | b |\n| --- | --- | --- |\n| 1 |  | 2 |"
        );
        // no table, no edit
        caret_to(&editor, 0, cx);
        assert!(!editor.update(cx, |e, cx| e.table_op(TableOp::InsertRowBelow, cx)));
        caret_to(&editor, 30, cx);
        cx.dispatch_action(Undo);
        assert_eq!(text_of(&editor, cx), TABLE);
    }

    #[gpui::test]
    fn a_right_click_in_a_cell_puts_the_caret_there_and_asks_for_the_menu(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 0, cx);
        let (inside, outside) = editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let line = &layout.lines[4];
            let columns = &line.table.as_ref().unwrap().columns;
            let origin = e.last_bounds.unwrap().origin;
            (
                origin + point(columns[0] + px(1.0), line.y + line.pad_top + px(1.0)),
                origin + point(px(5.0), px(1.0)),
            )
        });
        let right = |position| gpui::MouseDownEvent {
            button: MouseButton::Right,
            position,
            modifiers: gpui::Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        // on the intro text: no menu
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.on_right_mouse_down(&right(outside), window, cx)
            })
        });
        assert!(editor.update(cx, |e, _| e.take_table_menu()).is_none());
        // in the second column of the last row: the caret goes into that cell
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                e.on_right_mouse_down(&right(inside), window, cx)
            })
        });
        assert_eq!(editor.update(cx, |e, _| e.take_table_menu()), Some(inside));
        assert!((33..=34).contains(&selection_of(&editor, cx).head));
        assert!(editor.update(cx, |e, _| e.take_table_menu()).is_none());
    }

    #[gpui::test]
    fn ragged_and_cjk_tables_do_not_panic(cx: &mut TestAppContext) {
        let text = "x\n\n| a |\n|---|\n| 你好 | 😀 | extra |\n\n| b | c |\n|---|---|\n| 1 |\n\n| d\\|e | f |\n|---|---|\n|||";
        let (editor, cx) = setup_live(text, cx);
        caret_to(&editor, 0, cx);
        editor.read_with(cx, |e, _| {
            assert!(
                e.layout
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .any(|l| l.table.is_some())
            );
        });
        for at in [5, 20, 40, text.len()] {
            caret_to(&editor, at.min(text.len()), cx);
        }
        assert_eq!(text_of(&editor, cx), text);
    }

    #[gpui::test]
    fn table_edits_change_only_typed_bytes(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live(TABLE, cx);
        caret_to(&editor, 30, cx);
        cx.simulate_input("x");
        // the row is still shown as cells after the edit
        editor.read_with(cx, |e, _| {
            assert_eq!(e.layout.as_ref().unwrap().lines[4].cells.len(), 2);
        });
        let edited = text(&editor, cx);
        assert_eq!(edited.replacen('x', "", 1), TABLE);
        assert_eq!(edited.len(), TABLE.len() + 1);
    }

    #[gpui::test]
    fn a_huge_table_falls_back_to_source(cx: &mut TestAppContext) {
        let mut text = String::from("| a |\n|---|\n");
        text.push_str(&"| 1 |\n".repeat(300));
        let (editor, cx) = setup_live(&text, cx);
        editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            assert!(
                lines
                    .iter()
                    .all(|l| l.cells.is_empty() && l.table.is_none())
            );
        });
        assert_eq!(shown(&editor, cx), text.split('\n').collect::<Vec<_>>());
    }

    /// A 1x1 PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x64,
        0x60, 0xF8, 0x5F, 0x0F, 0x00, 0x02, 0x87, 0x01, 0x80, 0xEB, 0x47, 0xBA, 0x92, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn image_state(
        editor: &gpui::Entity<Editor>,
        source: &str,
        cx: &VisualTestContext,
    ) -> &'static str {
        editor.read_with(cx, |e, _| match e.images.borrow().get(source) {
            None => "none",
            Some(image::ImageState::Loading) => "loading",
            Some(image::ImageState::Ready { .. }) => "ready",
            Some(image::ImageState::Failed) => "failed",
        })
    }

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            redraw(cx);
        }
    }

    #[gpui::test]
    fn a_missing_image_shows_the_alt_text_placeholder(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (editor, cx) = setup_live("![diagram](missing.png)\n\nbelow", cx);
        editor.update(cx, |e, cx| {
            e.set_base_dir(Some(dir.path().to_path_buf()), cx)
        });
        caret_to(&editor, 25, cx);
        settle(cx);
        assert_eq!(image_state(&editor, "missing.png", cx), "failed");
        editor.read_with(cx, |e, _| {
            let line = &e.layout.as_ref().unwrap().lines[0];
            assert!(line.image.is_none());
            assert!(
                line.shaped.is_some(),
                "the alt text is shown as a placeholder"
            );
            assert_eq!(
                line.display
                    .as_ref()
                    .unwrap()
                    .block
                    .image
                    .as_ref()
                    .unwrap()
                    .alt,
                "diagram"
            );
            assert!(line.height < line.line_height * 2.0);
        });
    }

    #[gpui::test]
    fn a_web_image_is_never_loaded(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (editor, cx) = setup_live("![x](http://example.com/a.png)\n\nbelow", cx);
        editor.update(cx, |e, cx| {
            e.set_base_dir(Some(dir.path().to_path_buf()), cx)
        });
        caret_to(&editor, 32, cx);
        // it fails at once, without waiting for any load
        assert_eq!(
            image_state(&editor, "http://example.com/a.png", cx),
            "failed"
        );
        editor.read_with(cx, |e, _| {
            assert!(e.layout.as_ref().unwrap().lines[0].image.is_none());
        });
    }

    #[gpui::test]
    fn a_real_png_gets_drawn_at_a_fitted_size(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("p.png"), PNG).unwrap();
        let (editor, cx) = setup_live("![p](p.png)\n\nbelow", cx);
        editor.update(cx, |e, cx| {
            e.set_base_dir(Some(dir.path().to_path_buf()), cx)
        });
        caret_to(&editor, 13, cx);
        settle(cx);
        assert_eq!(image_state(&editor, "p.png", cx), "ready");
        editor.read_with(cx, |e, _| {
            let line = &e.layout.as_ref().unwrap().lines[0];
            let slot = line.image.as_ref().expect("the image is laid out");
            assert!(slot.width > Pixels::ZERO && slot.height > Pixels::ZERO);
            assert!(slot.height <= line.height);
        });
    }

    #[gpui::test]
    fn a_double_click_on_a_drawn_picture_asks_to_show_it_larger(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("p.png"), PNG).unwrap();
        let (editor, cx) = setup_live("![a picture](p.png)\n\nbelow", cx);
        editor.update(cx, |e, cx| {
            e.set_base_dir(Some(dir.path().to_path_buf()), cx)
        });
        caret_to(&editor, 22, cx);
        settle(cx);
        let inside = editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let line = &layout.lines[0];
            let slot = line.image.as_ref().expect("the picture is drawn");
            let top = line.y + line.pad_top;
            let middle = point(
                line.x + px(image::INSET) + slot.width * 0.5,
                top + slot.height * 0.5,
            );
            assert_eq!(layout.image_at(middle), Some(0));
            // the inset is empty space, not the picture
            assert_eq!(layout.image_at(point(line.x, top)), None);
            // beside it, or below it, is not the picture
            assert_eq!(
                layout.image_at(point(line.x + px(image::INSET) + slot.width + px(5.0), top)),
                None
            );
            assert_eq!(
                layout.image_at(point(line.x, top + slot.height + px(5.0))),
                None
            );
            middle
        });
        // the caret on the picture's line does not turn it back into Markdown
        caret_to(&editor, 3, cx);
        settle(cx);
        assert!(editor.read_with(cx, |e, _| {
            e.layout.as_ref().unwrap().lines[0].image.is_some()
        }));
        assert!(editor.update(cx, |e, cx| e.enlarge_picture_at_local(inside, cx)));
        let shown = editor
            .update(cx, |e, _| e.take_enlarged())
            .expect("a picture to show");
        // its natural size in logical pixels (the test window scales), and its alt text
        assert!(shown.size.0 > 0.0 && shown.size.0 == shown.size.1);
        assert_eq!(shown.alt, "a picture");
        assert!(editor.update(cx, |e, _| e.take_enlarged()).is_none());
        // nowhere near a picture: nothing to show
        assert!(!editor.update(cx, |e, cx| {
            e.enlarge_picture_at_local(point(px(500.0), px(500.0)), cx)
        }));
    }

    #[gpui::test]
    fn a_picture_stays_a_picture_when_selected_and_the_keys_act_on_it_whole(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = setup_live("![p](p.png)\n\nbelow", cx);
        // a click can land anywhere in the hidden Markdown: the caret stands at the line's start
        caret_to(&editor, 5, cx);
        editor.update(cx, |e, _| e.snap_to_picture());
        assert_eq!(selection_of(&editor, cx).head, 0);
        assert_eq!(shown(&editor, cx)[0], "");
        assert!(editor.read_with(cx, |e, _| e.picture_line()).is_some());
        // Right goes to the next line, and Left comes back to the end of the one before
        cx.dispatch_action(Right);
        assert_eq!(selection_of(&editor, cx).head, 12);
        assert!(editor.read_with(cx, |e, _| e.picture_line()).is_none());
        // Enter opens the next line and nothing else
        caret_to(&editor, 0, cx);
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "![p](p.png)\n\n\nbelow");
        assert_eq!(selection_of(&editor, cx).head, 12);
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "![p](p.png)\n\nbelow");
        // typing starts on a new line below the picture
        caret_to(&editor, 0, cx);
        cx.simulate_input("x");
        assert_eq!(text(&editor, cx), "![p](p.png)\nx\n\nbelow");
        // Backspace removes the whole picture and keeps the (empty) line
        caret_to(&editor, 0, cx);
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "\nx\n\nbelow");
        assert_eq!(selection_of(&editor, cx).head, 0);
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "![p](p.png)\nx\n\nbelow");
        // Delete does the same, and with a selection nothing special happens
        caret_to(&editor, 0, cx);
        cx.dispatch_action(Delete);
        assert_eq!(text(&editor, cx), "\nx\n\nbelow");
    }

    #[gpui::test]
    fn an_image_inside_text_stays_text(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("see ![a](b.png)\n\nx", cx);
        caret_to(&editor, 17, cx);
        assert_eq!(shown(&editor, cx)[0], "see a");
        assert_eq!(image_state(&editor, "b.png", cx), "none");
        editor.read_with(cx, |e, _| {
            assert!(e.layout.as_ref().unwrap().lines[0].image.is_none());
        });
    }

    #[gpui::test]
    fn the_image_line_with_the_caret_stays_a_picture_and_no_caret_is_drawn(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = setup_live("![a](b.png)\n\nx", cx);
        caret_to(&editor, 3, cx);
        // no Markdown: the line shows nothing as text (the picture, or its alt text while it
        // is not there, is drawn by the layout), and the picture is the selected thing
        assert_eq!(shown(&editor, cx)[0], "");
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            assert_eq!(layout.picture_line_index(3), Some(0));
            assert!(
                layout.lines[0]
                    .display
                    .as_ref()
                    .unwrap()
                    .block
                    .image
                    .is_some()
            );
        });
        // the line below is not a picture
        caret_to(&editor, 14, cx);
        editor.read_with(cx, |e, _| {
            assert_eq!(e.layout.as_ref().unwrap().picture_line_index(14), None);
        });
    }

    #[gpui::test]
    fn typing_backspace_and_undo(cx: &mut TestAppContext) {
        let (editor, cx) = setup("", cx);
        cx.simulate_input("ab");
        assert_eq!(text(&editor, cx), "ab");
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "a");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "ab");
        cx.dispatch_action(Redo);
        assert_eq!(text(&editor, cx), "a");
    }

    #[gpui::test]
    fn changed_is_emitted_for_edits_not_moves(cx: &mut TestAppContext) {
        let (editor, cx) = setup("abc", cx);
        let changes = Rc::new(Cell::new(0));
        let seen = changes.clone();
        cx.update(|_, cx| {
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if matches!(event, EditorEvent::Changed { .. }) {
                    seen.set(seen.get() + 1);
                }
            })
            .detach();
        });
        cx.dispatch_action(DocEnd);
        cx.dispatch_action(Left);
        cx.dispatch_action(SelectAll);
        assert_eq!(changes.get(), 0);
        cx.dispatch_action(Backspace);
        assert_eq!(changes.get(), 1);
        assert_eq!(text(&editor, cx), "");
    }

    #[gpui::test]
    fn copy_cut_and_paste(cx: &mut TestAppContext) {
        let (editor, cx) = setup("hello", cx);
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Copy);
        cx.dispatch_action(DocEnd);
        cx.dispatch_action(Paste);
        assert_eq!(text(&editor, cx), "hellohello");
        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Cut);
        assert_eq!(text(&editor, cx), "");
        cx.dispatch_action(Paste);
        assert_eq!(text(&editor, cx), "hellohello");
    }

    #[gpui::test]
    fn a_pasted_picture_is_handed_to_the_owner_but_text_wins(cx: &mut TestAppContext) {
        use diana_core::attachment::ImageSource;
        let (editor, cx) = setup("x", cx);
        let picture = gpui::Image::from_bytes(gpui::ImageFormat::Jpeg, vec![1, 2, 3]);
        cx.write_to_clipboard(ClipboardItem::new_image(&picture));
        cx.dispatch_action(Paste);
        let taken = editor.update(cx, |e, _| e.take_images());
        assert_eq!(
            taken,
            [ImageSource::Bytes {
                extension: "jpg".to_owned(),
                bytes: vec![1, 2, 3]
            }]
        );
        assert_eq!(text(&editor, cx), "x", "nothing was typed");
        assert!(editor.update(cx, |e, _| e.take_images()).is_empty());
        // words and a picture together: the words are pasted, the picture is not asked for
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![
                ClipboardEntry::String(gpui::ClipboardString::new("words".to_owned())),
                ClipboardEntry::Image(picture),
            ],
        });
        cx.dispatch_action(Paste);
        assert_eq!(text(&editor, cx), "wordsx");
        assert!(editor.update(cx, |e, _| e.take_images()).is_empty());
    }

    #[gpui::test]
    fn dropped_files_ask_for_storing_and_directories_are_ignored(cx: &mut TestAppContext) {
        use diana_core::attachment::ImageSource;
        let (editor, cx) = setup("abc", cx);
        let dir = tempfile::tempdir().unwrap();
        let files = ExternalPaths(
            [
                std::path::PathBuf::from("a.png"),
                std::path::PathBuf::from("notes.txt"),
                dir.path().to_path_buf(),
                std::path::PathBuf::from("b.JPG"),
            ]
            .into_iter()
            .collect(),
        );
        cx.update(|window, cx| editor.update(cx, |e, cx| e.drop_files(&files, window, cx)));
        let taken = editor.update(cx, |e, _| e.take_images());
        assert_eq!(
            taken,
            [
                ImageSource::File("a.png".into()),
                ImageSource::File("notes.txt".into()),
                ImageSource::File("b.JPG".into())
            ]
        );
        let only_dir = ExternalPaths([dir.path().to_path_buf()].into_iter().collect());
        cx.update(|window, cx| editor.update(cx, |e, cx| e.drop_files(&only_dir, window, cx)));
        assert!(editor.update(cx, |e, _| e.take_images()).is_empty());
    }

    #[gpui::test]
    fn pasted_crlf_is_normalized(cx: &mut TestAppContext) {
        let (editor, cx) = setup("", cx);
        cx.write_to_clipboard(ClipboardItem::new_string(
            "a
b"
            .to_owned(),
        ));
        cx.dispatch_action(Paste);
        assert_eq!(
            text(&editor, cx),
            "a
b"
        );
    }

    #[gpui::test]
    fn ime_composition_is_one_undo_step(cx: &mut TestAppContext) {
        let (editor, cx) = setup("", cx);
        editor.update_in(cx, |e, window, cx| {
            e.replace_and_mark_text_in_range(None, "n", None, window, cx);
            e.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            assert!(e.marked_text_range(window, cx).is_some());
            e.replace_text_in_range(None, "你", window, cx);
            assert!(e.marked_text_range(window, cx).is_none());
        });
        assert_eq!(text(&editor, cx), "你");
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "");
    }

    #[gpui::test]
    fn a_long_note_shapes_only_the_lines_near_the_screen(cx: &mut TestAppContext) {
        let long: String = (0..3000)
            .map(|i| {
                format!(
                    "line {i}
"
                )
            })
            .collect();
        let (editor, cx) = setup(&long, cx);
        let (shaped, total) = editor.read_with(cx, |e, _| {
            let lines = &e.layout.as_ref().unwrap().lines;
            (
                lines.iter().filter(|l| l.shaped.is_some()).count(),
                lines.len(),
            )
        });
        assert_eq!(total, 3001);
        assert!(
            shaped > 0,
            "the caret line and the top of the note are shaped"
        );
        assert!(shaped < total / 4, "shaped {shaped} of {total} lines");
    }

    #[gpui::test]
    fn utf16_ranges_cover_emoji(cx: &mut TestAppContext) {
        let (editor, cx) = setup("a😀b", cx);
        editor.update_in(cx, |e, window, cx| {
            let mut actual = None;
            // UTF-16 units 1..3 are the emoji
            let got = e.text_for_range(1..3, &mut actual, window, cx);
            assert_eq!(got.as_deref(), Some("😀"));
            assert_eq!(actual, Some(1..3));
        });
    }

    fn record_events(
        editor: &gpui::Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> Rc<RefCell<Vec<EditorEvent>>> {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        cx.update(|_, cx| {
            cx.subscribe(editor, move |_, e: &EditorEvent, _| {
                sink.borrow_mut().push(*e)
            })
            .detach();
        });
        seen
    }

    fn slash_query(editor: &gpui::Entity<Editor>, cx: &VisualTestContext) -> Option<String> {
        editor.read_with(cx, |e, _| e.slash().map(|t| t.query.clone()))
    }

    fn slash_events(seen: &Rc<RefCell<Vec<EditorEvent>>>) -> usize {
        seen.borrow()
            .iter()
            .filter(|e| **e == EditorEvent::Slash)
            .count()
    }

    #[gpui::test]
    fn typing_a_slash_opens_the_menu_and_more_typing_filters_it(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("intro\n\n", cx);
        cx.dispatch_action(DocEnd);
        let seen = record_events(&editor, cx);
        cx.simulate_input("/");
        assert_eq!(slash_query(&editor, cx).as_deref(), Some(""));
        cx.simulate_input("ta");
        assert_eq!(slash_query(&editor, cx).as_deref(), Some("ta"));
        assert_eq!(slash_events(&seen), 3);
        // a query nothing matches closes it, and Enter is a plain newline again
        cx.simulate_input("zz");
        assert_eq!(slash_query(&editor, cx), None);
        cx.dispatch_action(Enter);
        assert_eq!(text(&editor, cx), "intro\n\n/tazz\n");
    }

    #[gpui::test]
    fn moving_the_caret_away_or_deleting_the_slash_closes_the_menu(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\n", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("/h");
        assert!(slash_query(&editor, cx).is_some());
        cx.dispatch_action(Left);
        cx.dispatch_action(Left);
        assert_eq!(slash_query(&editor, cx), None);
        cx.dispatch_action(DocEnd);
        assert!(slash_query(&editor, cx).is_some());
        cx.dispatch_action(Backspace);
        cx.dispatch_action(Backspace);
        assert_eq!(slash_query(&editor, cx), None);
    }

    #[gpui::test]
    fn no_menu_in_source_mode_in_code_or_with_a_selection(cx: &mut TestAppContext) {
        let (editor, cx) = setup("", cx);
        cx.simulate_input("/");
        assert_eq!(slash_query(&editor, cx), None, "source mode");

        let (editor, cx) = setup_live("```\n\n```", cx);
        caret_to(&editor, 4, cx);
        cx.simulate_input("/");
        assert_eq!(slash_query(&editor, cx), None, "inside a code block");

        let (editor, cx) = setup_live("/ab", cx);
        cx.dispatch_action(SelectAll);
        assert_eq!(slash_query(&editor, cx), None, "with a selection");
    }

    #[gpui::test]
    fn an_open_menu_takes_up_down_enter_and_tab(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\nb\n", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("/");
        let seen = record_events(&editor, cx);
        let before = selection_of(&editor, cx);
        cx.dispatch_action(Up);
        cx.dispatch_action(Down);
        cx.dispatch_action(Enter);
        cx.dispatch_action(Tab);
        assert_eq!(
            *seen.borrow(),
            [
                EditorEvent::SlashKey(SlashKey::Up),
                EditorEvent::SlashKey(SlashKey::Down),
                EditorEvent::SlashKey(SlashKey::Accept),
                EditorEvent::SlashKey(SlashKey::Accept),
            ]
        );
        // nothing moved, nothing was typed
        assert_eq!(selection_of(&editor, cx), before);
        assert_eq!(text(&editor, cx), "a\nb\n/");
    }

    #[gpui::test]
    fn without_a_menu_those_keys_act_normally(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\nb", cx);
        cx.dispatch_action(DocEnd);
        let seen = record_events(&editor, cx);
        cx.dispatch_action(Up);
        assert_eq!(selection_of(&editor, cx).head, 1);
        cx.dispatch_action(Tab);
        assert_eq!(text(&editor, cx), "a    \nb");
        assert!(
            seen.borrow()
                .iter()
                .all(|e| !matches!(e, EditorEvent::SlashKey(_)))
        );
    }

    #[gpui::test]
    fn escape_closes_the_menu_for_this_slash_only(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\n", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("/h");
        cx.dispatch_action(Escape);
        assert_eq!(slash_query(&editor, cx), None);
        // more typing on the same slash does not bring it back
        cx.simulate_input("1");
        assert_eq!(slash_query(&editor, cx), None);
        // a new slash does
        cx.simulate_input(" /");
        assert_eq!(slash_query(&editor, cx).as_deref(), Some(""));
    }

    #[gpui::test]
    fn running_a_command_replaces_the_query_in_one_undo_step(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("a\n\n", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("/h2");
        assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Heading(2), cx)));
        assert_eq!(text(&editor, cx), "a\n\n## ");
        assert_eq!(slash_query(&editor, cx), None);
        assert_eq!(selection_of(&editor, cx), Selection::caret(6));
        cx.dispatch_action(Undo);
        assert_eq!(text(&editor, cx), "a\n\n/h2");
    }

    #[gpui::test]
    fn the_table_command_selects_the_first_header(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("", cx);
        cx.simulate_input("/ta");
        assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Table, cx)));
        assert!(text(&editor, cx).starts_with("| Column 1 |"));
        assert_eq!(
            selection_of(&editor, cx),
            Selection {
                anchor: 2,
                head: 10
            }
        );
    }

    #[gpui::test]
    fn the_emoji_command_only_removes_the_query(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("x ", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("/emo");
        assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Emoji, cx)));
        assert_eq!(text(&editor, cx), "x ");
        assert_eq!(selection_of(&editor, cx), Selection::caret(2));
        // with no menu open, running a command does nothing
        assert!(!editor.update(cx, |e, cx| e.run_slash(SlashAction::Emoji, cx)));
    }

    #[gpui::test]
    fn the_menu_has_an_anchor_once_painted(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("line\n", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("/");
        redraw(cx);
        editor.read_with(cx, |e, _| {
            let anchor = e.slash_anchor().expect("an anchor");
            assert!(anchor.size.height > Pixels::ZERO);
            // below the first line
            assert!(anchor.origin.y > e.last_bounds.unwrap().origin.y);
        });
    }

    #[gpui::test]
    fn block_creation_animates_across_all_styles_and_clears_on_undo_or_off(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = setup_live("above\n\nbelow", cx);
        redraw(cx);

        // Plain typing and Enter do not arm block creation animations.
        caret_to(&editor, 6, cx);
        cx.simulate_input("plain");
        cx.dispatch_action(Enter);
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
        cx.dispatch_action(Undo);
        cx.dispatch_action(Undo);

        // Every active style arms and paints cleanly across container, rule, and inline blocks.
        let actions = [
            SlashAction::CodeBlock,
            SlashAction::Table,
            SlashAction::Callout,
            SlashAction::Divider,
            SlashAction::Heading(2),
        ];
        for (i, &style) in [
            BlockAnimStyle::Clip,
            BlockAnimStyle::Spring,
            BlockAnimStyle::Wipe,
            BlockAnimStyle::Stagger,
            BlockAnimStyle::Pulse,
        ]
        .iter()
        .enumerate()
        {
            cx.update(|_, cx| cx.set_global(BlockAnim(style)));
            caret_to(&editor, 6, cx);
            cx.simulate_input("/");
            let action = actions[i % actions.len()];
            assert!(editor.update(cx, |e, cx| e.run_slash(action, cx)));
            assert_eq!(
                editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.map(|s| s.style)),
                Some(style)
            );
            // First paint renders t = 0.0, subsequent paints step smoothly without panicking.
            redraw(cx);
            redraw(cx);
            // Undo immediately cancels any in-flight creation animation.
            cx.dispatch_action(Undo);
            assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
            cx.dispatch_action(Undo);
        }

        // `Off` disables block creation animations completely.
        cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Off)));
        caret_to(&editor, 6, cx);
        cx.simulate_input("/");
        assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::CodeBlock, cx)));
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
        cx.dispatch_action(Undo);
        cx.dispatch_action(Undo);

        // Standalone image attachments arm an Image spawn, while non-image file links do not.
        cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Clip)));
        caret_to(&editor, 6, cx);
        assert!(editor.update(cx, |e, cx| {
            e.insert_attachments(&["[spec.pdf](assets/spec.pdf)".to_owned()], cx)
        }));
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_spawn.is_none()));
        cx.dispatch_action(Undo);

        caret_to(&editor, 6, cx);
        assert!(editor.update(cx, |e, cx| {
            e.insert_attachments(&["![diagram](assets/diagram.png)".to_owned()], cx)
        }));
        assert!(editor.read_with(cx, |e, _| {
            matches!(
                e.anim.borrow().block_spawn.map(|s| s.kind),
                Some(block_anim::SpawnKind::Image { line_count: 1, .. })
            )
        }));
        redraw(cx);
    }

    #[gpui::test]
    fn block_delete_animates_with_clip_and_spring_and_respects_off(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("# Top\n\nMiddle block\n\nBottom block", cx);
        redraw(cx);

        // Clip style arms a Clip delete animation and paints cleanly.
        cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Clip)));
        editor.update(cx, |e, cx| e.delete_block(1, cx));
        assert!(editor.read_with(cx, |e, _| {
            e.anim
                .borrow()
                .block_delete
                .as_ref()
                .is_some_and(|d| d.style == block_anim::DeleteStyle::Clip)
        }));
        redraw(cx);
        cx.dispatch_action(Undo);
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_delete.is_none()));
        redraw(cx);

        // Spring style arms a Spring delete animation.
        cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Spring)));
        editor.update(cx, |e, cx| e.delete_block(1, cx));
        assert!(editor.read_with(cx, |e, _| {
            e.anim
                .borrow()
                .block_delete
                .as_ref()
                .is_some_and(|d| d.style == block_anim::DeleteStyle::Spring)
        }));
        redraw(cx);
        cx.dispatch_action(Undo);
        redraw(cx);

        // Off disables block deletion animations.
        cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Off)));
        editor.update(cx, |e, cx| e.delete_block(1, cx));
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_delete.is_none()));
    }

    #[gpui::test]
    fn backspace_deletes_empty_code_block_fences_with_animation(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("Before\n\n```rust\n\n```\n\nAfter", cx);
        cx.update(|_, cx| cx.set_global(BlockAnim(BlockAnimStyle::Clip)));
        redraw(cx);

        // Backspace on the empty body line deletes both opening and closing fences together.
        let body_pos = "Before\n\n```rust\n".len();
        caret_to(&editor, body_pos, cx);
        cx.dispatch_action(Backspace);
        assert_eq!(text_of(&editor, cx), "Before\n\n\n\nAfter");
        assert!(editor.read_with(cx, |e, _| e.anim.borrow().block_delete.is_some()));
        redraw(cx);

        // Undo restores the block; Backspace on the language tag only edits the tag.
        cx.dispatch_action(Undo);
        assert_eq!(text_of(&editor, cx), "Before\n\n```rust\n\n```\n\nAfter");
        let lang_end = "Before\n\n```rust".len();
        caret_to(&editor, lang_end, cx);
        cx.dispatch_action(Backspace);
        assert_eq!(text_of(&editor, cx), "Before\n\n```rus\n\n```\n\nAfter");

        // Non-empty code block keeps its fences on Backspace.
        let (editor2, cx2) = setup_live("```\nabc\n```", cx);
        redraw(cx2);
        caret_to(&editor2, "```\na".len(), cx2);
        cx2.dispatch_action(Backspace);
        assert_eq!(text_of(&editor2, cx2), "```\nbc\n```");
    }

    #[gpui::test]
    fn code_block_keeps_its_box_during_ime_composition(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("```\nhello\n```", cx);
        // Composing on the opening fence (```c) keeps all 3 lines inside one CodeBox.
        caret_to(&editor, 3, cx);
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(None, "c", Some(1..1), window, cx);
            });
        });
        redraw(cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().expect("laid out");
            assert_eq!(layout.code_boxes.len(), 1);
            assert_eq!(
                (layout.code_boxes[0].first, layout.code_boxes[0].last),
                (0, 2)
            );
            assert_eq!(layout.lines[0].code, diana_core::display::CodeLine::Fence);
            assert_eq!(layout.lines[1].code, diana_core::display::CodeLine::Content);
            assert_eq!(layout.lines[2].code, diana_core::display::CodeLine::Fence);
        });

        // Composing on a content line inside the code block also keeps one unbroken CodeBox.
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(None, "rust", window, cx);
            });
        });
        let content_end = text(&editor, cx).find("\n```").unwrap();
        caret_to(&editor, content_end, cx);
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(None, "z", Some(1..1), window, cx);
            });
        });
        redraw(cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().expect("laid out");
            assert_eq!(layout.code_boxes.len(), 1);
            assert_eq!(
                (layout.code_boxes[0].first, layout.code_boxes[0].last),
                (0, 2)
            );
            assert_eq!(layout.lines[1].code, diana_core::display::CodeLine::Content);
        });
    }

    #[gpui::test]
    fn heading_keeps_font_size_during_ime_composition(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("# \nbody", cx);
        caret_to(&editor, 2, cx);
        redraw(cx);
        let (heading_lh, body_lh) = editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().expect("laid out");
            assert_eq!(
                layout.lines[0].display.as_deref().map(|d| d.heading),
                Some(1)
            );
            (layout.lines[0].line_height, layout.lines[1].line_height)
        });
        assert!(heading_lh > body_lh, "heading should be taller than body");

        // Start IME composition right after `# `: heading level and font metrics must stay stable.
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            });
        });
        redraw(cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().expect("laid out");
            assert_eq!(
                layout.lines[0].display.as_deref().map(|d| d.heading),
                Some(1),
                "heading level must remain 1 during IME composition"
            );
            assert_eq!(
                layout.lines[0].line_height, heading_lh,
                "heading line height must not shrink to body size during IME composition"
            );
        });
    }

    #[gpui::test]
    fn backspace_deletes_empty_callout_all_the_way(cx: &mut TestAppContext) {
        // Fresh `/callout` (`> [!tip] \n> `) is removed on a single Backspace at the empty title.
        let (editor, cx) = setup_live("Before\n\n", cx);
        cx.dispatch_action(DocEnd);
        cx.simulate_input("/callout");
        assert!(editor.update(cx, |e, cx| e.run_slash(SlashAction::Callout, cx)));
        assert_eq!(text(&editor, cx), "Before\n\n> [!tip] \n> ");
        cx.dispatch_action(Backspace);
        assert_eq!(text(&editor, cx), "Before\n\n");

        // Holding Backspace from the end of a populated callout clears body -> title -> callout.
        let (editor, cx) = setup_live("Top\n> [!tip] Hi\n> A", cx);
        cx.dispatch_action(DocEnd);
        for _ in 0..7 {
            cx.dispatch_action(Backspace);
        }
        assert_eq!(text(&editor, cx), "Top");
    }

    #[gpui::test]
    fn callout_fold_and_unfold_animate_smoothly(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("> [!tip]+ Title\n> Body line 1\n> Body line 2\n\nAfter", cx);
        redraw(cx);
        // Fold
        editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
        assert!(editor.read_with(cx, |e, _| {
            e.anim
                .borrow()
                .callout_fold
                .as_ref()
                .is_some_and(|a| a.folding)
        }));
        redraw(cx);
        redraw(cx);
        assert!(editor.read_with(cx, |e, _| {
            e.layout.as_ref().unwrap().callout_boxes[0].folded
        }));

        // Unfold
        editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
        assert!(editor.read_with(cx, |e, _| {
            e.anim
                .borrow()
                .callout_fold
                .as_ref()
                .is_some_and(|a| !a.folding)
        }));
        redraw(cx);
        redraw(cx);
        assert!(editor.read_with(cx, |e, _| {
            !e.layout.as_ref().unwrap().callout_boxes[0].folded
        }));
    }

    #[gpui::test]
    fn typing_sound_events_match_keystrokes_and_stay_silent_on_non_typing(cx: &mut TestAppContext) {
        let (editor, cx) = setup_live("", cx);
        let sounds = Rc::new(RefCell::new(Vec::<TypeSoundKind>::new()));
        let recorded = Rc::clone(&sounds);
        let _sub = cx.update(|_, cx| {
            cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
                if let EditorEvent::TypeSound(kind) = *event {
                    recorded.borrow_mut().push(kind);
                }
            })
        });

        cx.simulate_input("a");
        cx.simulate_input(" ");
        cx.dispatch_action(Enter);
        cx.dispatch_action(Tab);
        cx.dispatch_action(Backspace);
        assert_eq!(
            *sounds.borrow(),
            vec![
                TypeSoundKind::Key,
                TypeSoundKind::Space,
                TypeSoundKind::Enter,
                TypeSoundKind::Space,
                TypeSoundKind::Backspace,
            ]
        );

        // Non-typing actions stay silent.
        sounds.borrow_mut().clear();
        cx.dispatch_action(Left);
        cx.dispatch_action(Right);
        cx.dispatch_action(Undo);
        cx.dispatch_action(Redo);
        cx.dispatch_action(FormatBold);
        assert!(sounds.borrow().is_empty());

        // IME composition: growing -> Key, shrinking -> Backspace, committing -> Space.
        sounds.borrow_mut().clear();
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                use gpui::EntityInputHandler as _;
                e.replace_and_mark_text_in_range(None, "n", None, window, cx);
                e.replace_and_mark_text_in_range(None, "ni", None, window, cx);
                e.replace_and_mark_text_in_range(None, "n", None, window, cx);
                e.replace_text_in_range(None, "你", window, cx);
            });
        });
        assert_eq!(
            *sounds.borrow(),
            vec![
                TypeSoundKind::Key,
                TypeSoundKind::Key,
                TypeSoundKind::Backspace,
                TypeSoundKind::Space,
            ]
        );
    }

    #[gpui::test]
    fn callout_visual_span_and_nested_code_selection_bounds(cx: &mut TestAppContext) {
        let md = concat!(
            "> [!tip]+\n",
            "> body paragraph\n",
            ">\n",
            "> ```rust\n",
            "> fn main() {\n",
            ">     println!(\"hi\");\n",
            "> }\n",
            "> ```\n",
            "\n",
            "## Next\n",
        );
        let (editor, cx) = setup_live(md, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let callout = &layout.callout_boxes[0];
            assert!(callout.last > callout.first);

            // Header block (index 0) expands to cover the whole callout card.
            let (first, last, top, bottom) = layout.block_visual_span(0).unwrap();
            assert_eq!(first, callout.first);
            assert_eq!(last, callout.last);
            assert!(bottom >= callout.bottom);
            assert!(bottom > layout.block_boxes[0].bottom);
            assert!(layout.enclosing_callout(&layout.block_boxes[0]).is_none());

            // Child blocks inside the callout keep their own span and report their enclosing callout.
            let child = &layout.block_boxes[1];
            let (c_first, c_last, _, _) = layout.block_visual_span(child.index).unwrap();
            assert_eq!((c_first, c_last), (child.first, child.last));
            assert_eq!(
                layout.enclosing_callout(child).map(|c| c.start),
                Some(callout.start)
            );

            // Selection inside the nested code block stays within its inner text column.
            let fn_start = md.find("fn main").unwrap();
            let print_end = md.find("println").unwrap() + 7;
            let editor_w = e.last_bounds.unwrap().size.width;
            let rects = layout.selection_rects(fn_start, print_end, editor_w);
            assert!(!rects.is_empty());
            for rect in &rects {
                assert!(
                    rect.origin.x + rect.size.width < editor_w,
                    "nested code selection rect should stay inside callout/code box"
                );
            }

            // block_vertical_bounds matches the expanded callout span.
            let (win_top, win_bottom) = e.block_vertical_bounds(0).unwrap();
            let origin_y = e.last_bounds.unwrap().origin.y;
            assert_eq!(win_top, origin_y + top);
            assert_eq!(win_bottom, origin_y + bottom);
        });

        // When folded, the callout visual span shrinks to the header height.
        editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
        redraw(cx);
        redraw(cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let callout = &layout.callout_boxes[0];
            assert!(callout.folded);
            let (_, _, _, bottom) = layout.block_visual_span(0).unwrap();
            let header = &layout.lines[callout.first];
            assert_eq!(bottom, header.y + header.height);
            // Folded callouts do not accept drop-into targets.
            assert!(matches!(
                layout.hit_drop_target(callout.bottom, 3, false),
                Some(block_edit::DropTarget::TopLevel { .. })
            ));
        });

        // Unfold and verify hit_drop_target + drop_indicator distinguish inside-bottom vs outside-below.
        editor.update(cx, |e, cx| e.toggle_callout_fold(0, cx));
        redraw(cx);
        redraw(cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let callout = &layout.callout_boxes[0];
            assert!(!callout.folded);
            let metrics = BlockMetrics::new(px(15.0));
            let editor_w = e.last_bounds.unwrap().size.width;

            // Inside bottom of callout -> InsideCallout at end, indented indicator + callout highlight.
            let target_in = layout.hit_drop_target(callout.bottom - px(2.0), 3, false);
            assert_eq!(
                target_in,
                Some(block_edit::DropTarget::InsideCallout {
                    callout: 0,
                    before: 3,
                })
            );
            assert_eq!(
                layout.callout_expand_anchor(target_in.unwrap()),
                Some((callout.start, callout.last + 1))
            );
            let ind_in = layout
                .drop_indicator(target_in.unwrap(), editor_w, &metrics, Pixels::ZERO)
                .unwrap();
            assert_eq!(ind_in.highlight_callout, Some(callout.start));
            assert!(ind_in.left > Pixels::ZERO);
            assert!(ind_in.y < callout.bottom);

            // Expanded callout shifts the bottom indicator down cleanly inside the expanded pocket.
            let ind_expanded = layout
                .drop_indicator(target_in.unwrap(), editor_w, &metrics, px(24.0))
                .unwrap();
            assert!(ind_expanded.y > ind_in.y);
            assert!(ind_expanded.y < callout.bottom + px(24.0));

            // Just below callout.bottom -> TopLevel after callout, full-width indicator + no highlight.
            let target_out = layout.hit_drop_target(callout.bottom + px(4.0), 3, false);
            assert_eq!(
                target_out,
                Some(block_edit::DropTarget::TopLevel { before: 3 })
            );
            assert_eq!(layout.callout_expand_anchor(target_out.unwrap()), None);
            let ind_out = layout
                .drop_indicator(target_out.unwrap(), editor_w, &metrics, Pixels::ZERO)
                .unwrap();
            assert_eq!(ind_out.highlight_callout, None);
            assert_eq!(ind_out.left, Pixels::ZERO);
            assert!(ind_out.y > callout.bottom);

            // Dragging another callout (block 0) never targets InsideCallout.
            assert!(matches!(
                layout.hit_drop_target(callout.bottom - px(2.0), 0, false),
                Some(block_edit::DropTarget::TopLevel { .. })
            ));
        });
    }
}
