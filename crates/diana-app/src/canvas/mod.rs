//! Interactive vector drawing canvas modal view painted natively with GPUI.

mod interaction;
mod render;
mod toolbar;

use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use diana_core::canvas::{
    ArrowHead, CanvasBackground, CanvasColor, CanvasDoc, CanvasElement, CanvasHistory,
    ConnectorBinding, ConnectorSnap, CornerRadius, DEFAULT_NOTE_CARD_SIZE, ElementKind,
    ElementStyle, FillStyle, RectF, ResizeHandle, SmartGuideLine, StrokeBrush, StrokeFeel,
    StrokeWidth, TextAlign, Vec2, decode_base64, doc_bounds, element_bounds,
    relative_board_note_path, resolve_board_note_path, rewrite_board_note_links, to_svg_with_style,
};
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, CursorStyle, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, Hsla, Image, ImageFormat, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render, RenderImage,
    StatefulInteractiveElement as _, Styled as _, Subscription, SvgRenderer, SvgSize, Window,
    canvas, div, hsla, px,
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        v_flex,
    },
    prelude::FluentBuilder as _,
};
use image::{ColorType, ImageEncoder as _, codecs::png::PngEncoder};

use crate::{i18n::tr, popover};

/// Minimum zoom factor (`25%`).
pub(crate) const MIN_ZOOM: f32 = 0.25;
/// Maximum zoom factor (`400%`).
pub(crate) const MAX_ZOOM: f32 = 4.0;
/// Selection frame padding around logical element bounds in screen pixels.
pub(crate) const SELECTION_PAD_PX: f32 = 6.0;
/// Radius of each of the 8 circular resize handles in screen pixels.
pub(crate) const HANDLE_RADIUS_PX: f32 = 4.0;

/// How [`CanvasView`] is hosted in the application UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasHostMode {
    /// Floating modal/fullscreen overlay editing an inline note drawing.
    #[default]
    Modal,
    /// Embedded directly in the workspace main pane editing a standalone `.svg` whiteboard.
    Embedded,
}

/// Live preview metadata resolved from a `.md` note on disk for rendering a [`ElementKind::NoteCard`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteCardPreview {
    pub title: String,
    pub excerpt: String,
    pub missing: bool,
}

/// Entry shown in the searchable "Add note card" picker inside standalone whiteboards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardNoteItem {
    pub path: PathBuf,
    pub title: String,
    pub folder: String,
}

/// Events emitted by [`CanvasView`] to the hosting workspace.
#[derive(Clone, Debug)]
pub enum CanvasEvent {
    /// The user requested saving the current drawing.
    Saved {
        #[cfg(test)]
        doc: CanvasDoc,
        svg: String,
        target_path: Option<PathBuf>,
        expected_hash: Option<[u8; 32]>,
    },
    /// Serializing the canvas to SVG failed (e.g. exceeded size or element limit).
    SaveFailed(String),
    /// The user closed the canvas without saving (or after discarding).
    Closed,
    /// The current drawing was rasterized and copied to the system clipboard as PNG.
    CopiedPng,
    /// The board document was modified (emitted in [`CanvasHostMode::Embedded`] for autosave).
    Changed,
    /// The user clicked or double-clicked a [`ElementKind::NoteCard`] to jump to that `.md` note.
    OpenNote(PathBuf),
}

/// Active drawing or manipulation tool in [`CanvasView`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasTool {
    #[default]
    Select,
    Hand,
    Pen,
    Highlighter,
    Rect,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    Text,
    TextCard,
    Eraser,
}

/// Background guide grid style shown behind canvas elements (UI-only, not exported to SVG).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridMode {
    #[default]
    Dots,
    Lines,
    None,
}

/// Which end of a selected [`ElementKind::Connector`] is being hovered or dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectorEndpoint {
    Start,
    End,
}

/// Active pointer gesture on the canvas surface.
pub(crate) enum DragState {
    Pan {
        start_screen: Point<Pixels>,
        start_pan: (f32, f32),
    },
    Move {
        start_world: Vec2,
        initial_bounds: RectF,
        originals: Vec<CanvasElement>,
        moved: bool,
    },
    Resize {
        handle: ResizeHandle,
        initial_bounds: RectF,
        originals: Vec<CanvasElement>,
        moved: bool,
    },
    DragConnectorEndpoint {
        element_id: u64,
        endpoint: ConnectorEndpoint,
        moved: bool,
    },
    Marquee {
        start_world: Vec2,
        current_world: Vec2,
        additive: bool,
        base_selection: Vec<u64>,
    },
    CreateFreehand {
        points: Vec<Vec2>,
        last_screen: Point<Pixels>,
        highlighter: bool,
    },
    CreateShape {
        tool: CanvasTool,
        start_world: Vec2,
        current_world: Vec2,
        start_binding: Option<ConnectorBinding>,
        end_binding: Option<ConnectorBinding>,
        shift: bool,
    },
    Erase {
        snapshot_taken: bool,
        trail: Vec<Vec2>,
    },
}

/// What element a floating text input session is creating or editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextEditTarget {
    NewText,
    ExistingText(u64),
    ShapeLabel(u64),
}

/// Active floating text input session placed over canvas coordinates.
pub(crate) struct TextEditState {
    pub target: TextEditTarget,
    pub origin: Vec2,
    pub font_size: f32,
    pub align: TextAlign,
    pub style: ElementStyle,
    pub input: Entity<InputState>,
    pub _sub: Subscription,
}

/// Active inline multi-line editor session for a [`ElementKind::TextCard`].
pub(crate) struct CardEditState {
    pub element_id: u64,
    pub title_input: Entity<InputState>,
    pub body_input: Entity<TextareaState>,
    pub _title_sub: Subscription,
    pub _body_sub: Subscription,
}

/// Native GPUI vector drawing canvas overlay view (also embeds directly in the main pane for standalone boards).
pub struct CanvasView {
    pub(crate) host_mode: CanvasHostMode,
    pub(crate) doc: CanvasDoc,
    pub(crate) history: CanvasHistory,
    pub(crate) last_notified_rev: u64,
    pub(crate) target_path: Option<PathBuf>,
    pub(crate) vault_root: Option<PathBuf>,
    pub(crate) expected_hash: Option<[u8; 32]>,

    pub(crate) tool: CanvasTool,
    pub(crate) grid_mode: GridMode,
    pub(crate) snap_to_grid: bool,
    pub(crate) fullscreen: bool,
    pub(crate) style_popover_open: bool,
    pub(crate) context_menu_pos: Option<Point<Pixels>>,
    pub(crate) note_picker_open: bool,
    pub(crate) note_picker_input: Option<Entity<InputState>>,
    pub(crate) _note_picker_sub: Option<Subscription>,
    pub(crate) note_picker_query: String,
    pub(crate) confirm_close: bool,
    pub(crate) copied_png: bool,

    pub(crate) current_style: ElementStyle,
    pub(crate) current_radius: CornerRadius,
    pub(crate) current_start_head: ArrowHead,
    pub(crate) current_end_head: ArrowHead,

    pub(crate) pan: (f32, f32),
    pub(crate) zoom: f32,
    pub(crate) selected: Vec<u64>,
    pub(crate) drag: Option<DragState>,
    pub(crate) space_held: bool,
    pub(crate) hovered_handle: Option<ResizeHandle>,
    pub(crate) hovered_connector_endpoint: Option<ConnectorEndpoint>,
    pub(crate) snap_preview: Option<ConnectorSnap>,
    pub(crate) smart_guides: Vec<SmartGuideLine>,
    pub(crate) clipboard: Vec<CanvasElement>,
    pub(crate) paste_step: u32,
    pub(crate) image_cache: HashMap<u64, Arc<RenderImage>>,
    pub(crate) note_previews: HashMap<String, NoteCardPreview>,
    pub(crate) available_notes: Vec<BoardNoteItem>,
    pub(crate) text_edit: Option<TextEditState>,
    pub(crate) card_edit: Option<CardEditState>,

