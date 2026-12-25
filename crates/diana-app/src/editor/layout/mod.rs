//! Shaping and geometry for the editor. Every hard line of the note is one entry: shaped and
//! wrapped for real when it is near the screen, only estimated otherwise.
//!
//! In Live mode a line shows a [`LineDisplay`] (markers of elements the caret is not in are
//! removed, headings are bigger, list items are indented, ...) instead of its source.
//! Everything this module takes and returns as a text offset is a *source* offset; the
//! conversion to and from the displayed text happens here.
//!
//! All coordinates are in *content* space: `(0, 0)` is the top-left of the first line.

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use diana_core::{
    card::{self, CardData, CardStyle},
    display::{CodeLine, LineBlock, LineDisplay, RunStyle, display_line_with_hints},
    markdown::{Align, Span, SpanKind, table_alignments},
};
use gpui::{
    Bounds, Font, Hsla, Pixels, Point, RenderImage, SharedString, TextRun, UnderlineStyle, Window,
    WrappedLine, point, px, size,
};

use super::image::{ImageState, ImageStore, fit};
use super::style::{
    BlockMetrics, CODE_SCALE, ListStyle, Palette, Typography, heading_line_height, heading_scale,
    run_for,
};
use super::table::{MAX_TABLE_ROWS, column_at, column_widths, fit_columns, text_x};

mod arrange;
mod boxes;
mod fill;
mod hit_test;
mod shaping;
mod skeleton;
mod tables;
mod targets;

pub(crate) use shaping::list_gutter_text;
use shaping::*;

/// A shaped line, shared between the cache and the layout (`WrappedLine` is not `Clone`).
pub type Shaped = Rc<WrappedLine>;

/// Everything about the text style that affects shaping.
#[derive(Clone)]
pub struct TextSetup {
    pub font: Font,
    pub mono_font: Font,
    pub font_size: Pixels,
    pub color: Hsla,
    pub line_height: Pixels,
    pub palette: Palette,
    pub typography: Typography,
    pub emoji_pack_key: u64,
}

impl TextSetup {
    fn key(&self, width: Pixels) -> u64 {
        let mut h = DefaultHasher::new();
        self.font.hash(&mut h);
        self.mono_font.hash(&mut h);
        f32::from(self.font_size).to_bits().hash(&mut h);
        f32::from(self.line_height).to_bits().hash(&mut h);
        f32::from(width).to_bits().hash(&mut h);
        for v in [self.color.h, self.color.s, self.color.l, self.color.a] {
            v.to_bits().hash(&mut h);
        }
        self.palette.bits().hash(&mut h);
        self.typography.bits().hash(&mut h);
        self.emoji_pack_key.hash(&mut h);
        h.finish()
    }

    /// Font size and line height of a line (headings use a tighter line height when wrapped).
    fn metrics(&self, display: Option<&LineDisplay>) -> (Pixels, Pixels) {
        let heading = display.map_or(0, |d| d.heading);
        let code = display.is_some_and(|d| d.block.code != CodeLine::None);
        if code {
            (self.font_size * CODE_SCALE, self.line_height * CODE_SCALE)
        } else if heading > 0 {
            let scale = heading_scale(heading);
            (
                self.font_size * scale,
                heading_line_height(heading, self.font_size, self.line_height),
            )
        } else {
            (self.font_size, self.line_height)
        }
    }

    pub fn block_metrics(&self) -> BlockMetrics {
        BlockMetrics::with_typography(self.font_size, &self.typography)
    }
}

struct CacheEntry {
    text: String,
    style_key: u64,
    shape_key: u64,
    line: Shaped,
}

/// Most shaped lines kept; a note with more lines starts over.
const MAX_CACHED_LINES: usize = 20_000;

/// Shaped lines kept between frames, and the last whole layout.
///
/// Shaping is the expensive part, so a layout starts out with every line only *estimated* (its
/// height guessed from its length) and lines are shaped for real when they are near the
/// viewport or hold the caret or selection. Opening a long note, changing the font, and
/// scrolling therefore cost a screenful of shaping, not the whole note.
#[derive(Default)]
pub struct LayoutCache {
    entries: HashMap<u64, CacheEntry>,
    /// Shaped bullets and numbers, by text and style.
    gutters: HashMap<u64, Shaped>,
    /// The last layout, reused while its key (text version, width, style, live state) holds.
    whole: Option<(u64, Rc<EditorLayout>)>,
}

