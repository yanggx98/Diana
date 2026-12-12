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

    /// Every line, shaped where the cache already knows it and estimated otherwise.
    fn skeleton(
        &mut self,
        input: &LayoutInput,
        window: &mut Window,
        cx: &gpui::App,
    ) -> EditorLayout {
        let setup = input.setup;
        let metrics = setup.block_metrics();
        let spans = input.spans.unwrap_or(&[]);
        let hidden_fm = if input.spans.is_some() {
            hidden_front_matter_len(input.text)
        } else {
            0
        };
        let mut style_keys: HashMap<u32, u64> = HashMap::new();
        let mut lines: Vec<LineLayout> = Vec::new();
        let mut start = 0usize;
        // spans sorted by start: those that may touch the current line
        let (mut next, mut active): (usize, Vec<&Span>) = (0, Vec::new());
        let mut preview_block = None;
        let mut active_card: Option<card::CardBlock> = None;
        for raw in input.text.split('\n') {
            let len = raw.len();
            let end = start + len;
            while next < spans.len() && spans[next].range.start <= end {
                active.push(&spans[next]);
                next += 1;
            }
            active.retain(|s| s.range.end >= start);
            let composing = local_marked(input.marked, start, len).is_some();
            let front_matter_hidden = start < hidden_fm;
            if preview_block.is_some_and(|(end, _, _, _, _)| end <= start) {
                preview_block = None;
            }
            if active_card.as_ref().is_some_and(|c| c.range.end <= start) {
                active_card = None;
            }
            if !front_matter_hidden && active_card.is_none() {
                active_card = active.iter().find_map(|span| {
                    if span.range.start < start || span.range.end <= start {
                        return None;
                    }
                    let c = card::extract(input.text, span, input.blocks)?;
                    if input.card_editing.contains(&c.range.start) {
                        return None;
                    }
                    Some(c)
                });
            }
            let card_start = active_card
                .as_ref()
                .filter(|c| c.range.start >= start)
                .map(|c| c.range.start);
            let card_hidden = active_card.as_ref().is_some_and(|c| c.range.start < start);
            if !front_matter_hidden && preview_block.is_none() {
                preview_block = active.iter().find_map(|span| {
                    if span.range.start < start || span.range.end <= start {
                        return None;
                    }
                    let diagram = super::diagram::extract(input.text, span, input.blocks)?;
                    let mode = input
                        .diagram_views
                        .get(&span.range.start)
                        .copied()
                        .unwrap_or(DiagramView::Rendered);
                    let preview = input.diagrams.get(diagram);
                    let failure = super::diagram::failure(diagram)
                        .or_else(|| preview.and_then(|result| result.as_ref().err().copied()));
                    Some((
                        span.range.end,
                        span.range.start,
                        mode,
                        preview.and_then(|result| result.as_ref().ok()),
                        failure,
                    ))
                });
            }
            let diagram = preview_block;
            let diagram_block = diagram.map(|(_, at, mode, _, _)| (at, mode));
            let rendered_only = diagram.is_some_and(|(_, _, mode, image, _)| {
                mode == DiagramView::Rendered && image.is_some()
            });
            let diagram_start = diagram
                .filter(|(_, at, _, _, _)| rendered_only && *at >= start)
                .map(|(_, at, _, _, _)| at);
            let diagram_hidden =
                rendered_only && diagram.is_some_and(|(_, at, _, _, _)| at < start);
            let diagram_preview = diagram.and_then(|(span_end, _, mode, image_data, _)| {
                if mode == DiagramView::Both && end >= span_end {
                    let data = image_data?;
                    let natural = data.size(0);
                    let (width, height) = fit(
                        (natural.width.0 as f32 / 1.5, natural.height.0 as f32 / 1.5),
                        input.width - px(2.0 * super::image::INSET),
                        metrics.image_max_height,
                    );
                    Some(ImageSlot {
                        data: data.clone(),
                        width,
                        height,
                    })
                } else {
                    None
                }
            });
            let has_delete_hint = input
                .delete_hints
                .iter()
                .any(|r| start <= r.start && r.end <= end);
            let display = if (!active.is_empty() || has_delete_hint)
                && !front_matter_hidden
                && diagram_start.is_none()
                && !diagram_hidden
                && card_start.is_none()
                && !card_hidden
            {
                let callout_header = active
                    .iter()
                    .any(|span| span.callout.is_some() && span.range.start == start);
                let in_code_block = active.iter().any(|span| span.kind == SpanKind::CodeBlock);
                let is_heading = active
                    .iter()
                    .any(|span| matches!(span.kind, SpanKind::Heading(_)));
                if composing && !callout_header && !in_code_block && !is_heading {
                    // Keep callout card membership while composing with IME so the composing line
                    // stays inside the card and indented, while text/offsets stay 1:1 with source.
                    let callout = active.iter().find_map(|s| {
                        let c = s.callout.as_ref()?;
                        Some(diana_core::display::CalloutLine {
                            start: s.range.start,
                            header: s.range.start == start,
                            revealed: true,
                            color: c.effective_color(),
                            icon: c.effective_icon().to_owned(),
                            title: c.display_title(),
                            fold: c.fold,
                            has_body: s.range.end > end,
                        })
                    });
                    callout.map(|callout| {
                        let mut d = LineDisplay::plain(raw);
                        d.block.callout = Some(callout);
                        Rc::new(d)
                    })
                } else {
                    let mut display = display_line_with_hints(
                        raw,
                        start,
                        &active,
                        &input.selection,
                        &input.delete_hints,
                    );
                    if let Some((_, at, _, _, Some(failure))) = diagram
                        && at >= start
                        && display.block.code_label.is_some()
                    {
                        display.block.code_label = Some(failure.to_owned());
                    }
                    Some(Rc::new(display))
                }
            } else {
                None
            };
            let block = display.as_ref().map(|d| &d.block);
            let (mut x, mut wrap_width) = line_box(block, input.width, &metrics);
            if card_start.is_some() || diagram_start.is_some() {
                let list_depth: u8 = active
                    .iter()
                    .filter_map(|s| match s.kind {
                        SpanKind::ListItem { depth, .. }
                            if s.range.start <= start && end <= s.range.end =>
                        {
                            Some(depth + 1)
                        }
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0);
                if list_depth > 0 {
                    x = metrics.indent_per_level * f32::from(list_depth - 1) + metrics.gutter_width;
                    wrap_width = (input.width - x).max(px(20.0));
                }
            }
            let has_code = block.is_some_and(|block| block.code != CodeLine::None);
            let opening_diagram_source =
                diagram.is_some_and(|(_, at, _, _, _)| at >= start) && !rendered_only;
            if opening_diagram_source {
                let copy_space = if has_code {
                    BLOCK_CONTROL_SIZE + BLOCK_CONTROL_GAP
                } else {
                    0.0
                };
                let controls = diagram_switcher_width(input.width, has_code)
                    + px(DIAGRAM_SWITCHER_INSET + copy_space + BLOCK_CONTROL_GAP);
                wrap_width = wrap_width.min((input.width - x - controls).max(px(20.0)));
            } else if block.is_some_and(|block| block.code_start && block.code != CodeLine::None) {
                let controls = px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE + BLOCK_CONTROL_GAP);
                wrap_width = wrap_width.min((input.width - x - controls).max(px(20.0)));
            }
            let style_key = *style_keys
                .entry(f32::from(wrap_width).to_bits())
                .or_insert_with(|| setup.key(wrap_width));
            // a line that is one image: the picture once it is loaded, else its alt text
            let (mut image, mut placeholder) = (None, None);
            if let Some(img) = block.and_then(|b| b.image.as_ref()) {
                match input.images.and_then(|s| s.get(&img.source)) {
                    Some(ImageState::Ready { data, size }) => {
                        let (w, h) = fit(
                            *size,
                            input.width - px(2.0 * super::image::INSET),
                            metrics.image_max_height,
                        );
                        image = Some(ImageSlot {
                            data: data.clone(),
                            width: w,
                            height: h,
                        });
                    }
                    _ => {
                        let alt = if img.alt.is_empty() {
                            "image"
                        } else {
                            &img.alt
                        };
                        placeholder = Some(shape_placeholder(alt, wrap_width, setup, window));
                    }
                }
            }
            if let Some((_, _, _, Some(data), _)) = diagram.filter(|_| diagram_start.is_some()) {
                let natural = data.size(0);
                let (width, height) = fit(
                    (natural.width.0 as f32 / 1.5, natural.height.0 as f32 / 1.5),
                    (input.width - x - px(2.0 * super::image::INSET)).max(px(120.0)),
                    metrics.image_max_height,
                );
                image = Some(ImageSlot {
                    data: data.clone(),
                    width,
                    height,
                });
            }
            let card_slot = active_card
                .as_ref()
                .filter(|_| card_start.is_some())
                .map(|c| {
                    let style = c.data.style.unwrap_or(setup.palette.card_style);
                    let cover = c
                        .data
                        .image
                        .as_deref()
                        .and_then(|u| input.cards.image(u))
                        .cloned();
                    let favicon = c
                        .data
                        .favicon
                        .as_deref()
                        .and_then(|u| input.cards.image(u))
                        .cloned();
                    let has_desc = c
                        .data
                        .desc
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty());
                    let inset = if x > Pixels::ZERO {
                        Pixels::ZERO
                    } else {
                        px(2.0 * super::image::INSET)
                    };
                    let avail = (input.width - x - inset).max(px(120.0));
                    let (width, height) = card_dimensions(style, avail, has_desc, cover.is_some());
                    CardSlot {
                        start: c.range.start,
                        data: c.data.clone(),
                        style,
                        fetch_state: input.cards.fetch_state(&c.data.url),
                        cover,
                        favicon,
                        width,
                        height,
                    }
                });
            let shaped = if composing {
                None // shaped with its underline when it is needed
            } else if image.is_some()
                || card_slot.is_some()
                || diagram_hidden
                || card_hidden
                || front_matter_hidden
            {
                Some(Rc::new(WrappedLine::default()))
            } else if placeholder.is_some() {
                placeholder
            } else {
                self.lookup(raw, display.as_deref(), style_key)
            };
            let (_, line_height) = setup.metrics(display.as_deref());
            let code = block.map_or(CodeLine::None, |b| b.code);
            let indent = block.map_or(0, |b| b.indent);
            let gutter = match (&shaped, block.and_then(|b| b.gutter.as_deref())) {
                (Some(_), Some(g)) => Some(self.gutter(list_gutter_text(g, indent), setup, window)),
                _ => None,
            };
            lines.push(LineLayout {
                start,
                len,
                gutter,
                height: match &shaped {
                    Some(s) => s.size(line_height).height,
                    None => estimate_height(raw, display.as_deref(), wrap_width, setup),
                },
                shaped,
                y: Pixels::ZERO,
                line_height,
                x,
                wrap_width,
                pad_top: Pixels::ZERO,
                pad_bottom: Pixels::ZERO,
                quote: block.map_or(0, |b| b.quote),
                code,
                rule: block.is_some_and(|b| b.rule),
                cells: Vec::new(),
                table: None,
                table_handle_band: Pixels::ZERO,
                image,
                diagram_preview,
                diagram_start,
                diagram_block,
                diagram_hidden,
                card: card_slot,
                card_hidden,
                front_matter_hidden,
                callout_folded: false,
                display,
            });
            start += len + 1;
        }
        self.layout_tables(&mut lines, input, window, cx);
        EditorLayout {
            lines,
            line_height: setup.line_height,
            list_guides: Vec::new(),
            total_height: Pixels::ZERO,
            code_boxes: Vec::new(),
            callout_boxes: Vec::new(),
            diagram_boxes: Vec::new(),
            card_boxes: Vec::new(),
            block_boxes: Vec::new(),
            table_boxes: Vec::new(),
        }
        .arranged(input, &metrics)
    }

    /// Lays out every run of table rows: shapes their cells and sizes the columns. A table
    /// with too many rows goes back to showing its source.
    fn layout_tables(
        &mut self,
        lines: &mut [LineLayout],
        input: &LayoutInput,
        window: &mut Window,
        cx: &gpui::App,
    ) {
        let setup = input.setup;
        let metrics = setup.block_metrics();
        let is_table = |l: &LineLayout| {
            l.display
                .as_deref()
                .is_some_and(|d| d.block.table.is_some())
        };
        let mut i = 0;
        while i < lines.len() {
            if !is_table(&lines[i]) {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < lines.len() && is_table(&lines[j]) {
                j += 1;
            }
            if j - i > MAX_TABLE_ROWS {
                for line in &mut lines[i..j] {
                    let raw = &input.text[line.start..line.start + line.len];
                    line.display = None;
                    line.shaped = None;
                    line.height = estimate_height(raw, None, line.wrap_width, setup);
                }
            } else {
                self.shape_table(&mut lines[i..j], input, &metrics, window, cx);
            }
            i = j;
        }
    }

    fn shape_table(
        &mut self,
        rows: &mut [LineLayout],
        input: &LayoutInput,
        metrics: &BlockMetrics,
        window: &mut Window,
        cx: &gpui::App,
    ) {
        let setup = input.setup;
        // cells never wrap; a wide table is clipped at the editor's edge
        let no_wrap = px(100_000.0);
        let style_key = setup.key(no_wrap);
        let aligns: Vec<Align> = rows
            .iter()
            .find(|l| {
                l.display
                    .as_deref()
                    .and_then(|d| d.block.table.as_ref())
                    .is_some_and(|t| t.delimiter)
            })
            .and_then(|l| {
                input
                    .spans?
                    .iter()
                    .find(|s| s.kind == SpanKind::TableDelimiter && s.range.start == l.start)
            })
            .map(|s| table_alignments(input.text, s))
            .unwrap_or_default();

        let mut shaped_rows: Vec<Vec<CellLayout>> = Vec::with_capacity(rows.len());
        for line in rows.iter() {
            let Some(table) = line.display.as_deref().and_then(|d| d.block.table.as_ref()) else {
                shaped_rows.push(Vec::new());
                continue;
            };
            let mut cells = Vec::with_capacity(table.cells.len());
            for (cell, range) in table.cells.iter().zip(&table.ranges) {
                let shaped = self.cached("", Some(cell), style_key, no_wrap, setup, window, cx);
                cells.push(CellLayout {
                    width: shaped.width(),
                    shaped,
                    display: Rc::new(cell.clone()),
                    source_start: line.start + range.start,
                    source_len: range.len(),
                    x: Pixels::ZERO,
                });
            }
            shaped_rows.push(cells);
        }
        let first_block = rows
            .first()
            .and_then(|l| l.display.as_deref())
            .map(|d| &d.block);
        let in_callout = first_block.is_some_and(|b| b.callout.is_some());
        let table_left = if in_callout {
            metrics.callout_padding_x
                + metrics.quote_indent * f32::from(first_block.map_or(0, |b| b.quote))
        } else {
            Pixels::ZERO
        };
        let table_right = if in_callout {
            metrics.callout_padding_x
        } else {
            Pixels::ZERO
        };
        let available_width = (input.width - table_left - table_right).max(px(40.0));
        let widths: Vec<Vec<Pixels>> = shaped_rows
            .iter()
            .map(|r| r.iter().map(|c| c.width).collect())
            .collect();
        let natural_columns = column_widths(&widths, metrics.table_cell_padding);
        let natural: Pixels = natural_columns.iter().fold(Pixels::ZERO, |a, w| a + *w);
        let columns = fit_columns(natural_columns, available_width, metrics.table_cell_padding);
        if natural > available_width && available_width > Pixels::ZERO {
            for cells in &mut shaped_rows {
                for (c, cell) in cells.iter_mut().enumerate() {
                    let wrap = (columns[c] - metrics.table_cell_padding * 2.0).max(px(1.0));
                    if cell.width > wrap {
                        let shaped = self.cached(
                            "",
                            Some(&cell.display),
                            setup.key(wrap),
                            wrap,
                            setup,
                            window,
                            cx,
                        );
                        cell.width = shaped.width();
                        cell.shaped = shaped;
                    }
                }
            }
        }
        let columns = Rc::new(columns);
        let mut starts = Vec::with_capacity(columns.len());
        let mut at = table_left;
        for w in columns.iter() {
            starts.push(at);
            at += *w;
        }
        for (line, mut cells) in rows.iter_mut().zip(shaped_rows) {
            for (c, cell) in cells.iter_mut().enumerate() {
                let align = aligns.get(c).copied().unwrap_or(Align::Left);
                cell.x = text_x(
                    align,
                    starts[c],
                    columns[c],
                    cell.width,
                    metrics.table_cell_padding,
                );
            }
            let table = line.display.as_deref().and_then(|d| d.block.table.as_ref());
            line.table = table.map(|t| TableGeom {
                header: t.header,
                delimiter: t.delimiter,
                left: table_left,
                columns: columns.clone(),
            });
            line.cells = cells;
            // the line's own text is empty; the cells are what is drawn
            line.shaped = Some(Rc::new(WrappedLine::default()));
        }
    }

    /// Shapes the estimated lines that are near the viewport or hold a `force` offset.
    fn fill(
        &mut self,
        layout: Rc<EditorLayout>,
        input: &LayoutInput,
        window: &mut Window,
        cx: &gpui::App,
    ) -> Rc<EditorLayout> {
        let setup = input.setup;
        let visible = input.visible;
        let margin = (visible.1 - visible.0).max(px(200.0));
        let (lo, hi) = (visible.0 - margin, visible.1 + margin);
        let first = layout.lines.partition_point(|l| l.y + l.height < lo);
        let mut need: Vec<usize> = layout
            .lines
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, l)| l.y <= hi)
            .filter(|(_, l)| l.shaped.is_none())
            .map(|(i, _)| i)
            .collect();
        for &offset in input.force {
            if let Some(i) = layout.line_for_index(offset)
                && layout.lines[i].shaped.is_none()
                && !need.contains(&i)
            {
                need.push(i);
            }
        }
        if need.is_empty() {
            return layout;
        }
        let mut lines = layout.lines.clone();
        for i in need {
            let (start, len, wrap_width) = (lines[i].start, lines[i].len, lines[i].wrap_width);
            let raw = &input.text[start..start + len];
            let display = lines[i].display.clone();
            let style_key = setup.key(wrap_width);
            let shaped = match local_marked(input.marked, start, len) {
                Some(local) => shape(
                    raw,
                    display.as_deref(),
                    Some(local),
                    wrap_width,
                    setup,
                    window,
                    cx,
                ),
                None => self.cached(
                    raw,
                    display.as_deref(),
                    style_key,
                    wrap_width,
                    setup,
                    window,
                    cx,
                ),
            };
            lines[i].shaped = Some(shaped);
            let indent = display.as_deref().map_or(0, |d| d.block.indent);
            lines[i].gutter = display
                .as_deref()
                .and_then(|d| d.block.gutter.as_deref())
                .map(|g| self.gutter(list_gutter_text(g, indent), setup, window));
        }
        Rc::new(
            EditorLayout {
                lines,
                line_height: setup.line_height,
                list_guides: Vec::new(),
                total_height: Pixels::ZERO,
                code_boxes: Vec::new(),
                callout_boxes: Vec::new(),
                diagram_boxes: Vec::new(),
                card_boxes: Vec::new(),
                block_boxes: Vec::new(),
                table_boxes: Vec::new(),
            }
            .arranged(input, &setup.block_metrics()),
        )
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