    pub(crate) canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) focus: FocusHandle,
}

impl EventEmitter<CanvasEvent> for CanvasView {}

impl Focusable for CanvasView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CanvasView {
    /// Opens a fresh blank canvas initialized with the configured default [`StrokeFeel`].
    pub fn new_blank(
        default_feel: StrokeFeel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            host_mode: CanvasHostMode::Modal,
            doc: CanvasDoc::new(default_feel),
            history: CanvasHistory::new(),
            last_notified_rev: 0,
            target_path: None,
            vault_root: None,
            expected_hash: None,
            tool: CanvasTool::Pen,
            grid_mode: GridMode::Dots,
            snap_to_grid: true,
            fullscreen: false,
            style_popover_open: false,
            context_menu_pos: None,
            note_picker_open: false,
            note_picker_input: None,
            _note_picker_sub: None,
            note_picker_query: String::new(),
            confirm_close: false,
            copied_png: false,
            current_style: ElementStyle::default(),
            current_radius: CornerRadius::Medium,
            current_start_head: ArrowHead::None,
            current_end_head: ArrowHead::OpenV,
            pan: (0.0, 0.0),
            zoom: 1.0,
            selected: Vec::new(),
            drag: None,
            space_held: false,
            hovered_handle: None,
            hovered_connector_endpoint: None,
            snap_preview: None,
            smart_guides: Vec::new(),
            clipboard: Vec::new(),
            paste_step: 0,
            image_cache: HashMap::new(),
            note_previews: HashMap::new(),
            available_notes: Vec::new(),
            text_edit: None,
            card_edit: None,
            canvas_bounds: Rc::new(Cell::new(None)),
            focus,
        }
    }

    /// Reopens an existing Diana canvas SVG document for lossless in-place editing.
    pub fn open_existing(
        path: PathBuf,
        expected_hash: [u8; 32],
        doc: CanvasDoc,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let initial_pan = doc_bounds(&doc)
            .map(|b| {
                let c = b.center();
                (-c.x, -c.y)
            })
            .unwrap_or((0.0, 0.0));
        Self {
            host_mode: CanvasHostMode::Modal,
            doc,
            history: CanvasHistory::new(),
            last_notified_rev: 0,
            target_path: Some(path),
            vault_root: None,
            expected_hash: Some(expected_hash),
            tool: CanvasTool::Select,
            grid_mode: GridMode::Dots,
            snap_to_grid: true,
            fullscreen: false,
            style_popover_open: false,
            context_menu_pos: None,
            note_picker_open: false,
            note_picker_input: None,
            _note_picker_sub: None,
            note_picker_query: String::new(),
            confirm_close: false,
            copied_png: false,
            current_style: ElementStyle::default(),
            current_radius: CornerRadius::Medium,
            current_start_head: ArrowHead::None,
            current_end_head: ArrowHead::OpenV,
            pan: initial_pan,
            zoom: 1.0,
            selected: Vec::new(),
            drag: None,
            space_held: false,
            hovered_handle: None,
            hovered_connector_endpoint: None,
            snap_preview: None,
            smart_guides: Vec::new(),
            clipboard: Vec::new(),
            paste_step: 0,
            image_cache: HashMap::new(),
            note_previews: HashMap::new(),
            available_notes: Vec::new(),
            text_edit: None,
            card_edit: None,
            canvas_bounds: Rc::new(Cell::new(None)),
            focus,
        }
    }

    /// Opens a standalone `.svg` whiteboard embedded directly inside the workspace main pane.
    pub fn open_board(
        path: PathBuf,
        vault_root: PathBuf,
        doc: CanvasDoc,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let initial_pan = doc_bounds(&doc)
            .map(|b| {
                let c = b.center();
                (-c.x, -c.y)
            })
            .unwrap_or((0.0, 0.0));
        Self {
            host_mode: CanvasHostMode::Embedded,
            doc,
            history: CanvasHistory::new(),
            last_notified_rev: 0,
            target_path: Some(path),
            vault_root: Some(vault_root),
            expected_hash: None,
            tool: CanvasTool::Select,
            grid_mode: GridMode::Dots,
            snap_to_grid: true,
            fullscreen: false,
            style_popover_open: false,
            context_menu_pos: None,
            note_picker_open: false,
            note_picker_input: None,
            _note_picker_sub: None,
            note_picker_query: String::new(),
            confirm_close: false,
            copied_png: false,
            current_style: ElementStyle::default(),
            current_radius: CornerRadius::Medium,
            current_start_head: ArrowHead::None,
            current_end_head: ArrowHead::OpenV,
            pan: initial_pan,
            zoom: 1.0,
            selected: Vec::new(),
            drag: None,
            space_held: false,
            hovered_handle: None,
            hovered_connector_endpoint: None,
            snap_preview: None,
            smart_guides: Vec::new(),
            clipboard: Vec::new(),
            paste_step: 0,
            image_cache: HashMap::new(),
            note_previews: HashMap::new(),
            available_notes: Vec::new(),
            text_edit: None,
            card_edit: None,
            canvas_bounds: Rc::new(Cell::new(None)),
            focus,
        }
    }

    /// Emits [`CanvasEvent::Changed`] once per history revision change in [`CanvasHostMode::Embedded`].
    pub(crate) fn sync_change_notification(&mut self, cx: &mut Context<Self>) {
        let rev = self.history.revision();
        if rev != self.last_notified_rev {
            self.last_notified_rev = rev;
            if self.host_mode == CanvasHostMode::Embedded {
                cx.emit(CanvasEvent::Changed);
            }
        }
    }

    /// Updates the standalone board's disk path after a rename or move.
    pub fn set_board_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.target_path = Some(path);
        cx.notify();
    }

    /// Updates the searchable list of vault Markdown notes shown in the "Add note card" picker.
    pub fn set_available_notes(&mut self, notes: Vec<BoardNoteItem>, cx: &mut Context<Self>) {
        self.available_notes = notes;
        cx.notify();
    }

    /// Updates cached live Markdown previews for [`ElementKind::NoteCard`] elements in this board.
    pub fn set_note_previews(
        &mut self,
        previews: HashMap<String, NoteCardPreview>,
        cx: &mut Context<Self>,
    ) {
        for el in &mut self.doc.elements {
            if let ElementKind::NoteCard {
                note_path,
                title,
                excerpt,
                ..
            } = &mut el.kind
                && let Some(preview) = previews.get(note_path)
                && !preview.missing
            {
                *title = preview.title.clone();
                *excerpt = preview.excerpt.clone();
            }
        }
        self.note_previews = previews;
        cx.notify();
    }

    /// Returns all unique `note_path` strings currently referenced by [`ElementKind::NoteCard`]s.
    pub fn referenced_note_paths(&self) -> Vec<String> {
        let mut out = Vec::new();
        for el in &self.doc.elements {
            if let ElementKind::NoteCard { note_path, .. } = &el.kind
                && !out.contains(note_path)
            {
                out.push(note_path.clone());
            }
        }
        out
    }

    /// Rewrites [`ElementKind::NoteCard`] relative paths inside this board after note/folder/board moves.
    pub fn rewrite_note_links(
        &mut self,
        old_board_dir: &Path,
        new_board_dir: &Path,
        renames: &[(PathBuf, PathBuf)],
        cx: &mut Context<Self>,
    ) -> usize {
        let Some(root) = self.vault_root.clone() else {
            return 0;
        };
        let snapshot = self.doc.clone();
        let count =
            rewrite_board_note_links(&mut self.doc, &root, old_board_dir, new_board_dir, renames);
        if count > 0 {
            self.history.push(snapshot);
            self.sync_change_notification(cx);
            cx.notify();
        }
        count
    }

    /// Inserts a [`ElementKind::NoteCard`] referencing `abs_note_path` at `screen_pos` (or viewport center).
    pub fn add_note_card_at_screen(
        &mut self,
        abs_note_path: &Path,
        title: String,
        excerpt: String,
        screen_pos: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let world_center = screen_pos
            .and_then(|pos| {
                self.canvas_bounds
                    .get()
                    .map(|b| self.screen_to_canvas(b, pos))
            })
            .unwrap_or_else(|| Vec2::new(-self.pan.0 / self.zoom, -self.pan.1 / self.zoom));
        self.add_note_card_at_world(abs_note_path, title, excerpt, world_center, cx);
    }

    /// Inserts a [`ElementKind::NoteCard`] centered at `world_center`.
    pub fn add_note_card_at_world(
        &mut self,
        abs_note_path: &Path,
        title: String,
        excerpt: String,
        world_center: Vec2,
        cx: &mut Context<Self>,
    ) {
        let board_dir = self
            .target_path
            .as_deref()
            .and_then(Path::parent)
            .or(self.vault_root.as_deref());
        let Some(board_dir) = board_dir else {
            return;
        };
        let rel_path = relative_board_note_path(board_dir, abs_note_path);
        let size = DEFAULT_NOTE_CARD_SIZE;
        let raw_origin = Vec2::new(world_center.x - size.x * 0.5, world_center.y - size.y * 0.5);
        let origin = self.maybe_snap_grid(raw_origin, false);

        self.history.push(self.doc.clone());
        let id = self.doc.push(
            ElementKind::NoteCard {
                origin,
                size,
                note_path: rel_path.clone(),
                title: title.clone(),
                excerpt: excerpt.clone(),
            },
            ElementStyle {
                stroke: CanvasColor::Ink,
                fill: FillStyle::Card,
                ..ElementStyle::default()
            },
        );
        self.note_previews.insert(
            rel_path,
            NoteCardPreview {
                title,
                excerpt,
                missing: false,
            },
        );
        self.selected = vec![id];
        self.tool = CanvasTool::Select;
        self.sync_change_notification(cx);
        cx.notify();
    }

    /// Serializes the current document to standalone SVG bytes for workspace autosave.
    pub fn export_svg_bytes(&mut self, cx: &mut Context<Self>) -> Result<Vec<u8>, String> {
        if self.text_edit.is_some() {
            self.commit_text_edit(cx);
        }
        if self.card_edit.is_some() {
            self.commit_card_edit(cx);
        }
        let export_dark = self.export_dark_theme(cx.theme().is_dark());
        let feel = crate::settings::canvas_stroke_feel(cx);
        let brush = crate::settings::canvas_stroke_brush(cx);
        self.doc.stroke_feel = feel;
        to_svg_with_style(&self.doc, feel, brush, export_dark)
            .map(String::into_bytes)
            .map_err(|e| e.to_string())
    }

    /// Marks the current history revision saved after an external workspace save finishes.
    pub fn mark_saved_external(&mut self, cx: &mut Context<Self>) {
        self.history.mark_saved();
        self.confirm_close = false;
        cx.notify();
    }

    /// Replaces the document from disk after an external non-conflicting change.
    pub fn replace_doc_from_disk(&mut self, doc: CanvasDoc, cx: &mut Context<Self>) {
        self.text_edit = None;
        self.card_edit = None;
        self.drag = None;
        self.selected.clear();
        self.doc = doc;
        self.history = CanvasHistory::new();
        self.last_notified_rev = self.history.revision();
        cx.notify();
    }

    /// Resolves a [`ElementKind::NoteCard`]'s relative `note_path` into an absolute vault path.
    pub(crate) fn resolve_note_card_path(&self, note_path: &str) -> Option<PathBuf> {
        let vault_root = self.vault_root.as_deref()?;
        let board_dir = self
            .target_path
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or(vault_root);
        resolve_board_note_path(vault_root, board_dir, note_path)
    }

    /// Whether the document has unsaved edits since opening or last save.
    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    /// Target `.svg` path when editing an existing drawing, or `None` for a new drawing.
    #[cfg(test)]
    pub fn target_path(&self) -> Option<&PathBuf> {
        self.target_path.as_ref()
    }

    /// Read-only access to the current [`CanvasDoc`].
    #[cfg(test)]
    pub fn doc(&self) -> &CanvasDoc {
        &self.doc
    }

    /// Marks the canvas dirty again if background disk persistence fails so closing still prompts.
    pub(crate) fn mark_save_failed(&mut self, cx: &mut Context<Self>) {
        self.history.mark_dirty();
        cx.notify();
    }

    /// Requests closing the canvas, showing the unsaved-changes confirmation when dirty.
    pub fn request_close(&mut self, cx: &mut Context<Self>) {
        if self.text_edit.is_some() {
            self.commit_text_edit(cx);
        }
        if self.card_edit.is_some() {
            self.commit_card_edit(cx);
        }
        if self.host_mode == CanvasHostMode::Embedded {
            return;
        }
        if self.is_dirty() {
            self.style_popover_open = false;
            self.note_picker_open = false;
            self.confirm_close = true;
            cx.notify();
        } else {
            cx.emit(CanvasEvent::Closed);
        }
    }

    /// Serializes the current document to SVG and emits [`CanvasEvent::Saved`].
    pub fn trigger_save(&mut self, cx: &mut Context<Self>) {
        if self.text_edit.is_some() {
            self.commit_text_edit(cx);
        }
        if self.card_edit.is_some() {
            self.commit_card_edit(cx);
        }
        let export_dark = self.export_dark_theme(cx.theme().is_dark());
        let feel = crate::settings::canvas_stroke_feel(cx);
        let brush = crate::settings::canvas_stroke_brush(cx);
        self.doc.stroke_feel = feel;
        match to_svg_with_style(&self.doc, feel, brush, export_dark) {
            Ok(svg) => {
                self.history.mark_saved();
                self.confirm_close = false;
                cx.emit(CanvasEvent::Saved {
                    #[cfg(test)]
                    doc: self.doc.clone(),
                    svg,
                    target_path: self.target_path.clone(),
                    expected_hash: self.expected_hash,
                });
                cx.notify();
            }
            Err(err) => {
                eprintln!("canvas SVG export failed: {err}");
                self.confirm_close = false;
                cx.emit(CanvasEvent::SaveFailed(err.to_string()));
                cx.notify();
            }
        }
    }

    /// Rasterizes the current canvas to PNG via GPUI's [`SvgRenderer`] and writes it to clipboard.
    pub(crate) fn copy_as_png(&mut self, cx: &mut Context<Self>) {
        if self.text_edit.is_some() {
            self.commit_text_edit(cx);
        }
        if self.card_edit.is_some() {
            self.commit_card_edit(cx);
        }
        let export_dark = self.export_dark_theme(cx.theme().is_dark());
        let mut doc = self.doc.clone();
        doc.stroke_feel = crate::settings::canvas_stroke_feel(cx);
        let brush = crate::settings::canvas_stroke_brush(cx);
        let Ok(png_bytes) = rasterize_doc_to_png_with_brush(&doc, brush, export_dark) else {
            return;
        };
        let image = Image::from_bytes(ImageFormat::Png, png_bytes);
        cx.write_to_clipboard(ClipboardItem::new_image(&image));
        cx.emit(CanvasEvent::CopiedPng);
        self.copied_png = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied_png = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn export_dark_theme(&self, ui_is_dark: bool) -> bool {
        match self.doc.background {
            CanvasBackground::Dark => true,
            CanvasBackground::Theme => ui_is_dark,
            CanvasBackground::Light | CanvasBackground::Transparent => false,
        }
    }

    /// Converts canvas world coordinates into coordinates local to the canvas container (`0, 0` at top-left).
    pub(crate) fn canvas_to_local(&self, bounds: Bounds<Pixels>, p: Vec2) -> (f32, f32) {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        (
            w * 0.5 + self.pan.0 + p.x * self.zoom,
            h * 0.5 + self.pan.1 + p.y * self.zoom,
        )
    }

    /// Converts screen coordinates into canvas world coordinates.
    pub(crate) fn screen_to_canvas(&self, bounds: Bounds<Pixels>, pos: Point<Pixels>) -> Vec2 {
        let x =
            (f32::from(pos.x - bounds.origin.x) - f32::from(bounds.size.width) * 0.5 - self.pan.0)
                / self.zoom;
        let y =
            (f32::from(pos.y - bounds.origin.y) - f32::from(bounds.size.height) * 0.5 - self.pan.1)
                / self.zoom;
        Vec2::new(x, y)
    }

    /// Computes the union logical bounding box of all currently selected elements.
    pub(crate) fn selection_bounds(&self) -> Option<RectF> {
        let mut acc: Option<RectF> = None;
        for id in &self.selected {
            let Some(el) = self.doc.get(*id) else {
                continue;
            };
            let b = element_bounds(el);
            acc = Some(match acc {
                Some(prev) => prev.union(b),
                None => b,
            });
        }
        acc
    }

    /// Selection bounding box expanded by [`SELECTION_PAD_PX`] in screen space.
    pub(crate) fn selection_frame_world(&self) -> Option<RectF> {
        let pad = SELECTION_PAD_PX / self.zoom;
        self.selection_bounds().map(|b| b.expand(pad))
    }

    /// If exactly one element is selected and it is a `Connector`, returns `(id, start, end)`.
    pub(crate) fn selected_single_connector(&self) -> Option<(u64, Vec2, Vec2)> {
        if self.selected.len() != 1 {
            return None;
        }
        let el = self.doc.get(self.selected[0])?;
        if let ElementKind::Connector { start, end, .. } = el.kind {
            Some((el.id, start, end))
        } else {
            None
        }
    }

    /// Multiplies the current zoom by `factor` (clamped to `25%..=400%`) around the viewport center.
    pub(crate) fn step_zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        let old_zoom = self.zoom;
        let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - old_zoom).abs() < 0.001 {
            return;
        }
        let ratio = new_zoom / old_zoom;
        self.pan.0 *= ratio;
        self.pan.1 *= ratio;
        self.zoom = new_zoom;
        cx.notify();
    }

    /// Resets zoom to `100%` (or fits all content when already near `100%` and content exists).
    pub(crate) fn reset_or_fit_zoom(&mut self, cx: &mut Context<Self>) {
        if (self.zoom - 1.0).abs() < 0.02 && !self.doc.elements.is_empty() {
            self.fit_to_content(cx);
        } else {
            self.zoom = 1.0;
            if let Some(b) = doc_bounds(&self.doc) {
                let c = b.center();
                self.pan = (-c.x, -c.y);
            } else {
                self.pan = (0.0, 0.0);
            }
            cx.notify();
        }
    }

    /// Fits all elements comfortably inside the current canvas viewport.
    pub(crate) fn fit_to_content(&mut self, cx: &mut Context<Self>) {
        let Some(content) = doc_bounds(&self.doc) else {
            self.pan = (0.0, 0.0);
            self.zoom = 1.0;
            cx.notify();
            return;
        };
        let center = content.center();
        if let Some(bounds) = self.canvas_bounds.get() {
            let vw = (f32::from(bounds.size.width) - 120.0).max(120.0);
            let vh = (f32::from(bounds.size.height) - 140.0).max(120.0);
            let sx = vw / content.w.max(40.0);
            let sy = vh / content.h.max(40.0);
            self.zoom = sx.min(sy).clamp(MIN_ZOOM, 2.0);
        } else {
            self.zoom = 1.0;
        }
        self.pan = (-center.x * self.zoom, -center.y * self.zoom);
        cx.notify();
    }

    /// Current cursor style for the interactive canvas area.
    pub(crate) fn active_cursor(&self) -> CursorStyle {
        if matches!(self.drag, Some(DragState::Pan { .. })) {
            return CursorStyle::ClosedHand;
        }
        if self.space_held || self.tool == CanvasTool::Hand {
            return CursorStyle::OpenHand;
        }
        if self.hovered_connector_endpoint.is_some()
            || matches!(
                self.drag,
                Some(DragState::DragConnectorEndpoint { .. } | DragState::CreateShape { .. })
            )
            || (self.tool == CanvasTool::Select && self.snap_preview.is_some())
        {
            return CursorStyle::Crosshair;
        }
        if let Some(handle) = self.hovered_handle {
            return match handle {
                ResizeHandle::N | ResizeHandle::S => CursorStyle::ResizeUpDown,
                ResizeHandle::E | ResizeHandle::W => CursorStyle::ResizeLeftRight,
                ResizeHandle::Nw | ResizeHandle::Se => CursorStyle::ResizeUpLeftDownRight,
                ResizeHandle::Ne | ResizeHandle::Sw => CursorStyle::ResizeUpRightDownLeft,
            };
        }
        match self.tool {
            CanvasTool::Select => CursorStyle::Arrow,
            CanvasTool::Hand => CursorStyle::OpenHand,
            CanvasTool::Text => CursorStyle::IBeam,
            CanvasTool::TextCard
            | CanvasTool::Pen
            | CanvasTool::Highlighter
            | CanvasTool::Rect
            | CanvasTool::Ellipse
            | CanvasTool::Diamond
            | CanvasTool::Line
            | CanvasTool::Arrow
            | CanvasTool::Eraser => CursorStyle::Crosshair,
        }
    }
}

