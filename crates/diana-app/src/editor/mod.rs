//! The note editor: an `Editor` entity owning a core `Document`, and a custom element that
//! shapes, paints and hit-tests the text. Editing logic itself lives in `diana-core`.

mod actions;
mod animation;
mod block_anim;
mod block_controls;
mod blocks;
mod callouts;
mod card_paint;
mod cards;
mod clipboard;
mod commands;
mod conflicts;
mod drag;
mod element;
mod events;
mod image;
mod input;
mod layout;
mod pictures;
mod pointer;
mod scroll;
mod selection;
mod style;
mod suggestions;
mod table;

pub use actions::*;
pub(crate) use animation::EditorAnim;
pub use animation::{CaretBlink, SmoothCaret};
pub use block_anim::{BlockAnim, BlockAnimStyle};
#[cfg(test)]
use clipboard::COPIED_TICK;
pub use events::{BlockMenuKey, EditorEvent, SlashKey, TableHandle, TypeSoundKind};
pub use image::Enlarged;
#[cfg(test)]
pub(crate) use pointer::{Press, hit_span, link_destination};
use selection::{click_selection, drag_selection};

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
    CanvasFrameStyle, HighlightColor, HighlightStyle, ListStyle, Palette, Typography,
    callout_colors, default_mono_font_family,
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
    motion,
    quick_insert::{self, QuickInsertConfig, QuickInsertTrigger},
    slash,
    slash::{SlashAction, SlashTrigger},
    table_edit,
    table_edit::TableOp,
};
use gpui::{
    App, Context, FocusHandle, Focusable, Global, Pixels, Point, ScrollHandle, Window, point,
    prelude::*, px,
};

use self::block_controls::{Action as BlockAction, Button as BlockButton, HoveredBlocks};
use self::layout::{DiagramView, EditorLayout, LayoutCache};
pub use self::style::BlockMetrics;
use diana_core::block_edit::{self, Block, BlockKind};

/// Whether Enter formats CJK spacing on the completed line in Live mode.
/// The app sets it (see [`init`] for the default, on).
#[derive(Clone, Copy)]
pub struct AutoSpace(pub bool);

impl Global for AutoSpace {}

#[derive(Clone, Copy)]
pub struct SmartDelete(pub bool);
impl Global for SmartDelete {}

/// Quick-insert auto-expansion and `{` completion settings.
#[derive(Clone, Copy, Default)]
pub struct QuickInsert(pub QuickInsertConfig);
impl Global for QuickInsert {}

/// Whether the active line stays gently centered in the viewport while editing (typewriter mode).
/// The app sets it (see [`init`] for the default, off).
#[derive(Clone, Copy)]
pub struct TypewriterMode(pub bool);

impl Global for TypewriterMode {}