/// One hard line of the text.
#[derive(Clone)]
pub struct LineLayout {
    /// Byte offset in the text where the line starts.
    pub start: usize,
    pub len: usize,
    /// What the line shows in Live mode; `None` shows the source as it is.
    pub display: Option<Rc<LineDisplay>>,
    /// `None` while the line is only estimated (it is far from the viewport).
    pub shaped: Option<Shaped>,
    /// The shaped bullet or number of a list item's first line.
    pub gutter: Option<Shaped>,
    /// Content-space top of the line and its height (more than one row when it wraps), the
    /// padding of a code block's first and last line included.
    pub y: Pixels,
    pub height: Pixels,
    /// Height of one row of this line (bigger for headings).
    pub line_height: Pixels,
    /// Left edge of the text: list indent, gutter and quote indent.
    pub x: Pixels,
    /// The width the text wraps at.
    pub wrap_width: Pixels,
    /// Space above the first and below the last line of a code block.
    pub pad_top: Pixels,
    outer_top: Pixels,
    pub pad_bottom: Pixels,
    /// Quote depth, code block membership and rule flag, for painting.
    pub quote: u8,
    pub code: CodeLine,
    pub rule: bool,
    /// The cells of an unrevealed table row (empty for the delimiter row and other lines).
    pub cells: Vec<CellLayout>,
    pub table: Option<TableGeom>,
    pub table_handle_band: Pixels,
    /// The picture of a line that is one image, once it is loaded.
    pub image: Option<ImageSlot>,
    /// Rendered preview shown below the closing line of a diagram/math block in `Both` mode.
    pub diagram_preview: Option<ImageSlot>,
    pub(super) diagram_start: Option<usize>,
    /// `(block_start_offset, active_view_mode)` for every line belonging to a diagram/math block.
    pub(super) diagram_block: Option<(usize, DiagramView)>,
    diagram_hidden: bool,
    /// Rendered link card on the opening line of a collapsed ` ```card ` block.
    pub card: Option<CardSlot>,
    /// True for lines inside a collapsed ` ```card ` block after its opening line.
    card_hidden: bool,
    pub(super) front_matter_hidden: bool,
    /// True when this line is a body line of a currently collapsed callout (takes no height).
    pub(super) callout_folded: bool,
}

/// One cell of a table row, shaped.
#[derive(Clone)]
pub struct CellLayout {
    pub shaped: Shaped,
    /// What the cell shows (for turning a click back into a source offset).
    pub display: Rc<LineDisplay>,
    /// Offset in the note where the cell's text starts.
    pub source_start: usize,
    /// Length of the cell's text in the note.
    pub source_len: usize,
    /// Left edge of the cell's text, relative to the table's left edge.
    pub x: Pixels,
    pub width: Pixels,
}

/// A decoded picture and the size it is drawn at.
#[derive(Clone)]
pub struct ImageSlot {
    pub data: Arc<RenderImage>,
    pub width: Pixels,
    pub height: Pixels,
    /// True for transparent vector SVGs where painting a solid drop shadow behind bare bounds
    /// would bleed grey through transparent regions.
    pub transparent_svg: bool,
    /// True when this SVG is an editable Diana canvas drawing (styled using `CanvasFrameStyle`).
    pub editable_canvas: bool,
}

/// A rendered link card on the first line of a ` ```card ` fenced block.
#[derive(Clone)]
pub struct CardSlot {
    /// Byte offset where the ` ```card ` block starts in the note.
    pub start: usize,
    pub data: CardData,
    pub style: CardStyle,
    pub fetch_state: crate::link_card::FetchState,
    pub cover: Option<crate::link_card::CardImage>,
    pub favicon: Option<crate::link_card::CardImage>,
    pub width: Pixels,
    pub height: Pixels,
}

/// Hover action buttons on the top-right corner of a rendered link card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardAction {
    Edit,
    Refresh,
    Copy,
}