/// Converts a UI-free [`diana_core::canvas::Rgba`] into GPUI [`Hsla`].
pub(crate) fn rgba_to_hsla(c: diana_core::canvas::Rgba) -> Hsla {
    let (r, g, b, a) = c.to_f32_tuple();
    gpui::Rgba { r, g, b, a }.into()
}

/// Primary accent blue used for canvas selection box and handles (`#3b82f6` light / `#60a5fa` dark).
pub(crate) fn selection_accent_color(dark: bool) -> Hsla {
    rgba_to_hsla(CanvasColor::Blue.stroke_rgba(dark))
}

/// Rasterizes `doc` to a 2x-scaled PNG byte buffer using GPUI's [`SvgRenderer`] and `image`.
#[cfg(test)]
pub(crate) fn rasterize_doc_to_png(doc: &CanvasDoc, dark: bool) -> anyhow::Result<Vec<u8>> {
    rasterize_doc_to_png_with_brush(doc, StrokeBrush::Default, dark)
}

/// Rasterizes `doc` with an explicit [`StrokeBrush`] to a 2x-scaled PNG byte buffer.
pub(crate) fn rasterize_doc_to_png_with_brush(
    doc: &CanvasDoc,
    brush: StrokeBrush,
    dark: bool,
) -> anyhow::Result<Vec<u8>> {
    let svg = to_svg_with_style(doc, doc.stroke_feel, brush, dark)?;
    let (vw, vh) = svg_dimensions(&svg).unwrap_or((320.0, 200.0));
    let scale = (2048.0 / vw.max(vh).max(1.0)).clamp(0.5, 2.0);
    let target_w = ((vw * scale).ceil() as i32).max(1);
    let target_h = ((vh * scale).ceil() as i32).max(1);

    let renderer = SvgRenderer::new(Arc::new(()));
    let parsed = renderer
        .parse_svg(svg.as_bytes())
        .map_err(|e| anyhow::anyhow!("failed to parse SVG: {e}"))?;
    let rendered = renderer
        .render_parsed(
            &parsed,
            SvgSize::ExactSize(gpui::size(target_w.into(), target_h.into())),
        )
        .map_err(|e| anyhow::anyhow!("failed to rasterize SVG: {e}"))?;

    let bytes = rendered
        .as_bytes(0)
        .ok_or_else(|| anyhow::anyhow!("empty rasterized SVG frame"))?;
    let dim = rendered.size(0);
    let width = u32::try_from(dim.width.0).unwrap_or(0);
    let height = u32::try_from(dim.height.0).unwrap_or(0);
    if width == 0 || height == 0 {
        anyhow::bail!("zero-sized rasterized PNG");
    }

    // `RenderImage` holds premultiplied BGRA bytes; convert to straight RGBA for standard PNG.
    let mut rgba = Vec::with_capacity(bytes.len());
    for px_bgra in bytes.as_chunks::<4>().0 {
        let a = px_bgra[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(&[px_bgra[2], px_bgra[1], px_bgra[0], 255]);
        } else {
            let af = f32::from(a) / 255.0;
            let r = (f32::from(px_bgra[2]) / af).round().clamp(0.0, 255.0) as u8;
            let g = (f32::from(px_bgra[1]) / af).round().clamp(0.0, 255.0) as u8;
            let b = (f32::from(px_bgra[0]) / af).round().clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }

    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&rgba, width, height, ColorType::Rgba8.into())?;
    Ok(png)
}