/// The composition range inside the line that starts at `start`, relative to the line.
fn local_marked(marked: Option<&Range<usize>>, start: usize, len: usize) -> Option<Range<usize>> {
    marked
        .filter(|m| m.start < m.end && m.start <= start + len && m.end >= start)
        .map(|m| m.start.saturating_sub(start).min(len)..m.end.saturating_sub(start).min(len))
}

/// A guess at a line's height before it is shaped: how many rows its characters would fill at
/// an average character width.
fn estimate_height(
    raw: &str,
    display: Option<&LineDisplay>,
    wrap_width: Pixels,
    setup: &TextSetup,
) -> Pixels {
    let (font_size, line_height) = setup.metrics(display);
    let shown = display.map_or(raw, |d| d.text.as_str());
    let char_width = (f32::from(font_size) * 0.6).max(1.0);
    let per_row = ((f32::from(wrap_width) / char_width) as usize).max(1);
    let rows = shown.chars().count().div_ceil(per_row).max(1);
    line_height * rows as f32
}

/// Maps nested unordered list bullets (`•`) to distinct glyphs by indentation level.
pub(crate) fn list_gutter_text(gutter: &str, indent: u8) -> &str {
    if gutter == "•" {
        match indent {
            0 | 1 => "•",
            2 => "◦",
            _ => "▪",
        }
    } else {
        gutter
    }
}