const CARD_ACTION_BUTTON: f32 = 20.0;
const CARD_ACTION_GAP: f32 = 2.0;
const CARD_ACTION_PAD: f32 = 2.0;
const CARD_ACTION_BAR_WIDTH: f32 =
    CARD_ACTION_PAD * 2.0 + CARD_ACTION_BUTTON * 3.0 + CARD_ACTION_GAP * 2.0;
const CARD_ACTION_BAR_HEIGHT: f32 = BLOCK_CONTROL_SIZE;
const CARD_ACTION_BAR_INSET: f32 = BLOCK_CONTROL_INSET;

/// Content-space geometry of one rendered link card.
#[derive(Clone, Debug)]
pub struct CardBox {
    pub start: usize,
    pub line: usize,
    pub rect: Bounds<Pixels>,
}

impl CardBox {
    pub fn action_bar_rect(&self) -> Bounds<Pixels> {
        let w = px(CARD_ACTION_BAR_WIDTH);
        let h = px(CARD_ACTION_BAR_HEIGHT);
        let x = (self.rect.origin.x + self.rect.size.width - w - px(CARD_ACTION_BAR_INSET))
            .max(self.rect.origin.x);
        let y = self.rect.origin.y + px(CARD_ACTION_BAR_INSET);
        Bounds::new(point(x, y), size(w, h))
    }

    pub fn action_segments(&self) -> [(CardAction, Bounds<Pixels>); 3] {
        let bar = self.action_bar_rect();
        let pad = px(CARD_ACTION_PAD);
        let btn = px(CARD_ACTION_BUTTON);
        let step = px(CARD_ACTION_BUTTON + CARD_ACTION_GAP);
        let y = bar.origin.y + pad;
        [
            (
                CardAction::Edit,
                Bounds::new(point(bar.origin.x + pad, y), size(btn, btn)),
            ),
            (
                CardAction::Refresh,
                Bounds::new(point(bar.origin.x + pad + step, y), size(btn, btn)),
            ),
            (
                CardAction::Copy,
                Bounds::new(point(bar.origin.x + pad + step * 2.0, y), size(btn, btn)),
            ),
        ]
    }
}

/// Computes `(width, height)` for a link card based on its [`CardStyle`] and content.
pub fn card_dimensions(
    style: CardStyle,
    avail_width: Pixels,
    has_desc: bool,
    has_cover: bool,
) -> (Pixels, Pixels) {
    let w = avail_width.max(px(160.0));
    match style {
        CardStyle::Classic => {
            let h = if has_desc || has_cover { 104.0 } else { 80.0 };
            (w, px(h))
        }
        CardStyle::Compact => (w, px(44.0)),
        CardStyle::Banner => {
            let bw = w.min(px(520.0));
            let h = if has_cover { 224.0 } else { 96.0 };
            (bw, px(h))
        }
        CardStyle::Media => (w, px(88.0)),
        CardStyle::Minimal => {
            let h = if has_desc { 66.0 } else { 46.0 };
            (w, px(h))
        }
    }
}

/// What a table row needs to be drawn: the column widths of its table and its role.
#[derive(Clone)]
pub struct TableGeom {
    pub header: bool,
    pub delimiter: bool,
    pub left: Pixels,
    pub columns: Rc<Vec<Pixels>>,
}

/// The whole text, laid out at one width.
#[derive(Clone, Default)]
pub struct BlockBox {
    pub index: usize,
    pub top: Pixels,
    pub bottom: Pixels,
    pub first: usize,
    pub last: usize,
    /// True when this block is a list item (`BlockKind::List`).
    pub is_list_item: bool,
    /// 1-based list nesting depth from parsed `ListItem` spans (0 outside lists), independent of
    /// whether the caret is currently revealing the line as source.
    pub list_indent: u8,
    /// Visual left edge of this list level's content column (`0` when `list_indent == 0`).
    pub list_text_x: Pixels,
}

/// Source identity and geometry of the handles of one rendered top-level table.
pub struct TableBox {
    pub start: usize,
    pub band_top: Pixels,
    pub rows: Vec<(Pixels, Pixels)>,
    pub columns: Vec<(Pixels, Pixels)>,
}