fn svg_dimensions(svg: &str) -> Option<(f32, f32)> {
    let doc = roxmltree::Document::parse(svg).ok()?;
    let root = doc.root_element();
    if let Some(vb) = root.attribute("viewBox") {
        let mut parts = vb.split_ascii_whitespace().skip(2);
        let w: f32 = parts.next()?.parse().ok()?;
        let h: f32 = parts.next()?.parse().ok()?;
        if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
            return Some((w, h));
        }
    }
    let w: f32 = root
        .attribute("width")?
        .trim_end_matches("px")
        .parse()
        .ok()?;
    let h: f32 = root
        .attribute("height")?
        .trim_end_matches("px")
        .parse()
        .ok()?;
    if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
        Some((w, h))
    } else {
        None
    }
}

impl Render for CanvasView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let dark = t.is_dark();
        let bg = t.background;
        let fg = t.foreground;
        let border = t.border;
        let fullscreen = self.fullscreen;

        let backdrop_color = if dark {
            hsla(0.0, 0.0, 0.0, 0.56)
        } else {
            gpui::Rgba {
                r: 15.0 / 255.0,
                g: 23.0 / 255.0,
                b: 42.0 / 255.0,
                a: 0.34,
            }
            .into()
        };

        self.sync_image_cache(cx);
        let stroke_feel = crate::settings::canvas_stroke_feel(cx);
        let stroke_brush = crate::settings::canvas_stroke_brush(cx);
        let snapshot =
            render::CanvasPaintSnapshot::from_view(self, stroke_feel, stroke_brush, dark, bg, fg);
        let bounds_cell = self.canvas_bounds.clone();

        let drawing_surface = canvas(
            move |bounds, _, _| {
                bounds_cell.set(Some(bounds));
                bounds
            },
            move |bounds, _, window, cx| {
                snapshot.paint(bounds, window, cx);
            },
        )
        .size_full();

        let cursor = self.active_cursor();
        let text_overlay = self.render_text_input_overlay(cx);
        let card_overlay = self.render_card_edit_overlay(cx);
        let top_center_pill = self.render_top_center_pill(cx);
        let style_popover = self
            .style_popover_open
            .then(|| self.render_style_popover(cx));
        let note_picker = self
            .note_picker_open
            .then(|| self.render_note_picker_popover(cx));
        let top_right_pill = self.render_top_right_pill(cx);
        let bottom_left_pill = self.render_bottom_left_pill(cx);
        let context_bar = self.render_context_mini_bar(cx);
        let shape_context_menu = self.render_shape_context_menu(cx);
        let confirm_dialog = (self.host_mode == CanvasHostMode::Modal && self.confirm_close)
            .then(|| self.render_confirm_close(cx));

        let inner = div()
            .id("canvas-modal")
            .relative()
            .w_full()
            .h_full()
            .bg(bg)
            .overflow_hidden()
            .when(
                self.host_mode == CanvasHostMode::Modal && !fullscreen,
                |d| {
                    d.rounded(px(popover::DIALOG_RADIUS))
                        .border_1()
                        .border_color(border)
                        .shadow(popover::dialog_shadows(dark))
                },
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            // Interactive drawing surface
            .child(
                div()
                    .id("canvas-surface-wrap")
                    .absolute()
                    .inset_0()
                    .cursor(cursor)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_left_mouse_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
                    .on_scroll(cx.listener(Self::on_scroll_wheel))
                    .on_drop::<ExternalPaths>(cx.listener(Self::on_files_dropped))
                    .child(drawing_surface),
            )
            // Inline text input overlay (when placing / editing Text or shape label)
            .when_some(text_overlay, |d, overlay| d.child(overlay))
            // Inline multi-line TextCard editor overlay
            .when_some(card_overlay, |d, overlay| d.child(overlay))
            // Contextual floating mini-bar above selected element(s)
            .when_some(context_bar, |d, bar| d.child(bar))
            // Right-click context menu for changing shape styles
            .when_some(shape_context_menu, |d, menu| d.child(menu))
            // Top-center compact tool pill
            .child(top_center_pill)
            // On-demand full style popover below top-center pill
            .when_some(style_popover, |d, pop| d.child(pop))
            // Searchable Note Card picker below top-center pill (standalone boards)
            .when_some(note_picker, |d, pop| d.child(pop))
            // Top-right action pill
            .child(top_right_pill)
            // Bottom-left undo/redo + zoom pill
            .child(bottom_left_pill)
            // In-view unsaved changes confirmation overlay (Modal mode only)
            .when_some(confirm_dialog, |d, dlg| d.child(dlg));

        if self.host_mode == CanvasHostMode::Embedded {
            div()
                .id("canvas-embedded-root")
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::on_key_down))
                .on_key_up(cx.listener(Self::on_key_up))
                .size_full()
                .child(inner)
        } else {
            div()
                .id("canvas-backdrop")
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::on_key_down))
                .on_key_up(cx.listener(Self::on_key_up))
                .absolute()
                .inset_0()
                .bg(backdrop_color)
                .flex()
                .items_center()
                .justify_center()
                .when(!fullscreen, |d| d.p(px(24.0)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.request_close(cx);
                    }),
                )
                .child(inner)
        }
    }
}