/// Shapes the bullet or number of a list item.
fn shape_gutter(text: &str, setup: &TextSetup, window: &mut Window) -> Shaped {
    let run = run_for(
        RunStyle {
            marker: true,
            ..RunStyle::default()
        },
        text.len(),
        &setup.font,
        &setup.mono_font,
        setup.color,
        &setup.palette,
    );
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            setup.font_size,
            &[run],
            None,
            None,
        )
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .map(Rc::new)
        .unwrap_or_default()
}

/// Shapes the alt text shown in place of an image that is not loaded.
fn shape_placeholder(
    text: &str,
    wrap_width: Pixels,
    setup: &TextSetup,
    window: &mut Window,
) -> Shaped {
    let run = TextRun {
        len: text.len(),
        font: setup.font.clone(),
        color: setup.palette.image_placeholder,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            setup.font_size,
            &[run],
            Some(wrap_width),
            None,
        )
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .map(Rc::new)
        .unwrap_or_default()
}

/// Shapes one line. `display` is what Live mode shows (its runs give the styles); `marked` is
/// an input-method composition range to underline in the source text.
fn shape(
    raw: &str,
    display: Option<&LineDisplay>,
    marked: Option<Range<usize>>,
    wrap_width: Pixels,
    setup: &TextSetup,
    window: &mut Window,
    cx: &gpui::App,
) -> Shaped {
    let (font_size, _) = setup.metrics(display);
    // Checked (`☑`, U+2611) and unchecked (`☐`, U+2610) resolve to different fallback fonts on
    // Windows (Segoe UI Emoji vs. Segoe UI Symbol) with different advance widths. Shape every
    // checkbox run with the same 3-byte 1em placeholder (`\u{3000}`) so byte offsets are
    // unchanged and checked/unchecked task items align to the pixel.
    let shown_owned: String = match display {
        Some(d) if d.runs.iter().any(|r| r.style.checkbox.is_some()) => {
            let mut out = d.text.clone();
            for r in d.runs.iter().filter(|r| r.style.checkbox.is_some()) {
                if r.range.len() == '\u{3000}'.len_utf8() {
                    out.replace_range(r.range.clone(), "\u{3000}");
                }
            }
            out
        }
        Some(d) => d.text.clone(),
        None => raw.to_owned(),
    };
    let plain = |len: usize| {
        run_for(
            RunStyle::default(),
            len,
            &setup.font,
            &setup.mono_font,
            setup.color,
            &setup.palette,
        )
    };
    let completed_task =
        display.is_some_and(|d| d.runs.iter().any(|r| r.style.checkbox == Some(true)));
    let runs: Vec<TextRun> = match (display, marked) {
        (Some(d), marked)
            if let Some(header) = d.block.callout.as_ref().filter(|callout| callout.header) =>
        {
            let accent = super::style::callout_colors(header.color, setup.palette.dark).0;
            let mut run = plain(d.text.len());
            run.font.weight = gpui::FontWeight::SEMIBOLD;
            run.color = if d.runs.first().is_some_and(|run| run.style.marker) {
                setup.palette.marker
            } else {
                accent
            };
            if let Some(marked) = marked {
                let start = d.display_from_source(marked.start);
                let end = d.display_from_source(marked.end);
                [
                    TextRun {
                        len: start,
                        ..run.clone()
                    },
                    TextRun {
                        len: end - start,
                        underline: Some(UnderlineStyle {
                            color: Some(accent),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..run.clone()
                    },
                    TextRun {
                        len: d.text.len() - end,
                        ..run
                    },
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect()
            } else {
                vec![run]
            }
        }
        (Some(d), marked) => {
            let runs: Vec<TextRun> = d
                .runs
                .iter()
                .map(|r| {
                    let mut style = r.style;
                    if completed_task && style.checkbox.is_none() && !style.marker {
                        style.strike = true;
                    }
                    run_for(
                        style,
                        r.range.len(),
                        &setup.font,
                        &setup.mono_font,
                        setup.color,
                        &setup.palette,
                    )
                })
                .collect();
            if let Some(m) = marked {
                let start = d.display_from_source(m.start);
                let end = d.display_from_source(m.end);
                apply_marked_underline(runs, start..end)
            } else {
                runs
            }
        }
        (None, Some(m)) => [
            plain(m.start),
            TextRun {
                underline: Some(UnderlineStyle {
                    color: Some(setup.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..plain(m.end - m.start)
            },
            plain(raw.len() - m.end),
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        (None, None) => vec![plain(raw.len())],
    };
    let is_code_line = display.is_some_and(|d| d.block.code != CodeLine::None);
    let runs = if setup.emoji_pack_key != 0 && !is_code_line && !shown_owned.is_ascii() {
        hide_pack_emoji_runs(&shown_owned, runs, cx)
    } else {
        runs
    };
    window
        .text_system()
        .shape_text(
            SharedString::from(shown_owned),
            font_size,
            &runs,
            Some(wrap_width),
            None,
        )
        .ok()
        .and_then(|lines| lines.into_iter().next())
        .map(Rc::new)
        .unwrap_or_default()
}

/// Splits `runs` at `marked` boundaries and adds an IME composition underline to the overlapping
/// segments without altering their fonts or syntax colors.
fn apply_marked_underline(runs: Vec<TextRun>, marked: Range<usize>) -> Vec<TextRun> {
    if marked.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut pos = 0usize;
    for run in runs {
        let r_start = pos;
        let r_end = pos + run.len;
        pos = r_end;
        if r_end <= marked.start || r_start >= marked.end {
            out.push(run);
            continue;
        }
        let pre = marked.start.saturating_sub(r_start);
        if pre > 0 {
            out.push(TextRun {
                len: pre,
                ..run.clone()
            });
        }
        let mid_start = r_start.max(marked.start);
        let mid_end = r_end.min(marked.end);
        if mid_end > mid_start {
            out.push(TextRun {
                len: mid_end - mid_start,
                underline: Some(UnderlineStyle {
                    color: Some(run.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..run.clone()
            });
        }
        let post = r_end.saturating_sub(marked.end);
        if post > 0 {
            out.push(TextRun { len: post, ..run });
        }
    }
    out
}

/// Splits `runs` so any emoji grapheme covered by the active emoji pack is shaped with a
/// transparent foreground color. The text system preserves its advance width, wrapping, and caret
/// geometry, while [`super::element`] paints the pack's high-resolution image in its place.
fn hide_pack_emoji_runs(text: &str, runs: Vec<TextRun>, cx: &gpui::App) -> Vec<TextRun> {
    let mut emoji_ranges: Vec<Range<usize>> = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let end = diana_core::motion::next_grapheme(text, pos);
        if end <= pos {
            break;
        }
        let g = &text[pos..end];
        if !g.is_ascii() && crate::emoji_packs::pack_contains(g, cx) {
            emoji_ranges.push(pos..end);
        }
        pos = end;
    }
    if emoji_ranges.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + emoji_ranges.len() * 2);
    let mut run_start = 0;
    let mut emoji_idx = 0;
    for run in runs {
        let run_end = run_start + run.len;
        let mut cursor = run_start;
        while emoji_idx < emoji_ranges.len() && emoji_ranges[emoji_idx].end <= run_start {
            emoji_idx += 1;
        }
        let mut i = emoji_idx;
        while i < emoji_ranges.len() && emoji_ranges[i].start < run_end {
            let er = &emoji_ranges[i];
            let seg_start = er.start.max(cursor);
            let seg_end = er.end.min(run_end);
            if seg_start > cursor {
                out.push(TextRun {
                    len: seg_start - cursor,
                    ..run.clone()
                });
            }
            if seg_end > seg_start {
                out.push(TextRun {
                    len: seg_end - seg_start,
                    color: gpui::transparent_black(),
                    ..run.clone()
                });
            }
            cursor = seg_end;
            if er.end <= run_end {
                i += 1;
            } else {
                break;
            }
        }
        if cursor < run_end {
            out.push(TextRun {
                len: run_end - cursor,
                ..run
            });
        }
        run_start = run_end;
        emoji_idx = i;
    }
    out
}

impl EditorLayout {
    /// Sets each line's padding (blocks, headings, paragraphs and list items) and heights,
    /// and stacks the lines from the top.
    fn arranged(mut self, input: &LayoutInput, metrics: &BlockMetrics) -> EditorLayout {
        let typography = &input.setup.typography;
        let live = input.spans.is_some();
        let blocks = input.blocks;
        let callout_folds = input.callout_folds;
        // Compute callout fold state per run so folded body lines take zero height.
        let n = self.lines.len();
        let mut callout_starts: Vec<Option<usize>> = Vec::with_capacity(n);
        let mut callout_is_header: Vec<bool> = Vec::with_capacity(n);
        for line in &self.lines {
            let c = line.display.as_ref().and_then(|d| d.block.callout.as_ref());
            callout_starts.push(c.map(|c| c.start));
            callout_is_header.push(c.is_some_and(|c| c.header));
        }
        let mut callout_folded = vec![false; n];
        let mut callout_last_visible = vec![false; n];
        let mut idx = 0;
        while idx < n {
            let Some(c_start) = callout_starts[idx] else {
                idx += 1;
                continue;
            };
            let first = idx;
            while idx + 1 < n && callout_starts[idx + 1] == Some(c_start) {
                idx += 1;
            }
            let last = idx;
            let header = self.lines[first]
                .display
                .as_ref()
                .and_then(|d| d.block.callout.as_ref());
            let default_folded =
                header.is_some_and(|c| c.fold == diana_core::callout::CalloutFold::Collapsed);
            let any_body_revealed = (first + 1..=last).any(|j| {
                self.lines[j]
                    .display
                    .as_ref()
                    .and_then(|d| d.block.callout.as_ref())
                    .is_some_and(|c| c.revealed)
            });
            let folded = last > first
                && header
                    .is_some_and(|header| header.fold != diana_core::callout::CalloutFold::None)
                && !any_body_revealed
                && callout_folds
                    .get(&c_start)
                    .copied()
                    .unwrap_or(default_folded);
            if folded {
                for slot in &mut callout_folded[first + 1..=last] {
                    *slot = true;
                }
                callout_last_visible[first] = true;
            } else {
                callout_last_visible[last] = true;
            }
            idx += 1;
        }
        for (line, &folded) in self.lines.iter_mut().zip(&callout_folded) {
            line.callout_folded = folded;
        }

        let codes: Vec<bool> = self
            .lines
            .iter()
            .map(|l| l.code != CodeLine::None)
            .collect();
        let starts: Vec<bool> = self
            .lines
            .iter()
            .map(|l| l.display.as_ref().is_some_and(|d| d.block.code_start))
            .collect();
        let is_list: Vec<bool> = self
            .lines
            .iter()
            .enumerate()
            .map(|(idx, l)| {
                !codes[idx]
                    && !callout_is_header[idx]
                    && l.display.as_ref().is_some_and(|d| d.block.indent > 0)
            })
            .collect();
        let list_item_start: Vec<bool> = self
            .lines
            .iter()
            .enumerate()
            .map(|(idx, l)| {
                is_list[idx] && l.display.as_ref().is_some_and(|d| d.block.gutter.is_some())
            })
            .collect();
        let is_quote: Vec<bool> = self
            .lines
            .iter()
            .enumerate()
            .map(|(idx, l)| l.quote > 0 && !codes[idx] && !callout_is_header[idx])
            .collect();
        let is_hidden: Vec<bool> = self
            .lines
            .iter()
            .map(|l| {
                l.front_matter_hidden
                    || l.diagram_hidden
                    || l.card_hidden
                    || l.callout_folded
                    || l.code == CodeLine::HiddenFence
                    || l.table.as_ref().is_some_and(|t| t.delimiter)
            })
            .collect();
        let is_empty: Vec<bool> = self
            .lines
            .iter()
            .enumerate()
            .map(|(idx, l)| {
                l.len == 0
                    && !is_hidden[idx]
                    && !l.rule
                    && l.image.is_none()
                    && l.card.is_none()
                    && l.table.is_none()
                    && !codes[idx]
                    && callout_starts[idx].is_none()
                    && !is_quote[idx]
                    && !is_list[idx]
            })
            .collect();
        let is_plain_para: Vec<bool> = self
            .lines
            .iter()
            .enumerate()
            .map(|(idx, l)| {
                !is_hidden[idx]
                    && !is_empty[idx]
                    && !codes[idx]
                    && callout_starts[idx].is_none()
                    && !is_list[idx]
                    && !is_quote[idx]
                    && l.table.is_none()
                    && l.image.is_none()
                    && l.card.is_none()
                    && !l.rule
                    && l.display.as_ref().is_none_or(|d| d.heading == 0)
            })
            .collect();
        let bm = px(typography.block_margin.max(0.0));
        let para_gap = px(typography.paragraph_spacing.max(0.0));
        let list_gap = px(typography.list_item_spacing.max(0.0));
        let mut y = Pixels::ZERO;
        let mut seen_content = false;
        let mut previous_diagram = None;
        for (i, line) in self.lines.iter_mut().enumerate() {
            let diagram = line.diagram_block.map(|(start, _)| start);
            let diagram_start = diagram.is_some() && diagram != previous_diagram;
            let code_start = codes[i] && (i == 0 || !codes[i - 1] || starts[i]);
            previous_diagram = diagram;
            let table = line.table.as_ref().map(|t| t.delimiter);
            let image_height = line.image.as_ref().map(|s| s.height);
            let card_height = line.card.as_ref().map(|s| s.height);
            let rows_height = match (table, image_height, card_height) {
                _ if line.callout_folded => Pixels::ZERO,
                (_, Some(h), _) => h,
                (_, _, Some(h)) => h,
                // the `|---|` row is not drawn: the header's bottom border stands for it
                (Some(true), _, _) => Pixels::ZERO,
                (Some(false), _, _) => line
                    .cells
                    .iter()
                    .map(|c| c.shaped.size(line.line_height).height)
                    .fold(line.line_height, Pixels::max),
                // a hidden fence or hidden front matter takes no vertical space
                (None, None, None)
                    if line.front_matter_hidden
                        || line.diagram_hidden
                        || line.card_hidden
                        || line.code == CodeLine::HiddenFence =>
                {
                    Pixels::ZERO
                }
                (None, None, None) => line
                    .shaped
                    .as_ref()
                    .map_or(line.height - line.pad_top - line.pad_bottom, |s| {
                        s.size(line.line_height).height
                    }),
            };
            let table_pad = match table {
                Some(false) => metrics.table_cell_padding * 0.4,
                _ => Pixels::ZERO,
            };
            let heading_level = line.display.as_ref().map_or(0, |d| d.heading);
            let (heading_top, heading_bottom) = super::style::heading_padding(
                heading_level,
                metrics.code_padding_x,
                typography.heading_spacing,
            );
            line.pad_top = if line.callout_folded {
                Pixels::ZERO
            } else if callout_is_header[i] {
                metrics.callout_margin + metrics.callout_padding_y
            } else if image_height.is_some() || card_height.is_some() {
                metrics.image_padding
            } else if table.is_some() {
                table_pad
            } else if code_start {
                let label = line
                    .display
                    .as_ref()
                    .is_some_and(|d| d.block.code_label.is_some());
                metrics.code_margin
                    + metrics.code_padding_y
                    + if label {
                        metrics.code_label_band
                    } else {
                        Pixels::ZERO
                    }
            } else if heading_level > 0 && seen_content {
                heading_top
            } else if live && line.rule && seen_content {
                bm * 0.6
            } else if live
                && y > Pixels::ZERO
                && ((is_list[i] && (i == 0 || (!is_list[i - 1] && !is_empty[i - 1])))
                    || (is_quote[i] && (i == 0 || (!is_quote[i - 1] && !is_empty[i - 1]))))
            {
                bm * 0.5
            } else {
                Pixels::ZERO
            };
            let is_code_end = codes[i] && (i + 1 == codes.len() || !codes[i + 1] || starts[i + 1]);
            line.pad_bottom = if line.callout_folded {
                Pixels::ZERO
            } else if callout_last_visible[i] {
                let inner_bottom = if is_code_end {
                    metrics.code_padding_y
                } else if image_height.is_some() || card_height.is_some() {
                    metrics.image_padding
                } else if table.is_some() {
                    table_pad
                } else {
                    Pixels::ZERO
                };
                inner_bottom + metrics.callout_margin + metrics.callout_padding_y
            } else if callout_is_header[i] {
                // small breathing room between callout title bar and its first body line
                metrics.callout_padding_y * 0.45
            } else if image_height.is_some() || card_height.is_some() {
                metrics.image_padding
            } else if table.is_some() {
                table_pad
            } else if is_code_end {
                metrics.code_margin + metrics.code_padding_y
            } else if heading_level > 0 {
                heading_bottom
            } else if live && line.rule {
                bm * 0.6
            } else if live && is_list[i] {
                if i + 1 < n && list_item_start[i + 1] {
                    if line.len > 0 { list_gap } else { Pixels::ZERO }
                } else if i + 1 < n && is_list[i + 1] {
                    Pixels::ZERO
                } else if i + 1 < n && !is_empty[i + 1] {
                    bm * 0.6
                } else {
                    Pixels::ZERO
                }
            } else if live && is_quote[i] {
                if i + 1 < n && !is_quote[i + 1] && !is_empty[i + 1] {
                    bm * 0.6
                } else {
                    Pixels::ZERO
                }
            } else if live && is_plain_para[i] {
                if i + 1 < n && !is_empty[i + 1] && !is_hidden[i + 1] {
                    para_gap
                } else {
                    Pixels::ZERO
                }
            } else {
                Pixels::ZERO
            };
            line.table_handle_band = if line.table.as_ref().is_some_and(|table| table.header)
                && line
                    .display
                    .as_ref()
                    .and_then(|d| d.block.callout.as_ref())
                    .is_none()
                && blocks
                    .binary_search_by_key(&line.start, |block| block.range.start)
                    .is_ok_and(|index| {
                        blocks[index].kind == diana_core::block_edit::BlockKind::Table
                    }) {
                px(BlockMetrics::TABLE_HANDLE_BAND)
            } else {
                Pixels::ZERO
            };
            line.pad_top += line.table_handle_band;
            if diagram_start && line.diagram_start.is_some() {
                // Keep the switcher above a rendered image, where it would cover the diagram.
                line.pad_top += px(DIAGRAM_SWITCHER_HEIGHT + DIAGRAM_SWITCHER_INSET);
            } else if code_start && line.code == CodeLine::HiddenFence {
                // The hidden opening fence carries the language label and copy control.
                line.pad_top = line
                    .pad_top
                    .max(metrics.code_margin + px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE));
            }
            if let Some(slot) = &line.diagram_preview {
                line.pad_bottom += slot.height + metrics.image_padding * 2.0;
            }
            let control_row_height = if callout_is_header[i] {
                px(BLOCK_CONTROL_SIZE)
            } else if code_start && line.code != CodeLine::HiddenFence {
                metrics.code_margin + px(BLOCK_CONTROL_INSET + BLOCK_CONTROL_SIZE) - line.pad_top
            } else if diagram_start && line.diagram_start.is_none() && !code_start {
                px(DIAGRAM_SWITCHER_INSET + DIAGRAM_SWITCHER_HEIGHT) - line.pad_top
            } else {
                Pixels::ZERO
            };
            let rows_height = rows_height.max(control_row_height);
            line.height = rows_height + line.pad_top + line.pad_bottom;
            line.y = y;
            y += line.height;
            if !is_hidden[i] && !is_empty[i] {
                seen_content = true;
            }
        }
        self.total_height = y;
        if typography.list_style == ListStyle::DiamondGuides
            && let Some(spans) = input.spans
        {
            self.list_guides = self.find_list_guides(spans, input.text);
        }
        self.code_boxes = self.find_code_boxes(metrics);
        self.callout_boxes = self.find_callout_boxes(metrics);
        self.diagram_boxes = self.find_diagram_boxes(metrics);
        self.card_boxes = self.find_card_boxes();
        self.block_boxes = blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let first = self.line_for_index(block.range.start)?;
                let last = self.line_for_index(block.range.end - 1)?;
                Some(BlockBox {
                    index,
                    top: self.lines[first].y,
                    bottom: self.lines[last].y + self.lines[last].height,
                    first,
                    last,
                })
            })
            .collect();
        self.table_boxes = self
            .block_boxes
            .iter()
            .filter_map(|block| {
                let first = &self.lines[block.first];
                if first.table_handle_band == Pixels::ZERO {
                    return None;
                }
                let mut left = Pixels::ZERO;
                let columns = first
                    .table
                    .as_ref()?
                    .columns
                    .iter()
                    .map(|&width| {
                        let range = (left, left + width);
                        left += width;
                        range
                    })
                    .collect();
                let rows = self.lines[block.first..=block.last]
                    .iter()
                    .filter(|line| line.table.as_ref().is_some_and(|table| !table.delimiter))
                    .map(|line| (line.y + line.table_handle_band, line.y + line.height))
                    .collect();
                Some(TableBox {
                    start: first.start,
                    band_top: first.y,
                    rows,
                    columns,
                })
            })
            .collect();
        self
    }

    fn find_list_guides(&self, spans: &[Span], text: &str) -> Vec<ListGuide> {
        let delimiter = |item: &Span| {
            text.get(item.markers.first()?.range.clone())?
                .trim_start()
                .chars()
                .next()
        };
        let items: Vec<_> = spans
            .iter()
            .filter_map(|span| match span.kind {
                SpanKind::ListItem { ordered, depth } => Some((span, ordered, depth)),
                _ => None,
            })
            .collect();
        items
            .windows(2)
            .filter_map(|pair| {
                let (parent, ordered, depth) = pair[0];
                let (child, _, child_depth) = pair[1];
                if ordered || child_depth <= depth || child.range.start >= parent.range.end {
                    return None;
                }
                let first = self.line_for_index(parent.range.start)?;
                let first_line = &self.lines[first];
                let indent = first_line.diamond_indent()?;
                if first_line.callout_folded {
                    return None;
                }
                let mut last = self.line_for_index(parent.range.end - 1)?;
                while last > first && self.lines[last].len == 0 {
                    last -= 1;
                }
                let sibling =
                    items.partition_point(|(item, _, _)| item.range.start < parent.range.end);
                let next = items
                    .get(sibling)
                    .and_then(|(item, ordered, sibling_depth)| {
                        let index = self.line_for_index(item.range.start)?;
                        let line = &self.lines[index];
                        (!ordered
                            && *sibling_depth == depth
                            && delimiter(item) == delimiter(parent)
                            && text
                                .get(parent.range.end..item.range.start)?
                                .trim()
                                .is_empty()
                            && line.x == first_line.x
                            && line.diamond_indent() == Some(indent)
                            && !line.callout_folded)
                            .then_some(index)
                    });
                (last > first).then_some(ListGuide {
                    first,
                    last: next.unwrap_or(last),
                    ends_at_marker: next.is_some(),
                })
            })
            .collect()
    }

    pub fn table_at(&self, point: Point<Pixels>) -> Option<&TableBox> {
        let index = self
            .table_boxes
            .partition_point(|table| table.bottom() <= point.y);
        self.table_boxes
            .get(index)
            .filter(|table| table.contains(point))
    }

    pub fn table_starting_at(&self, start: usize) -> Option<&TableBox> {
        let index = self
            .table_boxes
            .binary_search_by_key(&start, |table| table.start)
            .ok()?;
        self.table_boxes.get(index)
    }

    pub fn block_at(&self, y: Pixels) -> Option<&BlockBox> {
        let index = self.block_boxes.partition_point(|block| block.bottom <= y);
        self.block_boxes.get(index).filter(|block| block.top <= y)
    }

    /// Visual line range and vertical bounds `(first, last, top, bottom)` for block `index`,
    /// expanding a callout header to cover the entire callout card (header + body).
    pub(super) fn block_visual_span(&self, index: usize) -> Option<(usize, usize, Pixels, Pixels)> {
        let block = self.block_boxes.iter().find(|b| b.index == index)?;
        if let Some(c) = self.callout_boxes.iter().find(|c| c.first == block.first) {
            let bottom = if c.folded {
                let header = &self.lines[c.first];
                header.y + header.height
            } else {
                let last_line = &self.lines[c.last];
                (last_line.y + last_line.height).max(c.bottom)
            };
            Some((c.first, c.last, block.top, bottom))
        } else {
            Some((block.first, block.last, block.top, block.bottom))
        }
    }

    /// Returns the callout enclosing `block` when `block` is a child inside a callout (not its
    /// header).
    pub(super) fn enclosing_callout(&self, block: &BlockBox) -> Option<&CalloutBox> {
        self.callout_boxes
            .iter()
            .find(|c| c.first < block.first && block.last <= c.last)
    }

    /// Resolves the explicit [`diana_core::block_edit::DropTarget`] for a block drag at content
    /// coordinate `y`. The document stays stationary during block drags, so hit-testing and the
    /// painted drop indicator share exact 1:1 coordinates.
    pub fn hit_drop_target(
        &self,
        y: Pixels,
        from: usize,
        protect_front: bool,
    ) -> Option<diana_core::block_edit::DropTarget> {
        use diana_core::block_edit::DropTarget;
        let moving = self.block_boxes.get(from)?;
        let moving_callout = self.callout_boxes.iter().any(|c| c.first == moving.first);
        let min_top_level = usize::from(protect_front);

        // 1. Inside an unfolded callout card (unless dragging another callout).
        if !moving_callout
            && let Some(c) = self
                .callout_boxes
                .iter()
                .find(|c| !c.folded && c.top <= y && y <= c.bottom)
            && let Some(callout_idx) = self.block_boxes.iter().position(|b| b.first == c.first)
        {
            let top_edge_zone = c.top + (c.header_bottom - c.top) * 0.35;
            if y < top_edge_zone {
                return Some(DropTarget::TopLevel {
                    before: callout_idx.max(min_top_level),
                });
            }
            let mut group_end = callout_idx + 1;
            while group_end < self.block_boxes.len() && self.block_boxes[group_end].last <= c.last {
                group_end += 1;
            }
            let children = &self.block_boxes[callout_idx + 1..group_end];
            let offset = children.partition_point(|b| (b.top + b.bottom) * 0.5 < y);
            return Some(DropTarget::InsideCallout {
                callout: callout_idx,
                before: callout_idx + 1 + offset,
            });
        }

        // 2. Top-level slot: each callout counts as one unit spanning its full card height.
        let mut i = 0;
        while i < self.block_boxes.len() {
            let b = &self.block_boxes[i];
            if let Some(c) = self.callout_boxes.iter().find(|c| c.first == b.first) {
                let mut group_end = i + 1;
                while group_end < self.block_boxes.len()
                    && self.block_boxes[group_end].last <= c.last
                {
                    group_end += 1;
                }
                if (c.top + c.bottom) * 0.5 >= y {
                    return Some(DropTarget::TopLevel {
                        before: i.max(min_top_level),
                    });
                }
                i = group_end;
            } else {
                if (b.top + b.bottom) * 0.5 >= y {
                    return Some(DropTarget::TopLevel {
                        before: i.max(min_top_level),
                    });
                }
                i += 1;
            }
        }
        Some(DropTarget::TopLevel {
            before: self.block_boxes.len().max(min_top_level),
        })
    }

    /// Returns `(callout_start_byte, first_line_to_shift)` when `target` drops inside a callout,
    /// so the callout container can smoothly expand to welcome the dragged block.
    pub(super) fn callout_expand_anchor(
        &self,
        target: diana_core::block_edit::DropTarget,
    ) -> Option<(usize, usize)> {
        let diana_core::block_edit::DropTarget::InsideCallout { callout, before } = target else {
            return None;
        };
        let header = self.block_boxes.get(callout)?;
        let c = self
            .callout_boxes
            .iter()
            .find(|c| c.first == header.first)?;
        let mut group_end = callout + 1;
        while group_end < self.block_boxes.len() && self.block_boxes[group_end].last <= c.last {
            group_end += 1;
        }
        let shift_from = if before < group_end {
            self.block_boxes[before].first
        } else {
            c.last + 1
        };
        Some((c.start, shift_from))
    }

    /// Visual geometry for the drop indicator line of `target` in content coordinates.
    /// `callout_expand` is the current smooth expansion height of the target callout (`0` when
    /// not expanded).
    pub(super) fn drop_indicator(
        &self,
        target: diana_core::block_edit::DropTarget,
        width: Pixels,
        metrics: &BlockMetrics,
        callout_expand: Pixels,
    ) -> Option<DropIndicator> {
        use diana_core::block_edit::DropTarget;
        match target {
            DropTarget::InsideCallout { callout, before } => {
                let header = self.block_boxes.get(callout)?;
                let c = self
                    .callout_boxes
                    .iter()
                    .find(|c| c.first == header.first)?;
                let mut group_end = callout + 1;
                while group_end < self.block_boxes.len()
                    && self.block_boxes[group_end].last <= c.last
                {
                    group_end += 1;
                }
                let y = if callout + 1 == group_end {
                    (c.header_bottom + c.bottom + callout_expand) * 0.5
                } else if before <= callout + 1 {
                    let first_child = &self.block_boxes[callout + 1];
                    (c.header_bottom + first_child.top + callout_expand) * 0.5
                } else if before >= group_end {
                    c.bottom + callout_expand * 0.5 - metrics.callout_padding_y * 0.5
                } else {
                    let prev = &self.block_boxes[before - 1];
                    let next = &self.block_boxes[before];
                    (prev.bottom + next.top + callout_expand) * 0.5
                };
                let left = metrics.callout_padding_x;
                let right = (width - metrics.callout_padding_x).max(left + px(20.0));
                Some(DropIndicator {
                    y,
                    left,
                    right,
                    highlight_callout: Some(c.start),
                })
            }
            DropTarget::TopLevel { before } => {
                let prev_bottom = before.checked_sub(1).and_then(|idx| {
                    let prev = self.block_boxes.get(idx)?;
                    let callout_bottom = self
                        .callout_boxes
                        .iter()
                        .find(|c| c.first <= prev.first && prev.last <= c.last)
                        .map(|c| c.bottom);
                    Some(callout_bottom.unwrap_or(prev.bottom))
                });
                let next_top = self.block_boxes.get(before).map(|next| {
                    self.callout_boxes
                        .iter()
                        .find(|c| c.first == next.first)
                        .map_or(next.top, |c| c.top)
                });
                let y = match (prev_bottom, next_top) {
                    (Some(pb), Some(nt)) => (pb + nt) * 0.5,
                    (None, Some(nt)) => (nt - px(4.0)).max(px(1.0)),
                    (Some(pb), None) => pb + px(4.0),
                    (None, None) => px(2.0),
                };
                // Align the indicator left edge to nested list indentation when dropping inside
                // an indented list level.
                let list_indent = |idx: usize| -> Pixels {
                    let Some(block) = self.block_boxes.get(idx) else {
                        return Pixels::ZERO;
                    };
                    let Some(line) = self.lines.get(block.first) else {
                        return Pixels::ZERO;
                    };
                    let is_list = line
                        .display
                        .as_ref()
                        .is_some_and(|d| d.block.gutter.is_some());
                    if is_list && line.x > metrics.gutter_width {
                        (line.x - metrics.gutter_width).max(Pixels::ZERO)
                    } else {
                        Pixels::ZERO
                    }
                };
                let next_indent = list_indent(before);
                let prev_indent = before.checked_sub(1).map_or(Pixels::ZERO, list_indent);
                let left = if next_indent > Pixels::ZERO {
                    next_indent
                } else if prev_indent > Pixels::ZERO && self.block_boxes.get(before).is_some() {
                    prev_indent.min(next_indent)
                } else {
                    Pixels::ZERO
                };
                Some(DropIndicator {
                    y,
                    left,
                    right: width,
                    highlight_callout: None,
                })
            }
        }
    }

    pub(super) fn drag_geometry(
        &self,
        source: super::Handle,
        width: Pixels,
    ) -> Option<DragGeometry> {
        use super::{Handle, TableHandle};
        match source {
            Handle::Block(from) => {
                let block = self.block_boxes.get(from)?;
                // Dragging a callout's header lifts the entire callout card (header + all body
                // blocks) as one unit.
                let callout = self.callout_boxes.iter().find(|c| c.first == block.first);
                let (group_len, top, bottom, first, last) = match callout {
                    Some(c) => {
                        let mut end = from + 1;
                        while end < self.block_boxes.len() && self.block_boxes[end].last <= c.last {
                            end += 1;
                        }
                        let last_line = &self.lines[c.last];
                        let bottom =
                            (last_line.y + last_line.height).max(self.block_boxes[end - 1].bottom);
                        (end - from, block.top, bottom, c.first, c.last)
                    }
                    None => (1, block.top, block.bottom, block.first, block.last),
                };
                let height = bottom - top;
                let gap = self.block_boxes.get(from + group_len).map_or_else(
                    || {
                        from.checked_sub(1)
                            .map_or(Pixels::ZERO, |i| top - self.block_boxes[i].bottom)
                    },
                    |next| next.top - bottom,
                );
                Some(DragGeometry {
                    from,
                    group_len,
                    count: self.block_boxes.len(),
                    extent: height + gap.max(Pixels::ZERO),
                    bounds: Bounds::new(point(Pixels::ZERO, top), size(width, height)),
                    first,
                    last,
                })
            }
            Handle::Table(start, handle) => {
                let table = self.table_starting_at(start)?;
                let header = self.line_for_index(start)?;
                let (from, count, extent, bounds, first, last) = match handle {
                    TableHandle::Row(row) => {
                        let &(top, bottom) = table.rows.get(row)?;
                        let height = bottom - top;
                        let line = header + row + 1; // skip the delimiter
                        (
                            row,
                            table.rows.len(),
                            height,
                            Bounds::new(point(Pixels::ZERO, top), size(table.right(), height)),
                            line,
                            line,
                        )
                    }
                    TableHandle::Column(column) => {
                        let &(left, right) = table.columns.get(column)?;
                        let width = right - left;
                        (
                            column,
                            table.columns.len(),
                            width,
                            Bounds::new(
                                point(left, table.top()),
                                size(width, table.bottom() - table.top()),
                            ),
                            header,
                            header + table.rows.len(),
                        )
                    }
                };
                Some(DragGeometry {
                    from,
                    group_len: 1,
                    count,
                    extent,
                    bounds,
                    first,
                    last,
                })
            }
        }
    }

    /// Vertical `(top, bottom)` band of a block's drag/menu handle in content coordinates,
    /// aligned with the first line of text (past any top padding such as heading spacing).
    pub fn handle_band(&self, block: &BlockBox) -> (Pixels, Pixels) {
        let Some(line) = self.lines[block.first..=block.last]
            .iter()
            .find(|line| line.height > Pixels::ZERO)
        else {
            return (block.top, block.top + self.line_height);
        };
        if line.code == CodeLine::HiddenFence {
            let top = line.y + px(6.0);
            return (top, top + self.line_height.max(px(16.0)));
        }
        let top = line.y + line.pad_top;
        let h = if line.image.is_some() {
            self.line_height.max(px(16.0))
        } else {
            line.line_height.max(px(12.0))
        };
        (top, top + h)
    }

    /// One box per run of code lines, inset by the block's outer margin.
    fn find_code_boxes(&self, metrics: &BlockMetrics) -> Vec<CodeBox> {
        let mut boxes: Vec<CodeBox> = Vec::new();
        let mut open = false;
        for (i, line) in self.lines.iter().enumerate() {
            if line.code == CodeLine::None || line.callout_folded {
                open = false;
                continue;
            }
            let callout_start = line
                .display
                .as_ref()
                .and_then(|d| d.block.callout.as_ref())
                .map(|c| c.start);
            let is_callout_last = callout_start.is_some_and(|cs| {
                self.lines.get(i + 1).is_none_or(|next| {
                    next.callout_folded
                        || next
                            .display
                            .as_ref()
                            .and_then(|d| d.block.callout.as_ref())
                            .is_none_or(|nc| nc.start != cs)
                })
            });
            let preview_extra = line
                .diagram_preview
                .as_ref()
                .map_or(Pixels::ZERO, |s| s.height + metrics.image_padding * 2.0);
            let trailing_margin = if is_callout_last {
                metrics.callout_margin + metrics.callout_padding_y
            } else {
                metrics.code_margin
            };
            let bottom = line.y + line.height - trailing_margin - preview_extra;
            // a block that starts right under another one is a box of its own
            let starts = line.display.as_ref().is_some_and(|d| d.block.code_start);
            match boxes.last_mut().filter(|_| open && !starts) {
                Some(b) => {
                    b.bottom = bottom;
                    b.last = i;
                }
                None => {
                    open = true;
                    boxes.push(CodeBox {
                        left: (line.x - metrics.code_padding_x).max(Pixels::ZERO),
                        right_inset: if callout_start.is_some() {
                            metrics.callout_padding_x
                        } else {
                            Pixels::ZERO
                        },
                        top: line.y + metrics.code_margin,
                        bottom,
                        first: i,
                        last: i,
                        label: line
                            .display
                            .as_ref()
                            .and_then(|d| d.block.code_label.clone()),
                        callout_start,
                    });
                }
            }
        }
        boxes
    }

    /// One box per Mermaid / PlantUML / Math block (regardless of `Source` / `Both` / `Rendered`).
    fn find_diagram_boxes(&self, metrics: &BlockMetrics) -> Vec<DiagramBox> {
        let mut boxes: Vec<DiagramBox> = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let Some((start, mode)) = line.diagram_block else {
                continue;
            };
            let top = line.y;
            let bottom = line.y + line.height;
            match boxes.last_mut().filter(|b| b.start == start) {
                Some(b) => {
                    b.bottom = bottom;
                    b.last = i;
                }
                None => boxes.push(DiagramBox {
                    start,
                    first: i,
                    last: i,
                    top,
                    bottom,
                    mode,
                    controls_top: top
                        + if line.code != CodeLine::None {
                            metrics.code_margin
                        } else {
                            Pixels::ZERO
                        },
                    has_code: line.code != CodeLine::None,
                }),
            }
        }
        boxes
    }

    /// The diagram/math block containing `at` (editor coordinates), if any.
    pub fn diagram_box_at(&self, at: Point<Pixels>) -> Option<&DiagramBox> {
        if at.x < Pixels::ZERO {
            return None;
        }
        self.diagram_boxes
            .iter()
            .find(|b| b.top <= at.y && at.y <= b.bottom)
    }

    fn find_card_boxes(&self) -> Vec<CardBox> {
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                let slot = line.card.as_ref()?;
                let inset = if line.x > Pixels::ZERO {
                    Pixels::ZERO
                } else {
                    px(super::image::INSET)
                };
                let origin = point(line.x + inset, line.y + line.pad_top);
                Some(CardBox {
                    start: slot.start,
                    line: i,
                    rect: Bounds::new(origin, size(slot.width, slot.height)),
                })
            })
            .collect()
    }

    /// The rendered link card containing `at` (editor coordinates), if any.
    pub fn card_box_at(&self, at: Point<Pixels>) -> Option<&CardBox> {
        self.card_boxes.iter().find(|b| b.rect.contains(&at))
    }

    /// The rendered link card slot whose block starts at `offset`, if any.
    pub fn card_at_start(&self, offset: usize) -> Option<&CardBox> {
        self.card_boxes.iter().find(|b| b.start == offset)
    }
    /// The line holding source offset `index` when that line is a picture (or a rendered
    /// diagram/math block shown as an image rather than source), else `None`.
    pub fn picture_line_index(&self, index: usize) -> Option<usize> {
        let i = self.line_for_index(index)?;
        if self.lines[i]
            .display
            .as_ref()
            .is_some_and(|d| d.block.image.is_some())
        {
            return Some(i);
        }
        let (start, DiagramView::Rendered) = self.lines[i].diagram_block? else {
            return None;
        };
        let dbox = self.diagram_boxes.iter().find(|b| b.start == start)?;
        self.lines[dbox.first].image.as_ref()?;
        Some(dbox.first)
    }

    /// Source byte range of the rendered diagram/math block containing `index`, when in
    /// `DiagramView::Rendered` mode with a drawn image.
    pub fn rendered_diagram_range(&self, index: usize) -> Option<Range<usize>> {
        let i = self.line_for_index(index)?;
        let (start, DiagramView::Rendered) = self.lines[i].diagram_block? else {
            return None;
        };
        let dbox = self.diagram_boxes.iter().find(|b| b.start == start)?;
        self.lines[dbox.first].image.as_ref()?;
        let first = &self.lines[dbox.first];
        let last = &self.lines[dbox.last];
        Some(first.start..(last.start + last.len))
    }

    /// The line whose picture is under `at` (editor coordinates), if it is drawn there.
    pub fn image_at(&self, at: Point<Pixels>) -> Option<usize> {
        self.lines.iter().position(|line| {
            !line.callout_folded
                && line.image.as_ref().is_some_and(|slot| {
                    let (left, top) = (line.x + px(super::image::INSET), line.y + line.pad_top);
                    at.x >= left
                        && at.x <= left + slot.width
                        && at.y >= top
                        && at.y <= top + slot.height
                })
        })
    }

    /// One card per callout block, inset by its outer margin.
    fn find_callout_boxes(&self, metrics: &BlockMetrics) -> Vec<CalloutBox> {
        let mut boxes = Vec::new();
        let n = self.lines.len();
        let mut i = 0;
        while i < n {
            let Some(c) = self.lines[i]
                .display
                .as_ref()
                .and_then(|d| d.block.callout.as_ref())
            else {
                i += 1;
                continue;
            };
            let first = i;
            let start = c.start;
            while i + 1 < n
                && self.lines[i + 1]
                    .display
                    .as_ref()
                    .and_then(|d| d.block.callout.as_ref())
                    .is_some_and(|next| next.start == start)
            {
                i += 1;
            }
            let last = i;
            let header_line = &self.lines[first];
            let folded = last > first && self.lines[first + 1].callout_folded;
            let bottom_line = if folded {
                header_line
            } else {
                &self.lines[last]
            };
            boxes.push(CalloutBox {
                start,
                top: header_line.y + metrics.callout_margin,
                bottom: bottom_line.y + bottom_line.height - metrics.callout_margin,
                header_top: header_line.y + header_line.pad_top,
                header_bottom: header_line.y + header_line.height - header_line.pad_bottom,
                first,
                last,
                color: c.color,
                icon: c.icon.clone(),
                title: c.title.clone(),
                fold: c.fold,
                folded,
            });
            i += 1;
        }
        boxes
    }

    /// The callout box under `at` (content space) in an editor `width` wide.
    pub fn callout_box_at(&self, at: Point<Pixels>, width: Pixels) -> Option<&CalloutBox> {
        if at.x < Pixels::ZERO || at.x > width {
            return None;
        }
        self.callout_boxes
            .iter()
            .find(|b| b.top <= at.y && at.y <= b.bottom)
    }

    /// The code box under `at` (content space) in an editor `width` wide.
    pub fn code_box_at(&self, at: Point<Pixels>, width: Pixels) -> Option<&CodeBox> {
        if at.x < Pixels::ZERO || at.x > width {
            return None;
        }
        self.code_boxes.iter().find(|b| {
            b.left <= at.x && at.x <= width - b.right_inset && b.top <= at.y && at.y <= b.bottom
        })
    }

    pub fn copy_button_bounds(&self, code: &CodeBox, width: Pixels) -> Bounds<Pixels> {
        let mut button = code.copy_button(width);
        if let Some((start, _)) = self.lines[code.first].diagram_block
            && let Some(diagram) = self
                .diagram_boxes
                .iter()
                .find(|diagram| diagram.start == start)
        {
            let switcher = diagram.switcher_bounds(width);
            button.origin.x = switcher.left() - button.size.width - px(BLOCK_CONTROL_GAP);
            button.origin.y = switcher.top();
        }
        button
    }

    /// The code of a block as it would be copied: its code lines (not the fences) one per line.
    /// For code blocks nested inside a callout or quote, the enclosing quote prefix is stripped.
    /// `None` for a block without any (an empty one).
    pub fn code_text(&self, text: &str, code_box: &CodeBox) -> Option<String> {
        let open_line = &self.lines[code_box.first];
        let open_src = &text[open_line.start..open_line.start + open_line.len];
        let quote_depth = open_src
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'>'))
            .filter(|&b| b == b'>')
            .count();
        let lines: Vec<&str> = self.lines[code_box.first..=code_box.last]
            .iter()
            .filter(|l| {
                l.display
                    .as_ref()
                    .is_some_and(|d| d.block.code == CodeLine::Content)
            })
            .map(|l| {
                let raw = &text[l.start..l.start + l.len];
                if quote_depth == 0 {
                    return raw;
                }
                let bytes = raw.as_bytes();
                let (mut i, mut d) = (0, 0);
                while d < quote_depth {
                    let mut j = i;
                    while j < i + 3 && bytes.get(j) == Some(&b' ') {
                        j += 1;
                    }
                    if bytes.get(j) != Some(&b'>') {
                        break;
                    }
                    j += 1;
                    d += 1;
                    if bytes.get(j) == Some(&b' ') {
                        j += 1;
                    }
                    i = j;
                }
                &raw[i..]
            })
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    pub(crate) fn line_for_index(&self, index: usize) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        Some(
            self.lines
                .partition_point(|l| l.start <= index)
                .saturating_sub(1),
        )
    }

    /// Row height of the line holding source offset `index`.
    pub fn line_height_at(&self, index: usize) -> Pixels {
        self.line_for_index(index).map_or(self.line_height, |i| {
            let line = &self.lines[i];
            let content = line.height - line.pad_top - line.pad_bottom;
            if content > Pixels::ZERO {
                line.line_height.min(content)
            } else {
                line.line_height
            }
        })
    }

    /// Top-left of the caret slot for source offset `index`.
    pub fn position_for_index(&self, index: usize) -> Point<Pixels> {
        let Some(i) = self.line_for_index(index) else {
            return point(Pixels::ZERO, Pixels::ZERO);
        };
        let line = &self.lines[i];
        if line.table.is_some() {
            let Some((cell, local)) = line.cell_for_index(index) else {
                return point(line.x, line.y + line.pad_top); // the delimiter row
            };
            let shown = cell.display.display_from_source(local);
            let at = cell
                .shaped
                .position_for_index(shown, line.line_height)
                .unwrap_or_default();
            return point(cell.x + at.x, line.y + line.pad_top + at.y);
        }
        let local = index.saturating_sub(line.start).min(line.len);
        let shown = line
            .display
            .as_ref()
            .map_or(local, |d| d.display_from_source(local));
        let at = line
            .shaped
            .as_ref()
            .and_then(|s| s.position_for_index(shown, line.line_height))
            .unwrap_or_default();
        point(at.x + line.x, at.y + line.y + line.pad_top)
    }

    /// Closest source offset to a content-space point (clamped to the text).
    pub fn index_for_position(&self, pt: Point<Pixels>) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let y = pt.y.max(Pixels::ZERO);
        let i = self.lines.partition_point(|l| l.y <= y).saturating_sub(1);
        let line = &self.lines[i];
        if line.front_matter_hidden {
            return line.start + line.len;
        }
        if let Some(start) = line.diagram_start {
            return start;
        }
        if let Some(table) = &line.table {
            // the thin delimiter row has no cells: use the row nearest to the point
            let line = if table.delimiter {
                let upper = y < line.y + line.height * 0.5;
                let neighbor = if upper { i.checked_sub(1) } else { Some(i + 1) };
                match neighbor.and_then(|j| self.lines.get(j)) {
                    Some(l) if l.table.as_ref().is_some_and(|t| !t.delimiter) => l,
                    _ => return line.start,
                }
            } else {
                line
            };
            let table = line.table.as_ref().unwrap_or(table);
            if line.cells.is_empty() {
                return line.start;
            }
            let column = column_at(&table.columns, (pt.x - table.left).max(Pixels::ZERO))
                .min(line.cells.len() - 1);
            let cell = &line.cells[column];
            let rows = (line.height - line.pad_top - line.pad_bottom).max(px(1.0));
            let local_y = (y - line.y - line.pad_top)
                .min(rows - px(1.0))
                .max(Pixels::ZERO);
            let shown = match cell
                .shaped
                .closest_index_for_position(point(pt.x - cell.x, local_y), line.line_height)
            {
                Ok(i) | Err(i) => i,
            };
            return cell.source_start + cell.display.source_from_display(shown);
        }
        let rows = (line.height - line.pad_top - line.pad_bottom).max(px(1.0));
        let local_y = (y - line.y - line.pad_top)
            .min(rows - px(1.0))
            .max(Pixels::ZERO);
        let shown =
            match line.shaped.as_ref().map(|s| {
                s.closest_index_for_position(point(pt.x - line.x, local_y), line.line_height)
            }) {
                Some(Ok(i) | Err(i)) => i,
                None => 0, // not shaped: far from the screen, the line start will do
            };
        let local = line
            .display
            .as_ref()
            .map_or(shown, |d| d.source_from_display(shown));
        line.start + local.min(line.len)
    }

    /// Source offset of the first line not hidden by rendered front matter.
    pub fn first_visible_offset(&self) -> usize {
        self.lines
            .iter()
            .find(|l| !l.front_matter_hidden)
            .map(|l| l.start)
            .unwrap_or_else(|| self.lines.last().map_or(0, |l| l.start + l.len))
    }

    /// The offset one display row above `index`, near horizontal position `x`.
    pub fn index_above(&self, index: usize, x: Pixels) -> usize {
        let at = self.position_for_index(index);
        if at.y <= Pixels::ZERO {
            return self.first_visible_offset();
        }
        // A table row, picture, or the first visual row of a line with top padding (e.g. a code
        // block) steps directly above the line's box so its padding never traps the caret.
        let above = match self.line_for_index(index).map(|i| &self.lines[i]) {
            Some(l)
                if l.table.is_some() || l.image.is_some() || at.y <= l.y + l.pad_top + px(0.5) =>
            {
                if l.y <= Pixels::ZERO {
                    return self.first_visible_offset();
                }
                l.y - px(1.0)
            }
            _ => at.y - px(1.0),
        };
        let y = self.past_delimiter(above.max(Pixels::ZERO), true);
        self.index_for_position(point(x, y))
    }

    /// The offset one display row below `index`, near horizontal position `x`.
    pub fn index_below(&self, index: usize, x: Pixels, text_len: usize) -> usize {
        let at = self.position_for_index(index);
        let row = self.line_height_at(index);
        if at.y + row >= self.total_height {
            return text_len;
        }
        // A table row, picture, or the last visual row of a line with bottom padding (e.g. a code
        // block) steps directly below the line's box so its padding never traps the caret.
        let below = match self.line_for_index(index).map(|i| &self.lines[i]) {
            Some(l)
                if l.table.is_some()
                    || l.image.is_some()
                    || at.y + row >= l.y + l.height - l.pad_bottom - px(0.5) =>
            {
                if l.y + l.height >= self.total_height {
                    return text_len;
                }
                l.y + l.height + px(1.0)
            }
            _ => at.y + row + px(1.0),
        };
        let y = self.past_delimiter(below, false);
        self.index_for_position(point(x, y))
    }

    /// When `index` is in the pipes, spaces or delimiter row of a table (not inside a cell's
    /// text), the nearest cell position in the direction of travel; `None` when it is fine.
    pub fn table_snap(&self, index: usize, right: bool) -> Option<usize> {
        let i = self.line_for_index(index)?;
        let line = &self.lines[i];
        line.table.as_ref()?;
        if line
            .cells
            .iter()
            .any(|c| (c.source_start..=c.source_start + c.source_len).contains(&index))
        {
            return None;
        }
        let row = |j: usize| self.lines.get(j).filter(|l| !l.cells.is_empty());
        let first = |l: &LineLayout| l.cells.first().map(|c| c.source_start);
        let last = |l: &LineLayout| l.cells.last().map(|c| c.source_start + c.source_len);
        if right {
            line.cells
                .iter()
                .map(|c| c.source_start)
                .find(|s| *s > index)
                .or_else(|| row(i + 1).and_then(first))
                .or_else(|| last(line))
        } else {
            line.cells
                .iter()
                .map(|c| c.source_start + c.source_len)
                .rev()
                .find(|e| *e < index)
                .or_else(|| i.checked_sub(1).and_then(row).and_then(last))
                .or_else(|| first(line))
        }
    }

    /// Whether source offset `index` is on a row of a rendered table.
    pub fn on_table(&self, index: usize) -> bool {
        self.line_for_index(index)
            .is_some_and(|i| self.lines[i].table.is_some())
    }

    /// Whether source offset `index` is on a row of a rendered table that has cells (not the
    /// delimiter row).
    pub fn on_table_cell(&self, index: usize) -> bool {
        self.line_for_index(index)
            .is_some_and(|i| self.lines[i].table.is_some() && !self.lines[i].cells.is_empty())
    }

    /// Where Tab (or Shift+Tab with `back`) takes the caret from `index` in a table: the start
    /// of the next (previous) cell, going on to the next (previous) row. `None` at the ends.
    pub fn table_tab(&self, index: usize, back: bool) -> Option<usize> {
        let i = self.line_for_index(index)?;
        let line = &self.lines[i];
        line.table.as_ref()?;
        let row = |j: usize| self.lines.get(j).filter(|l| !l.cells.is_empty());
        if back {
            line.cells
                .iter()
                .map(|c| c.source_start)
                .rev()
                .find(|s| *s < index)
                .or_else(|| {
                    // skip the delimiter row (it has no cells) going up
                    (0..i)
                        .rev()
                        .find_map(row)
                        .and_then(|l| l.cells.last().map(|c| c.source_start))
                })
        } else {
            line.cells
                .iter()
                .map(|c| c.source_start)
                .find(|s| *s > index)
                .or_else(|| {
                    (i + 1..self.lines.len())
                        .find_map(row)
                        .and_then(|l| l.cells.first().map(|c| c.source_start))
                })
        }
    }

    /// `y`, moved out of a table's delimiter row (which cannot hold the caret) in the
    /// direction of travel.
    fn past_delimiter(&self, y: Pixels, up: bool) -> Pixels {
        let Some(i) = self.line_for_y(y) else {
            return y;
        };
        let line = &self.lines[i];
        if line.table.as_ref().is_some_and(|t| t.delimiter) {
            if up {
                (line.y - px(1.0)).max(Pixels::ZERO)
            } else {
                line.y + line.height + px(1.0)
            }
        } else {
            y
        }
    }

    pub(super) fn line_for_y(&self, y: Pixels) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        Some(self.lines.partition_point(|l| l.y <= y).saturating_sub(1))
    }

    /// First and last offset of the display row holding `index`.
    pub fn row_range(&self, index: usize) -> Range<usize> {
        let at = self.position_for_index(index);
        let start = self.index_for_position(point(Pixels::ZERO, at.y));
        let end = self.index_for_position(point(Pixels::MAX, at.y));
        start..end
    }

    /// Highlight rectangles for the source range `start..end`; `width` fills the rows a
    /// selection runs through.
    pub fn selection_rects(&self, start: usize, end: usize, width: Pixels) -> Vec<Bounds<Pixels>> {
        if start >= end {
            return Vec::new();
        }
        let (Some(first), Some(last)) = (self.line_for_index(start), self.line_for_index(end))
        else {
            return Vec::new();
        };
        let (a, b) = (self.position_for_index(start), self.position_for_index(end));
        let mut rects = Vec::new();
        for line in &self.lines[first..=last] {
            if let Some(table_geom) = &line.table {
                // the part of every cell inside the selection
                for (c, cell) in line.cells.iter().enumerate() {
                    let from = start.max(cell.source_start);
                    let to = end.min(cell.source_start + cell.source_len);
                    if from >= to {
                        continue;
                    }
                    let pos = |offset: usize| {
                        let shown = cell.display.display_from_source(offset - cell.source_start);
                        cell.shaped
                            .position_for_index(shown, line.line_height)
                            .unwrap_or_default()
                    };
                    let (p0, p1) = (pos(from), pos(to));
                    let lh = line.line_height;
                    let col_right = table_geom.columns[..=c]
                        .iter()
                        .fold(table_geom.left, |acc, w| acc + *w);
                    if (p0.y - p1.y).abs() < px(0.5) {
                        rects.push(Bounds::new(
                            point(cell.x + p0.x, line.y + line.pad_top + p0.y),
                            size((p1.x - p0.x).max(px(2.0)), lh),
                        ));
                    } else {
                        let cell_end = col_right.max(cell.x + cell.width);
                        let rows = ((f32::from(p1.y - p0.y) / f32::from(lh).max(1.0)).round()
                            as usize)
                            + 1;
                        for row in 0..rows {
                            let y = line.y + line.pad_top + p0.y + lh * row as f32;
                            let left = if row == 0 { cell.x + p0.x } else { cell.x };
                            let right = if row + 1 == rows {
                                cell.x + p1.x
                            } else {
                                cell_end
                            };
                            rects.push(Bounds::new(
                                point(left, y),
                                size((right - left).max(px(2.0)), lh),
                            ));
                        }
                    }
                }
                continue;
            }
            let lh = line.line_height;
            let text_height = line.height - line.pad_top - line.pad_bottom;
            let rows = ((f32::from(text_height) / f32::from(lh).max(1.0)).round() as usize).max(1);
            let line_right = (line.x + line.wrap_width).min(width);
            for row in 0..rows {
                let y = line.y + line.pad_top + lh * row as f32;
                if y + lh <= a.y || y > b.y {
                    continue; // above the start or below the end
                }
                let is_start = a.y >= y && a.y < y + lh;
                let is_end = b.y >= y && b.y < y + lh;
                let x0 = if is_start { a.x } else { line.x };
                let x1 = if is_end { b.x } else { line_right };
                rects.push(Bounds::new(point(x0, y), size((x1 - x0).max(px(2.0)), lh)));
            }
        }
        rects
    }
}