impl TableBox {
    pub fn top(&self) -> Pixels {
        self.rows[0].0
    }

    pub fn bottom(&self) -> Pixels {
        self.rows.last().map_or(self.top(), |row| row.1)
    }

    pub fn right(&self) -> Pixels {
        self.columns.last().map_or(Pixels::ZERO, |column| column.1)
    }

    pub fn contains(&self, point: Point<Pixels>) -> bool {
        point.x >= -px(BlockMetrics::HANDLE_WIDTH)
            && point.x < self.right()
            && point.y >= self.band_top
            && point.y < self.bottom()
    }

    pub fn handle_at(&self, point: Point<Pixels>) -> Option<super::TableHandle> {
        if point.x < Pixels::ZERO {
            self.rows
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, (top, bottom))| point.y >= *top && point.y < *bottom)
                .map(|(row, _)| super::TableHandle::Row(row))
        } else if point.y < self.top() {
            self.columns
                .iter()
                .position(|&(_, right)| point.x < right)
                .map(super::TableHandle::Column)
        } else {
            None
        }
    }

    pub fn drop_slot(&self, handle: super::TableHandle, point: Point<Pixels>) -> usize {
        match handle {
            super::TableHandle::Row(_) => self
                .rows
                .partition_point(|&(a, b)| (a + b) / 2.0 < point.y)
                .max(1),
            super::TableHandle::Column(_) => self
                .columns
                .partition_point(|&(a, b)| (a + b) / 2.0 < point.x),
        }
    }
}

/// Geometry shared by the gesture and its paint-only preview.
pub(super) struct DragGeometry {
    pub from: usize,
    pub group_len: usize,
    pub count: usize,
    pub extent: Pixels,
    pub bounds: Bounds<Pixels>,
    pub first: usize,
    pub last: usize,
}

/// Visual drop indicator line (and optional target callout highlight) for an active block drag.
#[derive(Clone, Copy, Debug)]
pub(super) struct DropIndicator {
    pub y: Pixels,
    pub left: Pixels,
    pub right: Pixels,
    pub highlight_callout: Option<usize>,
}

/// How a Mermaid, PlantUML or Math block is displayed in Live mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DiagramView {
    Source,
    Both,
    #[default]
    Rendered,
}

/// Width/height of the floating Source | Both | Rendered switcher pill on diagram/math blocks.
const DIAGRAM_SWITCHER_BUTTON: f32 = 20.0;
const DIAGRAM_SWITCHER_GAP: f32 = 2.0;
const DIAGRAM_SWITCHER_PAD: f32 = 2.0;
pub const DIAGRAM_SWITCHER_WIDTH: f32 =
    DIAGRAM_SWITCHER_PAD * 2.0 + DIAGRAM_SWITCHER_BUTTON * 3.0 + DIAGRAM_SWITCHER_GAP * 2.0;
pub const DIAGRAM_SWITCHER_HEIGHT: f32 = BLOCK_CONTROL_SIZE;
const DIAGRAM_SWITCHER_INSET: f32 = BLOCK_CONTROL_INSET;

/// Geometry of a Mermaid, PlantUML or Math block in editor coordinates, for hover/switcher hits.
#[derive(Clone, Debug, PartialEq)]
pub struct DiagramBox {
    pub start: usize,
    pub first: usize,
    pub last: usize,
    pub top: Pixels,
    pub bottom: Pixels,
    pub mode: DiagramView,
    controls_top: Pixels,
    has_code: bool,
}

impl DiagramBox {
    /// Bounds of the 3-segment switcher pill at the top-right corner of the diagram block.
    pub fn switcher_bounds(&self, editor_width: Pixels) -> Bounds<Pixels> {
        let w = diagram_switcher_width(editor_width, self.has_code);
        let h = px(DIAGRAM_SWITCHER_HEIGHT);
        let x = (editor_width - w - px(DIAGRAM_SWITCHER_INSET)).max(px(0.0));
        let y = self.controls_top + px(DIAGRAM_SWITCHER_INSET);
        Bounds::new(point(x, y), size(w, h))
    }