impl CanvasView {
    /// Lazily decodes embedded [`ElementKind::Image`] elements into GPUI [`RenderImage`] handles
    /// and prunes stale cache entries for deleted elements.
    pub(crate) fn sync_image_cache(&mut self, cx: &mut Context<Self>) {
        self.image_cache.retain(|id, _| {
            self.doc
                .get(*id)
                .is_some_and(|e| matches!(e.kind, ElementKind::Image { .. }))
        });
        let svg_renderer = cx.svg_renderer();
        for el in &self.doc.elements {
            if self.image_cache.contains_key(&el.id) {
                continue;
            }
            if let ElementKind::Image {
                mime, data_base64, ..
            } = &el.kind
                && let Some(format) = image_format_from_mime(mime)
                && let Some(bytes) = decode_base64(data_base64)
                && let Ok(data) =
                    Image::from_bytes(format, bytes).to_image_data(svg_renderer.clone())
            {
                self.image_cache.insert(el.id, data);
            }
        }
    }

    fn render_text_input_overlay(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let edit = self.text_edit.as_ref()?;
        let bounds = self.canvas_bounds.get()?;
        let vw = f32::from(bounds.size.width);
        let vh = f32::from(bounds.size.height);
        let dark = cx.theme().is_dark();

        let scaled_fs = (edit.font_size * self.zoom).clamp(8.0, 96.0);
        let line_h = (scaled_fs * 1.35).max(18.0);
        let opacity = edit.style.clamped_opacity();

        let (left, top, w, text_color) = match edit.target {
            TextEditTarget::ShapeLabel(id) => {
                let (x0, y0, x1, y1, is_diamond, fill_style, stroke_col) = if let Some(el) =
                    self.doc.get(id)
                {
                    let r = element_bounds(el).normalized();
                    let (sx0, sy0) = self.canvas_to_local(bounds, Vec2::new(r.left(), r.top()));
                    let (sx1, sy1) = self.canvas_to_local(bounds, Vec2::new(r.right(), r.bottom()));
                    (
                        sx0,
                        sy0,
                        sx1,
                        sy1,
                        matches!(el.kind, ElementKind::Diamond { .. }),
                        el.style.fill,
                        el.style.stroke.clone(),
                    )
                } else {
                    let (cx_l, cy_l) = self.canvas_to_local(bounds, edit.origin);
                    (
                        cx_l - 80.0,
                        cy_l - 24.0,
                        cx_l + 80.0,
                        cy_l + 24.0,
                        false,
                        edit.style.fill,
                        edit.style.stroke.clone(),
                    )
                };
                let shape_w = (x1 - x0).max(28.0);
                let shape_cx = (x0 + x1) * 0.5;
                let shape_cy = (y0 + y1) * 0.5;
                let inset_x = if is_diamond {
                    (shape_w * 0.18).min(24.0)
                } else {
                    10.0
                };
                let inner_w = (shape_w - inset_x * 2.0).max(28.0);
                let mut color = if fill_style == FillStyle::Solid {
                    rgba_to_hsla(stroke_col.solid_contrast_rgba(dark))
                } else {
                    rgba_to_hsla(CanvasColor::Ink.stroke_rgba(dark))
                };
                color.a *= opacity;
                let l = (shape_cx - inner_w * 0.5).clamp(4.0, (vw - inner_w - 4.0).max(4.0));
                let t = (shape_cy - line_h * 0.5).clamp(4.0, (vh - line_h - 4.0).max(4.0));
                (l, t, inner_w, color)
            }
            TextEditTarget::NewText | TextEditTarget::ExistingText(_) => {
                let (lx, ly) = self.canvas_to_local(bounds, edit.origin);
                let mut color = rgba_to_hsla(edit.style.stroke.stroke_rgba(dark));
                color.a *= opacity;
                let w = 320.0_f32.min((vw - 24.0).max(80.0));
                let l = match edit.align {
                    TextAlign::Left => lx,
                    TextAlign::Center => lx - w * 0.5,
                    TextAlign::Right => lx - w,
                }
                .clamp(4.0, (vw - w - 4.0).max(4.0));
                let t = ly.clamp(4.0, (vh - line_h - 4.0).max(4.0));
                (l, t, w, color)
            }
        };

        let input = Input::new(&edit.input)
            .appearance(false)
            .w_full()
            .h(px(line_h))
            .px_0()
            .py_0()
            .text_size(px(scaled_fs))
            .text_color(text_color)
            .map(|el| match edit.align {
                TextAlign::Left => el.text_left(),
                TextAlign::Center => el.text_center(),
                TextAlign::Right => el.text_right(),
            });

        Some(
            div()
                .id("canvas-text-input-wrap")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(line_h))
                .flex()
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.cancel_text_edit(window, cx);
                    }
                }))
                .child(input)
                .into_any_element(),
        )
    }

    /// Renders the inline multi-line card editor positioned directly over a [`ElementKind::TextCard`].
    fn render_card_edit_overlay(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let edit = self.card_edit.as_ref()?;
        let bounds = self.canvas_bounds.get()?;
        let el = self.doc.get(edit.element_id)?;
        let r = element_bounds(el).normalized();
        let (x0, y0) = self.canvas_to_local(bounds, Vec2::new(r.left(), r.top()));
        let (x1, y1) = self.canvas_to_local(bounds, Vec2::new(r.right(), r.bottom()));
        let vw = f32::from(bounds.size.width);
        let vh = f32::from(bounds.size.height);
        let card_w = (x1 - x0).max(200.0);
        let card_h = (y1 - y0).max(120.0);
        let left = x0.clamp(8.0, (vw - card_w - 8.0).max(8.0));
        let top = y0.clamp(56.0, (vh - card_h - 8.0).max(56.0));
        let dark = cx.theme().is_dark();
        let fg = rgba_to_hsla(CanvasColor::Ink.stroke_rgba(dark));
        let card_bg = rgba_to_hsla(CanvasColor::card_fill_rgba(dark));
        let accent = selection_accent_color(dark);
        let body_h = (card_h - 46.0).max(56.0);

        Some(
            v_flex()
                .id("canvas-card-edit-overlay")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(card_w))
                .h(px(card_h))
                .rounded(px(10.0))
                .bg(card_bg)
                .border_2()
                .border_color(accent)
                .shadow(popover::menu_shadows(dark))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    let mods = &event.keystroke.modifiers;
                    if event.keystroke.key == "escape"
                        || (event.keystroke.key == "enter" && mods.secondary(cx))
                    {
                        cx.stop_propagation();
                        this.commit_card_edit(cx);
                        this.focus.focus(window, cx);
                    }
                }))
                .child(
                    h_flex()
                        .h(px(34.0))
                        .px_2p5()
                        .items_center()
                        .border_b_1()
                        .border_color(cx.theme().border.opacity(0.7))
                        .child(
                            Input::new(&edit.title_input)
                                .appearance(false)
                                .w_full()
                                .px_0()
                                .py_0()
                                .text_sm()
                                .font_semibold()
                                .text_color(fg),
                        ),
                )
                .child(
                    div().flex_1().px_2().py_1().child(
                        Textarea::new(&edit.body_input)
                            .appearance(false)
                            .h(px(body_h))
                            .text_xs()
                            .text_color(fg),
                    ),
                )
                .into_any_element(),
        )
    }

    /// Toggles the searchable "Add note card" popover inside standalone whiteboards.
    pub(crate) fn toggle_note_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note_picker_open {
            self.close_note_picker(cx);
            return;
        }
        self.style_popover_open = false;
        self.note_picker_open = true;
        self.note_picker_query.clear();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("canvas_note_picker_placeholder"))
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        let sub = cx.subscribe(&input, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.note_picker_query = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        self.note_picker_input = Some(input);
        self._note_picker_sub = Some(sub);
        cx.notify();
    }

    pub(crate) fn close_note_picker(&mut self, cx: &mut Context<Self>) {
        if self.note_picker_open {
            self.note_picker_open = false;
            self.note_picker_input = None;
            self._note_picker_sub = None;
            self.note_picker_query.clear();
            cx.notify();
        }
    }

    fn render_note_picker_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = cx.theme();
        let dark = t.is_dark();
        let query = self.note_picker_query.trim().to_lowercase();
        let matches: Vec<BoardNoteItem> = self
            .available_notes
            .iter()
            .filter(|item| {
                query.is_empty()
                    || item.title.to_lowercase().contains(&query)
                    || item.folder.to_lowercase().contains(&query)
            })
            .take(12)
            .cloned()
            .collect();

        let list = if matches.is_empty() {
            div()
                .px_2()
                .py_3()
                .text_xs()
                .text_color(t.muted_foreground)
                .child(tr("canvas_note_picker_empty"))
                .into_any_element()
        } else {
            v_flex()
                .gap_0p5()
                .children(matches.into_iter().enumerate().map(|(idx, item)| {
                    let path = item.path.clone();
                    let title = item.title.clone();
                    let folder = item.folder.clone();
                    let hover = t.list_hover;
                    h_flex()
                        .id(("canvas-note-pick", idx))
                        .px_2()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let excerpt = std::fs::read_to_string(&path)
                                .map(|text| diana_core::canvas::extract_note_preview(&text, 6))
                                .unwrap_or_default();
                            this.add_note_card_at_screen(&path, title.clone(), excerpt, None, cx);
                            this.close_note_picker(cx);
                            this.focus.focus(window, cx);
                        }))
                        .child(
                            Icon::new(IconName::FileText)
                                .xsmall()
                                .text_color(t.muted_foreground),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_xs()
                                .text_color(t.foreground)
                                .truncate()
                                .child(item.title),
                        )
                        .when(!folder.is_empty(), |d| {
                            d.child(div().text_xs().text_color(t.muted_foreground).child(folder))
                        })
                }))
                .into_any_element()
        };

        div()
            .absolute()
            .top(px(58.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                v_flex()
                    .id("canvas-note-picker")
                    .w(px(300.0))
                    .p_2()
                    .gap_2()
                    .rounded(px(12.0))
                    .bg(t.popover.opacity(0.97))
                    .border_1()
                    .border_color(popover::border_color(cx))
                    .shadow(popover::menu_shadows(dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            this.close_note_picker(cx);
                            this.focus.focus(window, cx);
                        }
                    }))
                    .when_some(self.note_picker_input.as_ref(), |d, input| {
                        d.child(Input::new(input).xsmall())
                    })
                    .child(list)
                    .child(
                        h_flex().justify_end().child(
                            Button::new("canvas-note-picker-close")
                                .ghost()
                                .xsmall()
                                .label(tr("cancel"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_note_picker(cx);
                                    this.focus.focus(window, cx);
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }
}

/// Helper label for a [`CanvasColor`] swatch tooltip.
pub(crate) fn color_label_key(color: &CanvasColor) -> &'static str {
    match color {
        CanvasColor::Ink => "canvas_color_ink",
        CanvasColor::Gray => "canvas_color_gray",
        CanvasColor::Blue => "canvas_color_blue",
        CanvasColor::Green => "canvas_color_green",
        CanvasColor::Amber => "canvas_color_amber",
        CanvasColor::Rose => "canvas_color_rose",
        CanvasColor::Purple => "canvas_color_purple",
        CanvasColor::Teal => "canvas_color_teal",
        CanvasColor::Custom(_) => "canvas_color",
    }
}

pub(crate) fn image_format_from_mime(mime: &str) -> Option<ImageFormat> {
    match mime {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// Helper label key for a [`FillStyle`].
pub(crate) fn fill_label_key(fill: FillStyle) -> &'static str {
    match fill {
        FillStyle::None => "canvas_fill_none",
        FillStyle::Tint => "canvas_fill_tint",
        FillStyle::Card => "canvas_fill_card",
        FillStyle::Hatch => "canvas_fill_hatch",
        FillStyle::CrossHatch => "canvas_fill_cross_hatch",
        FillStyle::Dots => "canvas_fill_dots",
        FillStyle::Solid => "canvas_fill_solid",
        FillStyle::Zigzag => "canvas_fill_zigzag",
        FillStyle::Marker => "canvas_fill_marker",
    }
}

/// Helper label key for a [`CornerRadius`].
pub(crate) fn radius_label_key(radius: CornerRadius) -> &'static str {
    match radius {
        CornerRadius::Sharp => "canvas_radius_sharp",
        CornerRadius::Small => "canvas_radius_small",
        CornerRadius::Medium => "canvas_radius_medium",
        CornerRadius::Large => "canvas_radius_large",
    }
}

/// Helper label key for a [`StrokeWidth`].
pub(crate) fn width_label_key(width: StrokeWidth) -> &'static str {
    match width {
        StrokeWidth::Thin => "canvas_width_thin",
        StrokeWidth::Medium => "canvas_width_medium",
        StrokeWidth::Bold => "canvas_width_bold",
    }
}