/// Paint frames a jump keeps correcting its scroll position for, while lines near the target
/// are shaped and the estimated heights above it settle.
const ALIGN_FRAMES: u8 = 12;
/// A mouse selection in progress.
#[derive(Clone, Copy, Debug)]
struct Drag {
    origin: Selection,
    click_count: usize,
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
    /// The layout and bounds from the last paint, for hit testing, plus the document `version`
    /// that `layout` was built from.
    layout: Option<Rc<EditorLayout>>,
    layout_version: u64,
    last_bounds: Option<gpui::Bounds<Pixels>>,
    block_controls: Vec<BlockButton>,
    hovered_control: Option<BlockAction>,
    hovered_control_blocks: HoveredBlocks,
    block_control_clip: Option<gpui::Bounds<Pixels>>,
    pressed_control: Option<BlockAction>,
    /// Input-method composition range (bytes).
    marked_range: Option<Range<usize>>,
    /// 0-based line index most recently edited by typing, pending auto-spacing when the caret
    /// leaves that line (or table cell).
    auto_space_line: Option<usize>,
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
    /// Selection history pushed by [`Self::expand_selection`] and popped by
    /// [`Self::shrink_selection`]; cleared on any other caret movement or edit.
    expand_stack: Vec<Selection>,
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
    /// Active quick-insert completion trigger at the caret (`{query` or `｛query`).
    quick_insert: Option<QuickInsertTrigger>,
    /// Start offset of a quick-insert trigger dismissed with Escape.
    quick_insert_dismissed: Option<usize>,
    /// Whether the host currently has a visible quick-insert popup for `quick_insert`.
    quick_insert_active: bool,
    /// Display title of the open note (leading emoji stripped), for `{title}`.
    note_title: Option<String>,
    /// File stem of the open note (without `.md`), for `{filename}`.
    note_filename: Option<String>,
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
    /// Path of an editable canvas SVG whose "Edit" button was clicked, until the owner takes it.
    pending_edit_drawing: Option<std::path::PathBuf>,
    /// The diagram hit on the first click of a potential double-click (the first click reveals
    /// the source, so the second click uses this to open the lightbox and restore the selection).
    last_diagram_click: Option<(Instant, Enlarged, Selection)>,
    /// Where the table menu was asked for (window coordinates), until the owner has taken it.
    table_menu_at: Option<Point<Pixels>>,
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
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
            layout_version: 0,
            last_bounds: None,
            block_controls: Vec::new(),
            hovered_control: None,
            hovered_control_blocks: HoveredBlocks::default(),
            block_control_clip: None,
            pressed_control: None,
            marked_range: None,
            auto_space_line: None,
            scroll: None,
            reveal_caret: false,
            align_top: Cell::new(0),
            last_scroll_y: Pixels::ZERO,
            blink_epoch: Instant::now(),
            blink_pending: Rc::default(),
            anim: Rc::default(),
            goal_x: None,
            expand_stack: Vec::new(),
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
            quick_insert: None,
            quick_insert_dismissed: None,
            quick_insert_active: false,
            note_title: None,
            note_filename: None,
            selection_menu_sig: None,
            note_link: None,
            tag_click: None,
            incoming_images: Vec::new(),
            enlarged: None,
            pending_edit_drawing: None,
            last_diagram_click: None,
            table_menu_at: None,
        }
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

    /// The note's Markdown spans (parsed once per text version), available in both Live and
    /// Source modes for context-aware helpers such as quick insert.
    pub(crate) fn markdown_spans(&self) -> Rc<Vec<Span>> {
        let mut cache = self.spans_cache.borrow_mut();
        match cache.as_ref() {
            Some((version, spans)) if *version == self.version => spans.clone(),
            _ => {
                let spans = Rc::new(markdown::parse(self.doc.text()));
                *cache = Some((self.version, spans.clone()));
                spans
            }
        }
    }

    /// The note's Markdown spans in Live mode (parsed once per text version), `None` in
    /// Source mode.
    pub(crate) fn spans(&self) -> Option<Rc<Vec<Span>>> {
        if !self.live {
            return None;
        }
        Some(self.markdown_spans())
    }

    /// Sets the open note's display title and file stem so quick-insert tokens such as `{title}`
    /// and `{filename}` reflect the current note.
    pub fn set_note_meta(&mut self, title: Option<String>, filename: Option<String>) {
        self.note_title = title;
        self.note_filename = filename;
    }

    /// Builds a quick-insert evaluation context using the current local clock, settings, locale,
    /// and note metadata.
    pub(crate) fn quick_insert_context(&self, cx: &App) -> quick_insert::ExpandContext<'_> {
        let config = cx
            .try_global::<QuickInsert>()
            .map_or_else(QuickInsertConfig::default, |q| q.0);
        quick_insert::ExpandContext::now(
            config,
            crate::i18n::is_chinese(),
            self.note_title.as_deref(),
            self.note_filename.as_deref(),
        )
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
            self.expand_stack.clear();
            self.anim.borrow_mut().block_spawn = None;
            self.live = live;
            self.clamp_selection_to_visible();
            self.version += 1;
            self.clamp_callout_selection();
            self.refresh_slash(cx);
            cx.notify();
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

    /// A number that changes whenever the text changes (and for some display changes too), for
    /// caching what is derived from the text.
    pub fn version(&self) -> u64 {
        self.version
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
        self.expand_stack.clear();
        self.marked_range = None;
        self.auto_space_line = None;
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
        self.expand_stack.clear();
        self.sync_card_editing();
        cx.emit(EditorEvent::Changed { callout_settings });
        self.refresh_slash(cx);
        self.queue_card_metadata(cx);
        cx.notify();
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        self.moved_inner(false, cx);
    }

    pub(super) fn moved_inner(&mut self, keep_expand_stack: bool, cx: &mut Context<Self>) {
        if !keep_expand_stack {
            self.expand_stack.clear();
        }
        if self.flush_auto_space_if_left(cx) {
            return;
        }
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod gpui_tests;