    pub fn segments(&self, editor_width: Pixels) -> [(DiagramView, Bounds<Pixels>); 3] {
        let bar = self.switcher_bounds(editor_width);
        let pad = px(DIAGRAM_SWITCHER_PAD);
        let gap = px(DIAGRAM_SWITCHER_GAP);
        let width = ((bar.size.width - pad * 2.0 - gap * 2.0).max(Pixels::ZERO)) / 3.0;
        let height = (bar.size.height - pad * 2.0).max(Pixels::ZERO);
        let modes = [
            DiagramView::Source,
            DiagramView::Both,
            DiagramView::Rendered,
        ];
        std::array::from_fn(|index| {
            let mode = modes[index];
            (
                mode,
                Bounds::new(
                    bar.origin + point(pad + (width + gap) * index as f32, pad),
                    size(width, height),
                ),
            )
        })
    }
}

impl LineLayout {
    pub(super) fn diamond_indent(&self) -> Option<u8> {
        let block = &self.display.as_ref()?.block;
        (block.gutter.as_deref() == Some("•")).then_some(block.indent)
    }
}

pub(super) struct ListGuide {
    pub first: usize,
    pub last: usize,
    pub ends_at_marker: bool,
}

pub struct EditorLayout {
    pub lines: Vec<LineLayout>,
    pub(super) list_guides: Vec<ListGuide>,
    /// Row height of body text.
    pub line_height: Pixels,
    pub total_height: Pixels,
    /// The boxes behind the code blocks, top to bottom.
    pub code_boxes: Vec<CodeBox>,
    /// The cards behind callout blocks, top to bottom.
    pub callout_boxes: Vec<CalloutBox>,
    /// The Mermaid / PlantUML / Math blocks, top to bottom.
    pub diagram_boxes: Vec<DiagramBox>,
    /// One box per rendered link card block.
    pub card_boxes: Vec<CardBox>,
    pub block_boxes: Vec<BlockBox>,
    pub table_boxes: Vec<TableBox>,
}

/// Side of a code block's copy button, and its distance from the box's top and right edges.
pub const BLOCK_CONTROL_SIZE: f32 = 24.0;
pub const BLOCK_CONTROL_INSET: f32 = 6.0;
const BLOCK_CONTROL_GAP: f32 = 4.0;

/// The rounded card behind one callout block, in content space (outer margin excluded).
#[derive(Clone, Debug, PartialEq)]
pub struct CalloutBox {
    /// Byte offset of the callout's opening line in the document.
    pub start: usize,
    pub top: Pixels,
    pub bottom: Pixels,
    pub header_top: Pixels,
    pub header_bottom: Pixels,
    pub first: usize,
    pub last: usize,
    pub color: diana_core::callout::CalloutColor,
    pub icon: String,
    pub title: String,
    pub fold: diana_core::callout::CalloutFold,
    pub folded: bool,
}

impl CalloutBox {
    /// Clickable icon area on the left of the rendered header bar.
    pub fn icon_button(&self, metrics: &BlockMetrics) -> Bounds<Pixels> {
        let side = px(24.0);
        let y = self.header_top + ((self.header_bottom - self.header_top) - side) * 0.5;
        Bounds::new(
            point(metrics.callout_padding_x - px(2.0), y),
            size(side, side),
        )
    }

    /// Fold toggle at the right edge when the card has a foldable body.
    pub fn fold_button(&self, width: Pixels) -> Option<Bounds<Pixels>> {
        (self.last > self.first && self.fold != diana_core::callout::CalloutFold::None).then(|| {
            let side = px(BLOCK_CONTROL_SIZE);
            Bounds::new(
                point(width - px(BLOCK_CONTROL_INSET) - side, self.header_top),
                size(side, side),
            )
        })
    }
}

/// The rounded box behind one code block, in content space (the empty margin around the block
/// is left out).
#[derive(Clone, Debug, PartialEq)]
pub struct CodeBox {
    pub left: Pixels,
    pub right_inset: Pixels,
    pub top: Pixels,
    pub bottom: Pixels,
    /// The block's first and last line (indexes into [`EditorLayout::lines`]).
    pub first: usize,
    pub last: usize,
    /// The language written on the opening fence, when its line is hidden.
    pub label: Option<String>,
    /// Start byte offset of the enclosing callout, if this code block is nested inside one.
    pub callout_start: Option<usize>,
}