/// Helper label key for an [`ArrowHead`].
pub(crate) fn arrow_label_key(head: ArrowHead) -> &'static str {
    match head {
        ArrowHead::None => "canvas_arrow_none",
        ArrowHead::OpenV => "canvas_arrow_open_v",
        ArrowHead::SolidTriangle => "canvas_arrow_triangle",
        ArrowHead::Stealth => "canvas_arrow_stealth",
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use diana_core::canvas::{AlignOp, DistributeOp, ElementKind, StrokeStyle, from_svg};
    use gpui::{TestAppContext, VisualTestContext};

    #[test]
    fn png_rasterization_produces_valid_png_signature() {
        let mut doc = CanvasDoc::new(StrokeFeel::Crisp);
        doc.push(
            ElementKind::Rect {
                origin: Vec2::new(10.0, 10.0),
                size: Vec2::new(120.0, 80.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle {
                stroke: CanvasColor::Blue,
                fill: FillStyle::Tint,
                stroke_width: StrokeWidth::Medium,
                stroke_style: StrokeStyle::Solid,
                opacity: 1.0,
            },
        );
        let png = rasterize_doc_to_png(&doc, false).expect("valid PNG bytes");
        assert!(png.len() > 24);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    fn setup_view(
        cx: &mut TestAppContext,
        make: impl FnOnce(&mut Window, &mut Context<CanvasView>) -> CanvasView + 'static,
    ) -> (
        Entity<CanvasView>,
        Rc<RefCell<Vec<CanvasEvent>>>,
        &mut VisualTestContext,
    ) {
        cx.update(gpui_kit::init);
        let events: Rc<RefCell<Vec<CanvasEvent>>> = Rc::new(RefCell::new(Vec::new()));
        let events_sub = events.clone();
        let (view, cx) = cx.add_window_view(make);
        cx.update(|_, app| {
            app.subscribe(&view, move |_, event: &CanvasEvent, _| {
                events_sub.borrow_mut().push(event.clone());
            })
            .detach();
        });
        (view, events, cx)
    }

    #[gpui::test]
    fn blank_canvas_closes_cleanly_and_confirm_guards_dirty_close(cx: &mut TestAppContext) {
        let (view, events, cx) =
            setup_view(cx, |w, cx| CanvasView::new_blank(StrokeFeel::Sketch, w, cx));

        view.read_with(cx, |v, _| {
            assert_eq!(v.doc().stroke_feel, StrokeFeel::Sketch);
            assert!(!v.is_dirty());
            assert!(v.target_path().is_none());
        });

        // Clean close immediately emits Closed.
        view.update(cx, |v, cx| v.request_close(cx));
        assert_eq!(events.borrow().len(), 1);
        assert!(matches!(events.borrow()[0], CanvasEvent::Closed));

        // Add an element + mutate style -> dirty -> close opens confirmation instead of closing.
        view.update(cx, |v, cx| {
            v.history.push(v.doc.clone());
            let id = v.doc.push(
                ElementKind::Rect {
                    origin: Vec2::new(0.0, 0.0),
                    size: Vec2::new(80.0, 50.0),
                    radius: CornerRadius::Small,
                },
                ElementStyle::default(),
            );
            v.selected = vec![id];
            v.apply_color(CanvasColor::Green, cx);
            v.apply_fill(FillStyle::Hatch, cx);
            v.request_close(cx);
        });
        view.read_with(cx, |v, _| {
            assert!(v.is_dirty());
            assert!(v.confirm_close);
        });
        assert_eq!(events.borrow().len(), 1);

        // Save emits CanvasEvent::Saved with valid round-trippable SVG and clears dirty/confirm.
        view.update(cx, |v, cx| v.trigger_save(cx));
        view.read_with(cx, |v, _| {
            assert!(!v.is_dirty());
            assert!(!v.confirm_close);
        });
        assert_eq!(events.borrow().len(), 2);
        match &events.borrow()[1] {
            CanvasEvent::Saved {
                doc,
                svg,
                target_path,
                expected_hash,
            } => {
                assert!(target_path.is_none());
                assert!(expected_hash.is_none());
                let parsed = from_svg(svg).expect("exported SVG round-trips");
                assert_eq!(&parsed, doc);
                assert_eq!(parsed.elements[0].style.stroke, CanvasColor::Green);
                assert_eq!(parsed.elements[0].style.fill, FillStyle::Hatch);
            }
            other => panic!("expected Saved event, got {other:?}"),
        }
    }

    #[gpui::test]
    fn open_existing_preserves_target_path_hash_and_supports_undo_redo(cx: &mut TestAppContext) {
        let mut doc = CanvasDoc::new(StrokeFeel::Crisp);
        let id = doc.push(
            ElementKind::Connector {
                start: Vec2::new(10.0, 20.0),
                end: Vec2::new(110.0, 60.0),
                start_head: ArrowHead::None,
                end_head: ArrowHead::OpenV,
                start_binding: None,
                end_binding: None,
            },
            ElementStyle::default(),
        );
        let hash = [7u8; 32];
        let path = PathBuf::from("assets/Drawing 20261218-120000.svg");
        let path_clone = path.clone();

        let (view, events, cx) = setup_view(cx, move |w, cx| {
            CanvasView::open_existing(path_clone, hash, doc, w, cx)
        });

        view.update(cx, |v, cx| {
            assert_eq!(v.target_path(), Some(&path));
            assert_eq!(v.expected_hash, Some(hash));
            v.selected = vec![id];
            v.apply_end_head(ArrowHead::Stealth, cx);
            assert!(v.is_dirty());
            v.undo(cx);
            assert!(!v.is_dirty());
            v.redo(cx);
            assert!(v.is_dirty());
            v.trigger_save(cx);
        });

        assert_eq!(events.borrow().len(), 1);
        match &events.borrow()[0] {
            CanvasEvent::Saved {
                target_path,
                expected_hash,
                doc,
                ..
            } => {
                assert_eq!(target_path.as_ref(), Some(&path));
                assert_eq!(*expected_hash, Some(hash));
                assert!(matches!(
                    doc.elements[0].kind,
                    ElementKind::Connector {
                        end_head: ArrowHead::Stealth,
                        ..
                    }
                ));
            }
            other => panic!("expected Saved event, got {other:?}"),
        }
    }

    fn make_test_png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let r = ((x * 255) / width.max(1)) as u8;
                let g = ((y * 255) / height.max(1)) as u8;
                rgba.extend_from_slice(&[r, g, 180, 255]);
            }
        }
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
            .expect("encode test PNG");
        png
    }

    #[gpui::test]
    fn phase2_shape_label_editing_and_undo_round_trip(cx: &mut TestAppContext) {
        let (view, events, cx) =
            setup_view(cx, |w, cx| CanvasView::new_blank(StrokeFeel::Crisp, w, cx));

        let rect_id = view.update(cx, |v, _| {
            v.doc.push(
                ElementKind::Rect {
                    origin: Vec2::new(40.0, 40.0),
                    size: Vec2::new(160.0, 80.0),
                    radius: CornerRadius::Medium,
                },
                ElementStyle::default(),
            )
        });

        view.update_in(cx, |v, window, cx| {
            v.open_shape_label_editor(rect_id, window, cx);
            let input = v
                .text_edit
                .as_ref()
                .expect("shape label editor opened")
                .input
                .clone();
            input.update(cx, |state, cx| {
                state.set_value("网关节点", window, cx);
            });
            v.commit_text_edit(cx);
        });

        view.read_with(cx, |v, _| {
            assert_eq!(
                v.doc.get(rect_id).and_then(|e| e.shape_label()),
                Some("网关节点")
            );
            assert!(v.is_dirty());
        });

        view.update(cx, |v, cx| {
            v.undo(cx);
            assert_eq!(v.doc.get(rect_id).and_then(|e| e.shape_label()), None);
            v.redo(cx);
            assert_eq!(
                v.doc.get(rect_id).and_then(|e| e.shape_label()),
                Some("网关节点")
            );
            v.trigger_save(cx);
        });

        match events.borrow().last() {
            Some(CanvasEvent::Saved { svg, doc, .. }) => {
                assert!(svg.contains("网关节点"));
                let parsed = from_svg(svg).expect("SVG with shape label round-trips");
                assert_eq!(&parsed, doc);
                assert_eq!(
                    parsed.get(rect_id).and_then(|e| e.shape_label()),
                    Some("网关节点")
                );
            }
            other => panic!("expected Saved event, got {other:?}"),
        }
    }

    #[gpui::test]
    fn phase2_group_duplicate_paste_align_distribute_and_highlighter(cx: &mut TestAppContext) {
        let (view, _events, cx) =
            setup_view(cx, |w, cx| CanvasView::new_blank(StrokeFeel::Crisp, w, cx));

        view.update(cx, |v, cx| {
            // Switching to Highlighter with Ink defaults to Amber.
            assert_eq!(v.current_style.stroke, CanvasColor::Ink);
            v.set_tool(CanvasTool::Highlighter, cx);
            assert_eq!(v.current_style.stroke, CanvasColor::Amber);

            let r1 = v.doc.push(
                ElementKind::Rect {
                    origin: Vec2::new(0.0, 20.0),
                    size: Vec2::new(60.0, 40.0),
                    radius: CornerRadius::Small,
                },
                ElementStyle::default(),
            );
            let r2 = v.doc.push(
                ElementKind::Rect {
                    origin: Vec2::new(80.0, 100.0),
                    size: Vec2::new(60.0, 40.0),
                    radius: CornerRadius::Small,
                },
                ElementStyle::default(),
            );
            let r3 = v.doc.push(
                ElementKind::Rect {
                    origin: Vec2::new(240.0, 60.0),
                    size: Vec2::new(60.0, 40.0),
                    radius: CornerRadius::Small,
                },
                ElementStyle::default(),
            );

            // Align top & distribute horizontally
            v.selected = vec![r1, r2, r3];
            v.align_selected(AlignOp::Top, cx);
            v.distribute_selected(DistributeOp::Horizontal, cx);
            assert!(
                (diana_core::canvas::element_bounds(v.doc.get(r2).unwrap()).x - 120.0).abs() < 0.01
            );
            assert!(
                (diana_core::canvas::element_bounds(v.doc.get(r2).unwrap()).y - 20.0).abs() < 0.01
            );

            // Group -> Duplicate -> Copy/Paste -> Ungroup
            v.selected = vec![r1, r2];
            v.group_selected(cx);
            assert!(v.selection_has_group());
            let g1 = v.doc.get(r1).unwrap().group_id;
            assert_eq!(g1, v.doc.get(r2).unwrap().group_id);

            v.duplicate_selected(cx);
            assert_eq!(v.doc.elements.len(), 5);
            assert_eq!(v.selected.len(), 2);
            let dup_g = v.doc.get(v.selected[0]).unwrap().group_id;
            assert!(dup_g.is_some());
            assert_ne!(dup_g, g1);

            v.copy_selected();
            v.paste_from_clipboard(cx);
            assert_eq!(v.doc.elements.len(), 7);

            v.ungroup_selected(cx);
            assert!(!v.selection_has_group());
        });
    }

    #[gpui::test]
    fn phase2_embedded_image_inserts_round_trips_and_rasterizes_to_png(cx: &mut TestAppContext) {
        let (view, events, cx) =
            setup_view(cx, |w, cx| CanvasView::new_blank(StrokeFeel::Crisp, w, cx));

        let png_bytes = make_test_png_bytes(48, 32);
        view.update(cx, |v, cx| {
            let ok = v.insert_image_bytes(
                ImageFormat::Png,
                png_bytes,
                Some(Vec2::new(100.0, 80.0)),
                cx,
            );
            assert!(ok, "PNG image insertion should succeed");
            assert_eq!(v.doc.elements.len(), 1);
            let id = v.doc.elements[0].id;
            assert!(v.image_cache.contains_key(&id));
            // Also add a highlighter stroke over the screenshot.
            v.doc.push(
                ElementKind::Highlighter {
                    points: vec![Vec2::new(80.0, 80.0), Vec2::new(130.0, 80.0)],
                },
                ElementStyle {
                    stroke: CanvasColor::Amber,
                    ..ElementStyle::default()
                },
            );
            v.trigger_save(cx);
        });

        match events.borrow().last() {
            Some(CanvasEvent::Saved { svg, doc, .. }) => {
                assert!(svg.contains("<image "));
                assert!(svg.contains("data:image/png;base64,"));
                let parsed = from_svg(svg).expect("inline-image SVG must round-trip safely");
                assert_eq!(&parsed, doc);

                // Verify usvg/resvg rasterizes the inline-image + highlighter SVG cleanly.
                let exported_png =
                    rasterize_doc_to_png(&parsed, false).expect("rasterize doc with inline image");
                assert!(exported_png.len() > 24);
                assert_eq!(&exported_png[..8], b"\x89PNG\r\n\x1a\n");
            }
            other => panic!("expected Saved event, got {other:?}"),
        }
    }
}