impl CodeBox {
    /// The copy button of this box in an editor `width` wide, top right of the box.
    pub fn copy_button(&self, width: Pixels) -> Bounds<Pixels> {
        Bounds::new(
            point(
                width - self.right_inset - px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE),
                self.top + px(BLOCK_CONTROL_INSET),
            ),
            size(px(BLOCK_CONTROL_SIZE), px(BLOCK_CONTROL_SIZE)),
        )
    }
}

fn diagram_switcher_width(width: Pixels, has_code: bool) -> Pixels {
    let copy_space = if has_code {
        BLOCK_CONTROL_SIZE + BLOCK_CONTROL_GAP
    } else {
        0.0
    };
    // Keep room for the opening fence when the editor becomes narrow.
    px(DIAGRAM_SWITCHER_WIDTH)
        .min((width - px(DIAGRAM_SWITCHER_INSET * 2.0 + copy_space + 40.0)).max(Pixels::ZERO))
}

/// A content-space vertical range: the part of the editor that is on screen.
pub type Visible = (Pixels, Pixels);

/// What the layout is built from.
pub struct LayoutInput<'a> {
    pub text: &'a str,
    pub width: Pixels,
    pub setup: &'a TextSetup,
    /// An input-method composition range to underline (its line is shown as source).
    pub marked: Option<&'a Range<usize>>,
    /// Counter the editor bumps whenever the text or the composition range changes.
    pub version: u64,
    /// The note's spans in Live mode, `None` in Source mode.
    pub spans: Option<&'a [Span]>,
    pub blocks: &'a [diana_core::block_edit::Block],
    pub selection: Range<usize>,
    /// `reveal_signature` of the spans and selection (0 in Source mode).
    pub reveal: u64,
    pub delete_hints: Vec<Range<usize>>,
    /// What is known about the images of the note.
    pub images: Option<&'a ImageStore>,
    pub diagrams: &'a super::diagram::Diagrams,
    /// User-toggled fold state per callout header start offset, and a revision counter for caching.
    pub callout_folds: &'a HashMap<usize, bool>,
    pub callout_fold_rev: u64,
    /// User-selected view mode per diagram/math block start offset (`Source` / `Both` / `Rendered`).
    pub diagram_views: &'a HashMap<usize, DiagramView>,
    pub diagram_view_rev: u64,
    /// Link card runtime store (metadata fetch state + decoded cached images).
    pub cards: &'a crate::link_card::CardStore,
    /// Start offsets of ` ```card ` blocks currently expanded for source editing.
    pub card_editing: &'a HashSet<usize>,
    pub card_edit_rev: u64,
    pub visible: Visible,
    /// Offsets whose lines must be shaped (the caret and the other end of the selection).
    pub force: &'a [usize],
}

/// Where a line's text starts and how wide it may be, from its block data.
fn line_box(block: Option<&LineBlock>, width: Pixels, m: &BlockMetrics) -> (Pixels, Pixels) {
    let Some(b) = block else {
        return (Pixels::ZERO, width);
    };
    let list = if b.indent > 0 {
        m.indent_per_level * f32::from(b.indent - 1) + m.gutter_width
    } else {
        Pixels::ZERO
    };
    let (mut x, mut right) = if let Some(callout) = &b.callout {
        let mut x = m.callout_padding_x;
        let mut right = m.callout_padding_x;
        if callout.header {
            x += px(BLOCK_CONTROL_SIZE);
            if callout.has_body && callout.fold != diana_core::callout::CalloutFold::None {
                right = px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE + BLOCK_CONTROL_GAP);
            }
        }
        (x, right)
    } else {
        (Pixels::ZERO, Pixels::ZERO)
    };
    x += m.quote_indent * f32::from(b.quote) + list;
    if b.code != CodeLine::None {
        x += m.code_padding_x;
        right += m.code_padding_x;
    }
    (x, (width - x - right).max(px(20.0)))
}

impl LineLayout {
    /// The cell of a table row that holds (or is nearest to) source offset `index`, and the
    /// offset inside the cell's text. `None` for the delimiter row and other lines.
    fn cell_for_index(&self, index: usize) -> Option<(&CellLayout, usize)> {
        let cell = self
            .cells
            .iter()
            .rev()
            .find(|c| c.source_start <= index)
            .or_else(|| self.cells.first())?;
        let local = index.saturating_sub(cell.source_start).min(cell.source_len);
        Some((cell, local))
    }
}

/// Length in bytes of the front matter block hidden in Live mode (because the properties header
/// renders it above the editor). Returns 0 when there is no non-empty front matter.
pub(super) fn hidden_front_matter_len(text: &str) -> usize {
    if diana_core::frontmatter::read(text).is_some_and(|f| !f.is_empty()) {
        diana_core::markdown::frontmatter_len(text).unwrap_or(0)
    } else {
        0
    }
}

impl LayoutCache {
    fn whole_key(input: &LayoutInput) -> u64 {
        let mut h = DefaultHasher::new();
        input.version.hash(&mut h);
        input.spans.is_some().hash(&mut h);
        input.reveal.hash(&mut h);
        input.delete_hints.hash(&mut h);
        input.marked.hash(&mut h);
        input.diagrams.revision.hash(&mut h);
        input.callout_fold_rev.hash(&mut h);
        input.diagram_view_rev.hash(&mut h);
        input.cards.revision.hash(&mut h);
        input.card_edit_rev.hash(&mut h);
        input.images.map_or(0, |s| s.revision).hash(&mut h);
        input.setup.key(input.width).hash(&mut h);
        h.finish()
    }

    /// The layout for `input`, with the lines inside `input.visible` (plus a screenful on
    /// either side) and the lines holding the `force` offsets shaped.
    pub fn layout(
        &mut self,
        input: &LayoutInput,
        window: &mut Window,
        cx: &gpui::App,
    ) -> Rc<EditorLayout> {
        let key = Self::whole_key(input);
        let current = match &self.whole {
            Some((k, layout)) if *k == key => layout.clone(),
            _ => Rc::new(self.skeleton(input, window, cx)),
        };
        let filled = self.fill(current, input, window, cx);
        self.whole = Some((key, filled.clone()));
        filled
    }

    /// The shaped bullet or number `text`, kept between frames.
    fn gutter(&mut self, text: &str, setup: &TextSetup, window: &mut Window) -> Shaped {
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        setup.key(Pixels::ZERO).hash(&mut h);
        self.gutters
            .entry(h.finish())
            .or_insert_with(|| shape_gutter(text, setup, window))
            .clone()
    }

    fn line_key(shown: &str, shape_key: u64, style_key: u64) -> u64 {
        let mut h = DefaultHasher::new();
        shown.hash(&mut h);
        shape_key.hash(&mut h);
        style_key.hash(&mut h);
        h.finish()
    }

    fn lookup(&self, raw: &str, display: Option<&LineDisplay>, style_key: u64) -> Option<Shaped> {
        let shown = display.map_or(raw, |d| d.text.as_str());
        let shape_key = display.map_or(0, LineDisplay::shape_key);
        self.entries
            .get(&Self::line_key(shown, shape_key, style_key))
            .filter(|e| e.text == shown && e.style_key == style_key && e.shape_key == shape_key)
            .map(|e| e.line.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn cached(
        &mut self,
        raw: &str,
        display: Option<&LineDisplay>,
        style_key: u64,
        wrap_width: Pixels,
        setup: &TextSetup,
        window: &mut Window,
        cx: &gpui::App,
    ) -> Shaped {
        if let Some(line) = self.lookup(raw, display, style_key) {
            return line;
        }
        let line = shape(raw, display, None, wrap_width, setup, window, cx);
        if self.entries.len() >= MAX_CACHED_LINES {
            self.entries.clear();
        }
        let shown = display.map_or(raw, |d| d.text.as_str());
        let shape_key = display.map_or(0, LineDisplay::shape_key);
        self.entries.insert(
            Self::line_key(shown, shape_key, style_key),
            CacheEntry {
                text: shown.to_owned(),
                style_key,
                shape_key,
                line: line.clone(),
            },
        );
        line
    }
}
