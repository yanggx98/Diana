//! Vector drawing canvas data model, geometry, history, and single-file SVG codec.
//!
//! This module is completely UI-free (no `gpui` dependency) so all data structures, geometry
//! operations, deterministic sketch/fill generators, undo history, and SVG round-trip logic can
//! be unit-tested headlessly and shared between the GPUI canvas renderer and SVG exporter.

pub mod geometry;
pub mod history;
pub mod svg;

use std::{
    fs::File,
    io::Read as _,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use geometry::{
    AlignOp, ArrowHeadGeometry, BrushGeometry, ConnectorSnap, DistributeOp, FillGeometry,
    GRID_STEP, RectF, ResizeHandle, SmartGuideLine, SmartGuideSnap, StrokePass, Vec2,
    align_elements, arrowhead_geometry, bring_to_front, build_brush_geometry, compute_smart_guides,
    connector_trimmed_endpoints, detach_bindings_for_deleted, distribute_elements, doc_bounds,
    duplicate_elements, element_bounds, element_fill_polygon, element_stroke_passes,
    element_stroke_paths, element_visual_bounds, elements_in_rect, estimate_text_size,
    expand_selection_with_groups, generate_fill_geometry, group_elements, handle_position,
    handle_positions, hit_test, hit_test_element, hit_test_handle, move_backward, move_forward,
    paste_elements, resize_element, resize_element_from, resize_rect, resolve_anchor, send_to_back,
    shape_snap_points, simplify_freehand, smooth_freehand_curves, snap_connector_to_shapes,
    snap_point, snap_rect, snap_scalar, split_dashed_polyline, text_bounds, translate_element,
    ungroup_elements, update_bound_connectors,
};
pub use history::CanvasHistory;
pub use svg::{
    METADATA_ID, decode_base64, encode_base64, from_svg, is_canvas_svg, to_svg, to_svg_with_feel,
    to_svg_with_style,
};

/// Current schema version embedded in SVG `<metadata id="diana-canvas-v1">`.
pub const CANVAS_VERSION: u32 = 1;
/// Maximum allowed canvas SVG byte size (8 MiB, accommodating embedded screenshot annotations).
pub const MAX_SVG_BYTES: usize = 8 * 1024 * 1024;
/// Maximum allowed base64 payload bytes for a single embedded image element (4 MiB).
pub const MAX_IMAGE_BASE64_BYTES: usize = 4 * 1024 * 1024;
/// Maximum allowed number of elements in one canvas document.
pub const MAX_ELEMENTS: usize = 5_000;
/// Maximum allowed total point count across all elements in one canvas document.
pub const MAX_TOTAL_POINTS: usize = 200_000;
/// Default font size (px) for text elements.
pub const DEFAULT_FONT_SIZE: f32 = 16.0;
/// Default font size (px) for centered labels inside closed shapes.
pub const SHAPE_LABEL_FONT_SIZE: f32 = 14.0;
/// Width multiplier applied to [`StrokeWidth`] for [`ElementKind::Highlighter`] strokes.
pub const HIGHLIGHTER_WIDTH_MULTIPLIER: f32 = 6.0;
/// Base opacity multiplier applied to [`ElementKind::Highlighter`] strokes.
pub const HIGHLIGHTER_OPACITY: f32 = 0.32;
/// Minimum width (world px) for spatial whiteboard cards (`NoteCard`, `TextCard`).
pub const CARD_MIN_WIDTH: f32 = 160.0;
/// Minimum height (world px) for spatial whiteboard cards (`NoteCard`, `TextCard`).
pub const CARD_MIN_HEIGHT: f32 = 96.0;
/// Default size (world px) for newly inserted [`ElementKind::NoteCard`] elements.
pub const DEFAULT_NOTE_CARD_SIZE: Vec2 = Vec2::new(260.0, 180.0);
/// Default size (world px) for newly inserted [`ElementKind::TextCard`] elements.
pub const DEFAULT_TEXT_CARD_SIZE: Vec2 = Vec2::new(240.0, 150.0);
/// Maximum character count allowed in a card title.
pub const MAX_CARD_TITLE_CHARS: usize = 256;
/// Maximum character count allowed in a card body/excerpt.
pub const MAX_CARD_BODY_CHARS: usize = 8_192;

fn default_version() -> u32 {
    CANVAS_VERSION
}

fn default_font_size() -> f32 {
    DEFAULT_FONT_SIZE
}

fn default_opacity() -> f32 {
    1.0
}

/// Errors produced when validating, serializing, or deserializing a canvas SVG.
#[derive(Debug, Error)]
pub enum CanvasError {
    #[error("invalid SVG document: {0}")]
    InvalidSvg(String),
    #[error("SVG does not contain Diana canvas metadata")]
    MissingMetadata,
    #[error("unsupported canvas version: {0}")]
    UnsupportedVersion(u32),
    #[error("unsafe SVG content rejected: {0}")]
    UnsafeSvg(String),
    #[error("canvas SVG exceeds size limit ({bytes} bytes > {limit} bytes)")]
    TooLarge { bytes: usize, limit: usize },
    #[error("canvas has too many elements ({count} > {limit})")]
    TooManyElements { count: usize, limit: usize },
    #[error("canvas has too many points ({count} > {limit})")]
    TooManyPoints { count: usize, limit: usize },
    #[error("invalid canvas metadata JSON: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("invalid canvas data: {0}")]
    InvalidData(String),
}

/// UI-free RGBA color representation (`r, g, b` in `0..=255`, `a` in `0.0..=1.0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self {
            a: a.clamp(0.0, 1.0),
            ..self
        }
    }

    /// Lowercase `#rrggbb` hex string (alpha omitted).
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Normalized `(r, g, b, a)` channels in `0.0..=1.0`.
    pub fn to_f32_tuple(self) -> (f32, f32, f32, f32) {
        (
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
            self.a.clamp(0.0, 1.0),
        )
    }

    /// Parses `#rgb`, `#rrggbb`, or `#rrggbbaa` (leading `#` optional).
    pub fn parse_hex(input: &str) -> Option<Self> {
        let hex = input.trim().strip_prefix('#').unwrap_or(input.trim());
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                Some(Self::rgb(r * 17, g * 17, b * 17))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Self::new(r, g, b, f32::from(a) / 255.0))
            }
            _ => None,
        }
    }
}

/// Exported background mode of a canvas document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanvasBackground {
    #[default]
    Transparent,
    Theme,
    Light,
    Dark,
}

impl CanvasBackground {
    /// Concrete background fill hex for SVG export, or `None` when transparent.
    pub fn fill_hex(self, dark: bool) -> Option<&'static str> {
        match self {
            Self::Transparent => None,
            Self::Theme => Some(if dark { "#18181b" } else { "#ffffff" }),
            Self::Light => Some("#ffffff"),
            Self::Dark => Some("#18181b"),
        }
    }
}

/// Global/per-document stroke rendering feel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeFeel {
    #[default]
    Crisp,
    Sketch,
}

impl StrokeFeel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Crisp => "crisp",
            Self::Sketch => "sketch",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("sketch") {
            Self::Sketch
        } else {
            Self::Crisp
        }
    }
}

/// Global brush tip texture applied to canvas strokes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeBrush {
    /// Clean uniform round-cap pen stroke.
    #[default]
    Default,
    /// Grainy dry crayon with dense paper-tooth pigment stippling and fine chalky edges.
    Crayon,
    /// Rich, thick oil pastel with creamy opaque body, serrated paper edges, and tight edge flecks.
    OilPastel,
    /// 40-degree chisel-nib marker with calligraphic thin/thick directional contrast.
    Marker,
}

impl StrokeBrush {
    pub const ALL: [Self; 4] = [Self::Default, Self::Crayon, Self::OilPastel, Self::Marker];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Crayon => "crayon",
            Self::OilPastel => "oil_pastel",
            Self::Marker => "marker",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "crayon" => Self::Crayon,
            "oil_pastel" | "oil-pastel" | "pastel" => Self::OilPastel,
            "marker" | "chisel" => Self::Marker,
            _ => Self::Default,
        }
    }
}

/// Rectangle corner radius presets (`0 / 4 / 8 / 14 px`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerRadius {
    Sharp,
    Small,
    #[default]
    Medium,
    Large,
}

impl CornerRadius {
    pub const ALL: [CornerRadius; 4] = [Self::Sharp, Self::Small, Self::Medium, Self::Large];

    pub fn px(self) -> f32 {
        match self {
            Self::Sharp => 0.0,
            Self::Small => 4.0,
            Self::Medium => 8.0,
            Self::Large => 14.0,
        }
    }
}

/// Connector endpoint decoration styles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowHead {
    #[default]
    None,
    OpenV,
    SolidTriangle,
    Stealth,
}

impl ArrowHead {
    pub const ALL: [ArrowHead; 4] = [Self::None, Self::OpenV, Self::SolidTriangle, Self::Stealth];
}

/// Horizontal text alignment for [`ElementKind::Text`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// 8-color semantic document palette with optional custom hex fallback.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanvasColor {
    #[default]
    Ink,
    Gray,
    Blue,
    Green,
    Amber,
    Rose,
    Purple,
    Teal,
    Custom(String),
}

impl CanvasColor {
    /// The 8 built-in semantic palette colors in toolbar display order.
    pub const PALETTE: [CanvasColor; 8] = [
        Self::Ink,
        Self::Gray,
        Self::Blue,
        Self::Green,
        Self::Amber,
        Self::Rose,
        Self::Purple,
        Self::Teal,
    ];

    /// Stroke color resolved for light (`dark = false`) or dark (`dark = true`) theme.
    pub fn stroke_rgba(&self, dark: bool) -> Rgba {
        match self {
            Self::Ink => {
                if dark {
                    Rgba::rgb(0xe4, 0xe4, 0xe7) // #e4e4e7
                } else {
                    Rgba::rgb(0x1e, 0x29, 0x3b) // #1e293b
                }
            }
            Self::Gray => {
                if dark {
                    Rgba::rgb(0x94, 0xa3, 0xb8) // #94a3b8
                } else {
                    Rgba::rgb(0x64, 0x74, 0x8b) // #64748b
                }
            }
            Self::Blue => {
                if dark {
                    Rgba::rgb(0x60, 0xa5, 0xfa) // #60a5fa
                } else {
                    Rgba::rgb(0x3b, 0x82, 0xf6) // #3b82f6
                }
            }
            Self::Green => {
                if dark {
                    Rgba::rgb(0x4a, 0xde, 0x80) // #4ade80
                } else {
                    Rgba::rgb(0x16, 0xa3, 0x4a) // #16a34a
                }
            }
            Self::Amber => {
                if dark {
                    Rgba::rgb(0xfb, 0xbf, 0x24) // #fbbf24
                } else {
                    Rgba::rgb(0xd9, 0x77, 0x06) // #d97706
                }
            }
            Self::Rose => {
                if dark {
                    Rgba::rgb(0xfb, 0x71, 0x85) // #fb7185
                } else {
                    Rgba::rgb(0xe1, 0x1d, 0x48) // #e11d48
                }
            }
            Self::Purple => {
                if dark {
                    Rgba::rgb(0xa7, 0x8b, 0xfa) // #a78bfa
                } else {
                    Rgba::rgb(0x7c, 0x3a, 0xed) // #7c3aed
                }
            }
            Self::Teal => {
                if dark {
                    Rgba::rgb(0x2d, 0xd4, 0xbf) // #2dd4bf
                } else {
                    Rgba::rgb(0x0d, 0x94, 0x88) // #0d9488
                }
            }
            Self::Custom(hex) => {
                Rgba::parse_hex(hex).unwrap_or_else(|| Self::Ink.stroke_rgba(dark))
            }
        }
    }

    /// Soft translucent fill color for [`FillStyle::Tint`].
    pub fn tint_rgba(&self, dark: bool) -> Rgba {
        match self {
            Self::Ink => {
                if dark {
                    Rgba::new(228, 228, 231, 0.09)
                } else {
                    Rgba::new(30, 41, 59, 0.07)
                }
            }
            Self::Gray => {
                if dark {
                    Rgba::new(148, 163, 184, 0.13)
                } else {
                    Rgba::new(100, 116, 139, 0.10)
                }
            }
            Self::Blue => {
                if dark {
                    Rgba::new(96, 165, 250, 0.15)
                } else {
                    Rgba::new(59, 130, 246, 0.11)
                }
            }
            Self::Green => {
                if dark {
                    Rgba::new(74, 222, 128, 0.14)
                } else {
                    Rgba::new(22, 163, 74, 0.11)
                }
            }
            Self::Amber => {
                if dark {
                    Rgba::new(251, 191, 36, 0.14)
                } else {
                    Rgba::new(217, 119, 6, 0.12)
                }
            }
            Self::Rose => {
                if dark {
                    Rgba::new(251, 113, 133, 0.15)
                } else {
                    Rgba::new(225, 29, 72, 0.10)
                }
            }
            Self::Purple => {
                if dark {
                    Rgba::new(167, 139, 250, 0.15)
                } else {
                    Rgba::new(124, 58, 237, 0.10)
                }
            }
            Self::Teal => {
                if dark {
                    Rgba::new(45, 212, 191, 0.14)
                } else {
                    Rgba::new(13, 148, 136, 0.11)
                }
            }
            Self::Custom(_) => self
                .stroke_rgba(dark)
                .with_alpha(if dark { 0.14 } else { 0.11 }),
        }
    }

    /// Opaque card background fill for [`FillStyle::Card`].
    pub fn card_fill_rgba(dark: bool) -> Rgba {
        if dark {
            Rgba::rgb(0x1b, 0x1b, 0x20) // #1b1b20
        } else {
            Rgba::rgb(0xff, 0xff, 0xff) // #ffffff
        }
    }

    /// High-contrast foreground color suitable for text drawn over [`FillStyle::Solid`].
    pub fn solid_contrast_rgba(&self, dark: bool) -> Rgba {
        let c = self.stroke_rgba(dark);
        let luma = 0.299 * f32::from(c.r) + 0.587 * f32::from(c.g) + 0.114 * f32::from(c.b);
        if luma > 160.0 {
            Rgba::rgb(0x18, 0x18, 0x1b)
        } else {
            Rgba::rgb(0xff, 0xff, 0xff)
        }
    }

    /// Resolved stroke hex (`#rrggbb`).
    pub fn stroke_hex(&self, dark: bool) -> String {
        self.stroke_rgba(dark).to_hex()
    }
}

/// All 9 supported shape fill styles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillStyle {
    None,
    #[default]
    Tint,
    Card,
    Hatch,
    CrossHatch,
    Dots,
    Solid,
    Zigzag,
    Marker,
}

impl FillStyle {
    pub const ALL: [FillStyle; 9] = [
        Self::None,
        Self::Tint,
        Self::Card,
        Self::Hatch,
        Self::CrossHatch,
        Self::Dots,
        Self::Solid,
        Self::Zigzag,
        Self::Marker,
    ];
}

/// Stroke thickness presets (`1.5 / 2.2 / 4.0 px`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeWidth {
    Thin,
    #[default]
    Medium,
    Bold,
}

impl StrokeWidth {
    pub const ALL: [StrokeWidth; 3] = [Self::Thin, Self::Medium, Self::Bold];

    pub fn px(self) -> f32 {
        match self {
            Self::Thin => 1.5,
            Self::Medium => 2.2,
            Self::Bold => 4.0,
        }
    }
}

/// Stroke dash style (`Solid` or `Dashed` with `6.0 / 4.5 px`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeStyle {
    #[default]
    Solid,
    Dashed,
}

impl StrokeStyle {
    pub const DASH_LEN: f32 = 6.0;
    pub const DASH_GAP: f32 = 4.5;

    pub fn dash_pattern(self) -> Option<(f32, f32)> {
        match self {
            Self::Solid => None,
            Self::Dashed => Some((Self::DASH_LEN, Self::DASH_GAP)),
        }
    }
}

/// Visual style properties attached to a [`CanvasElement`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ElementStyle {
    pub stroke: CanvasColor,
    pub fill: FillStyle,
    pub stroke_width: StrokeWidth,
    pub stroke_style: StrokeStyle,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
}

impl Default for ElementStyle {
    fn default() -> Self {
        Self {
            stroke: CanvasColor::Ink,
            fill: FillStyle::Tint,
            stroke_width: StrokeWidth::Medium,
            stroke_style: StrokeStyle::Solid,
            opacity: 1.0,
        }
    }
}

impl ElementStyle {
    pub fn clamped_opacity(&self) -> f32 {
        if self.opacity.is_finite() {
            self.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// Normalized attachment point on a shape's boundary so bound connectors follow moves and resizes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShapeAnchor {
    /// Key vertex or edge midpoint (`0..8`: 4 corners/vertices + 4 edge midpoints/diagonals).
    Point { index: u8 },
    /// Continuous position along an edge (`edge`: `0..4` for rect/diamond, `0` for ellipse;
    /// `t`: `0.0..=1.0` along the edge, or normalized angle `theta / TAU` for ellipse).
    Edge { edge: u8, t: f32 },
}

/// Binding of a connector endpoint to a specific shape's edge or vertex.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConnectorBinding {
    pub element_id: u64,
    pub anchor: ShapeAnchor,
}

/// Geometric variant of a [`CanvasElement`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ElementKind {
    Freehand {
        points: Vec<Vec2>,
    },
    /// Wide translucent marker stroke used for highlighting text, shapes, or pasted screenshots.
    Highlighter {
        points: Vec<Vec2>,
    },
    Rect {
        origin: Vec2,
        size: Vec2,
        #[serde(default)]
        radius: CornerRadius,
    },
    Ellipse {
        origin: Vec2,
        size: Vec2,
    },
    Diamond {
        origin: Vec2,
        size: Vec2,
    },
    Connector {
        start: Vec2,
        end: Vec2,
        #[serde(default)]
        start_head: ArrowHead,
        #[serde(default)]
        end_head: ArrowHead,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_binding: Option<ConnectorBinding>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_binding: Option<ConnectorBinding>,
    },
    Text {
        origin: Vec2,
        content: String,
        #[serde(default = "default_font_size")]
        font_size: f32,
        #[serde(default)]
        align: TextAlign,
    },
    /// Embedded raster screenshot/image for in-canvas annotation (`image/png`, `image/jpeg`, `image/webp`).
    Image {
        origin: Vec2,
        size: Vec2,
        mime: String,
        data_base64: String,
    },
    /// Spatial whiteboard card referencing a Markdown note in the vault.
    ///
    /// `note_path` is stored relative to the board file's directory using forward slashes (`/`)
    /// so vaults stay portable across machines. `title` and `excerpt` cache the last rendered
    /// preview for standalone browser/SVG viewing and are refreshed live inside Diana.
    NoteCard {
        origin: Vec2,
        size: Vec2,
        note_path: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        excerpt: String,
    },
    /// Free-form multi-line sticky/markdown text card directly on the whiteboard.
    TextCard {
        origin: Vec2,
        size: Vec2,
        #[serde(default)]
        title: String,
        #[serde(default)]
        body: String,
    },
}

impl ElementKind {
    /// Whether this element kind supports shape fills (`Rect`, `Ellipse`, `Diamond`).
    pub fn is_fillable(&self) -> bool {
        matches!(
            self,
            Self::Rect { .. } | Self::Ellipse { .. } | Self::Diamond { .. }
        )
    }

    /// Whether this element kind is a spatial whiteboard card (`NoteCard` or `TextCard`).
    pub fn is_card(&self) -> bool {
        matches!(self, Self::NoteCard { .. } | Self::TextCard { .. })
    }
}

/// One vector primitive in a [`CanvasDoc`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasElement {
    pub id: u64,
    pub kind: ElementKind,
    #[serde(default)]
    pub style: ElementStyle,
    /// Optional centered text label inside fillable shapes (`Rect`, `Ellipse`, `Diamond`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Optional group identifier shared by elements grouped together via `Ctrl+G`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<u64>,
}

impl CanvasElement {
    /// Creates an unlabelled, ungrouped element with the given `id`, `kind`, and `style`.
    pub fn new(id: u64, kind: ElementKind, style: ElementStyle) -> Self {
        Self {
            id,
            kind,
            style,
            label: None,
            group_id: None,
        }
    }

    /// Returns the non-empty centered shape label if this element is a fillable shape.
    pub fn shape_label(&self) -> Option<&str> {
        if !self.kind.is_fillable() {
            return None;
        }
        self.label.as_deref().filter(|s| !s.is_empty())
    }
}

/// Complete scene document for a Diana custom canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasDoc {
    #[serde(default = "default_version")]
    pub version: u32,
    pub background: CanvasBackground,
    pub stroke_feel: StrokeFeel,
    pub elements: Vec<CanvasElement>,
}

impl Default for CanvasDoc {
    fn default() -> Self {
        Self {
            version: CANVAS_VERSION,
            background: CanvasBackground::Transparent,
            stroke_feel: StrokeFeel::Crisp,
            elements: Vec::new(),
        }
    }
}

impl CanvasDoc {
    /// Creates an empty document with the given default [`StrokeFeel`].
    pub fn new(stroke_feel: StrokeFeel) -> Self {
        Self {
            stroke_feel,
            ..Self::default()
        }
    }

    /// Returns a fresh unique element ID greater than every existing element ID.
    pub fn next_id(&self) -> u64 {
        self.elements
            .iter()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// Returns a fresh unique group ID greater than every existing `group_id`.
    pub fn next_group_id(&self) -> u64 {
        self.elements
            .iter()
            .filter_map(|e| e.group_id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    pub fn get(&self, id: u64) -> Option<&CanvasElement> {
        self.elements.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut CanvasElement> {
        self.elements.iter_mut().find(|e| e.id == id)
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.elements.iter().position(|e| e.id == id)
    }

    /// Appends a new element with an automatically assigned ID and returns that ID.
    pub fn push(&mut self, kind: ElementKind, style: ElementStyle) -> u64 {
        let id = self.next_id();
        self.elements.push(CanvasElement::new(id, kind, style));
        id
    }

    /// Removes the element with `id`, returning it if found.
    pub fn remove(&mut self, id: u64) -> Option<CanvasElement> {
        let idx = self.index_of(id)?;
        Some(self.elements.remove(idx))
    }

    /// Counts total points across all elements (freehand/highlighter sample points + 1 per other).
    pub fn total_points(&self) -> usize {
        self.elements
            .iter()
            .map(|e| match &e.kind {
                ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
                    points.len()
                }
                _ => 1,
            })
            .sum()
    }

    /// Validates schema version, resource limits, and numeric finiteness.
    pub fn validate(&self) -> Result<(), CanvasError> {
        if self.version != CANVAS_VERSION {
            return Err(CanvasError::UnsupportedVersion(self.version));
        }
        if self.elements.len() > MAX_ELEMENTS {
            return Err(CanvasError::TooManyElements {
                count: self.elements.len(),
                limit: MAX_ELEMENTS,
            });
        }
        let points = self.total_points();
        if points > MAX_TOTAL_POINTS {
            return Err(CanvasError::TooManyPoints {
                count: points,
                limit: MAX_TOTAL_POINTS,
            });
        }
        for el in &self.elements {
            if !el.style.opacity.is_finite() {
                return Err(CanvasError::InvalidData(format!(
                    "element {} has non-finite opacity",
                    el.id
                )));
            }
            match &el.kind {
                ElementKind::Freehand { points } | ElementKind::Highlighter { points } => {
                    if points.iter().any(|p| !p.is_finite()) {
                        return Err(CanvasError::InvalidData(format!(
                            "stroke element {} has non-finite point",
                            el.id
                        )));
                    }
                }
                ElementKind::Rect { origin, size, .. }
                | ElementKind::Ellipse { origin, size }
                | ElementKind::Diamond { origin, size } => {
                    if !origin.is_finite() || !size.is_finite() {
                        return Err(CanvasError::InvalidData(format!(
                            "shape element {} has non-finite coordinates",
                            el.id
                        )));
                    }
                }
                ElementKind::Connector { start, end, .. } => {
                    if !start.is_finite() || !end.is_finite() {
                        return Err(CanvasError::InvalidData(format!(
                            "connector element {} has non-finite endpoints",
                            el.id
                        )));
                    }
                }
                ElementKind::Text {
                    origin, font_size, ..
                } => {
                    if !origin.is_finite() || !font_size.is_finite() || *font_size <= 0.0 {
                        return Err(CanvasError::InvalidData(format!(
                            "text element {} has invalid geometry",
                            el.id
                        )));
                    }
                }
                ElementKind::Image {
                    origin,
                    size,
                    mime,
                    data_base64,
                } => {
                    if !origin.is_finite() || !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
                        return Err(CanvasError::InvalidData(format!(
                            "image element {} has invalid bounds",
                            el.id
                        )));
                    }
                    if !is_allowed_image_mime(mime) {
                        return Err(CanvasError::UnsafeSvg(format!(
                            "unsupported embedded image MIME type: {mime}"
                        )));
                    }
                    if data_base64.is_empty() || data_base64.len() > MAX_IMAGE_BASE64_BYTES {
                        return Err(CanvasError::TooLarge {
                            bytes: data_base64.len(),
                            limit: MAX_IMAGE_BASE64_BYTES,
                        });
                    }
                    if !data_base64
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
                    {
                        return Err(CanvasError::InvalidData(format!(
                            "image element {} has invalid base64 payload",
                            el.id
                        )));
                    }
                }
                ElementKind::NoteCard {
                    origin,
                    size,
                    note_path,
                    title,
                    excerpt,
                } => {
                    if !origin.is_finite() || !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
                        return Err(CanvasError::InvalidData(format!(
                            "note card element {} has invalid bounds",
                            el.id
                        )));
                    }
                    if note_path.trim().is_empty() {
                        return Err(CanvasError::InvalidData(format!(
                            "note card element {} has empty note_path",
                            el.id
                        )));
                    }
                    if title.chars().count() > MAX_CARD_TITLE_CHARS
                        || excerpt.chars().count() > MAX_CARD_BODY_CHARS
                    {
                        return Err(CanvasError::InvalidData(format!(
                            "note card element {} exceeds text length limits",
                            el.id
                        )));
                    }
                }
                ElementKind::TextCard {
                    origin,
                    size,
                    title,
                    body,
                } => {
                    if !origin.is_finite() || !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
                        return Err(CanvasError::InvalidData(format!(
                            "text card element {} has invalid bounds",
                            el.id
                        )));
                    }
                    if title.chars().count() > MAX_CARD_TITLE_CHARS
                        || body.chars().count() > MAX_CARD_BODY_CHARS
                    {
                        return Err(CanvasError::InvalidData(format!(
                            "text card element {} exceeds text length limits",
                            el.id
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Allowed safe raster MIME types for embedded [`ElementKind::Image`] annotations.
pub fn is_allowed_image_mime(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/webp")
}

/// Fast header check returning whether `path` is a standalone Diana canvas board `.svg` file.
///
/// Inline drawings stored inside an `assets/` folder are excluded so they do not clutter the
/// sidebar file tree. Reads at most 8 KiB from the file head to check for `<metadata id="diana-canvas-v1">`.
pub fn is_standalone_board_file(path: &Path) -> bool {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        return false;
    }
    if path.parent().and_then(|p| p.file_name()).is_some_and(|n| {
        n.to_string_lossy()
            .eq_ignore_ascii_case(crate::attachment::ASSETS_FOLDER)
    }) {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut head = [0u8; 8192];
    let Ok(n) = file.read(&mut head) else {
        return false;
    };
    let Ok(prefix) = std::str::from_utf8(&head[..n]) else {
        // Fallback: allow UTF-8 cut at the end of the 8 KiB slice.
        let valid_up_to = match std::str::from_utf8(&head[..n]) {
            Ok(s) => s.len(),
            Err(e) => e.valid_up_to(),
        };
        if valid_up_to == 0 {
            return false;
        }
        let s = String::from_utf8_lossy(&head[..valid_up_to]);
        return s.contains(METADATA_ID);
    };
    prefix.contains(METADATA_ID)
}

/// Extracts a clean plain-text preview of up to `max_lines` lines from Markdown note content
/// for rendering inside a [`ElementKind::NoteCard`].
pub fn extract_note_preview(markdown: &str, max_lines: usize) -> String {
    if max_lines == 0 {
        return String::new();
    }
    let body = strip_leading_frontmatter(markdown);
    let mut out = Vec::new();
    let mut in_fence = false;

    for raw in body.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.is_empty()
            || trimmed == "---"
            || trimmed == "***"
            || trimmed == "___"
            || (trimmed.starts_with('|')
                && trimmed.ends_with('|')
                && trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')))
        {
            continue;
        }
        let cleaned = clean_markdown_preview_line(trimmed);
        if cleaned.is_empty() {
            continue;
        }
        out.push(truncate_chars(&cleaned, 72));
        if out.len() >= max_lines {
            break;
        }
    }
    out.join("\n")
}

fn strip_leading_frontmatter(markdown: &str) -> &str {
    let text = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let rest = if let Some(r) = text.strip_prefix("---\r\n") {
        r
    } else if let Some(r) = text.strip_prefix("---\n") {
        r
    } else {
        return text;
    };
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let t = line.trim();
        offset += line.len();
        if t == "---" || t == "..." {
            return &rest[offset..];
        }
    }
    text
}

fn clean_markdown_preview_line(line: &str) -> String {
    // Strip heading hashes, blockquote markers, and list/task bullets into clean display prefixes.
    let (prefix, mut body) = if let Some(rest) = line
        .strip_prefix("- [x] ")
        .or_else(|| line.strip_prefix("- [X] "))
    {
        ("☑ ", rest)
    } else if let Some(rest) = line.strip_prefix("- [ ] ") {
        ("☐ ", rest)
    } else if let Some(rest) = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))
    {
        ("• ", rest)
    } else if let Some(rest) = line.strip_prefix("> ") {
        ("│ ", rest)
    } else if line.starts_with('#') {
        let stripped = line.trim_start_matches('#');
        if let Some(rest) = stripped.strip_prefix(' ') {
            ("", rest)
        } else {
            ("", line)
        }
    } else {
        ("", line)
    };

    body = body.trim();
    let mut out = String::with_capacity(prefix.len() + body.len());
    out.push_str(prefix);

    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // Inline image ![alt](url) -> [alt] or Image
        if chars[i] == '!'
            && i + 1 < chars.len()
            && chars[i + 1] == '['
            && let Some((label, end_idx)) = parse_md_link_at(&chars, i + 1)
        {
            if !label.is_empty() {
                out.push('[');
                out.push_str(&label);
                out.push(']');
            }
            i = end_idx;
            continue;
        }
        // Inline link [label](url) -> label
        if chars[i] == '['
            && let Some((label, end_idx)) = parse_md_link_at(&chars, i)
        {
            out.push_str(&label);
            i = end_idx;
            continue;
        }
        // Strip inline emphasis/code/highlight markers
        if matches!(chars[i], '*' | '_' | '`' | '~') {
            i += 1;
            continue;
        }
        if chars[i] == '=' && i + 1 < chars.len() && chars[i + 1] == '=' {
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    out.trim().to_owned()
}

fn parse_md_link_at(chars: &[char], open_bracket: usize) -> Option<(String, usize)> {
    let mut j = open_bracket + 1;
    while j < chars.len() && chars[j] != ']' {
        j += 1;
    }
    if j + 1 >= chars.len() || chars[j + 1] != '(' {
        return None;
    }
    let label: String = chars[open_bracket + 1..j].iter().collect();
    let mut k = j + 2;
    while k < chars.len() && chars[k] != ')' {
        k += 1;
    }
    if k >= chars.len() {
        return None;
    }
    Some((label, k + 1))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Computes a portable forward-slash relative path from `from_dir` to `to_file` (both inside vault).
pub fn relative_board_note_path(from_dir: &Path, to_file: &Path) -> String {
    let from_comps: Vec<_> = from_dir.components().collect();
    let to_comps: Vec<_> = to_file.components().collect();
    let common = from_comps
        .iter()
        .zip(to_comps.iter())
        .take_while(|(a, b)| a == b)
        .count();

    let mut parts = Vec::new();
    for _ in common..from_comps.len() {
        parts.push("..".to_owned());
    }
    for comp in &to_comps[common..] {
        if let Component::Normal(os) = comp {
            parts.push(os.to_string_lossy().into_owned());
        }
    }
    parts.join("/")
}

/// Resolves a [`ElementKind::NoteCard`] `note_path` relative to `board_dir`, ensuring it stays
/// inside `vault_root` and points to a `.md` path.
pub fn resolve_board_note_path(
    vault_root: &Path,
    board_dir: &Path,
    note_path: &str,
) -> Option<PathBuf> {
    let trimmed = note_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let decoded = crate::link::percent_decode(trimmed);
    let raw = if let Some(rooted) = decoded.strip_prefix('/') {
        vault_root.join(rooted)
    } else {
        board_dir.join(decoded)
    };
    let normalized = normalize_lexical_path(&raw)?;
    if !normalized.starts_with(vault_root) {
        return None;
    }
    if !normalized
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
    {
        return None;
    }
    Some(normalized)
}

fn normalize_lexical_path(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    Some(out)
}

/// Updates [`ElementKind::NoteCard`] paths (and titles) inside `doc` when notes or folders are
/// renamed/moved, or when the board file itself moves from `old_board_dir` to `new_board_dir`.
/// Returns the number of note card references updated.
pub fn rewrite_board_note_links(
    doc: &mut CanvasDoc,
    vault_root: &Path,
    old_board_dir: &Path,
    new_board_dir: &Path,
    renames: &[(PathBuf, PathBuf)],
) -> usize {
    let mut updated = 0usize;
    for el in &mut doc.elements {
        let ElementKind::NoteCard {
            note_path, title, ..
        } = &mut el.kind
        else {
            continue;
        };
        let Some(resolved) = resolve_board_note_path(vault_root, old_board_dir, note_path) else {
            continue;
        };
        let new_target = renames
            .iter()
            .find(|(old, _)| *old == resolved)
            .map(|(_, new)| new.clone())
            .unwrap_or_else(|| resolved.clone());
        let next_rel = relative_board_note_path(new_board_dir, &new_target);
        let next_title = new_target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(title.as_str())
            .to_owned();
        if *note_path != next_rel || (new_target != resolved && *title != next_title) {
            *note_path = next_rel;
            if new_target != resolved {
                *title = next_title;
            }
            updated += 1;
        }
    }
    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroke_feel_round_trips_config_strings() {
        assert_eq!(StrokeFeel::Crisp.as_str(), "crisp");
        assert_eq!(StrokeFeel::Sketch.as_str(), "sketch");
        assert_eq!(StrokeFeel::from_str_lossy("crisp"), StrokeFeel::Crisp);
        assert_eq!(StrokeFeel::from_str_lossy("SKETCH"), StrokeFeel::Sketch);
        assert_eq!(StrokeFeel::from_str_lossy("unknown"), StrokeFeel::Crisp);
    }

    #[test]
    fn semantic_palette_matches_spec_values() {
        assert_eq!(CanvasColor::Ink.stroke_hex(false), "#1e293b");
        assert_eq!(CanvasColor::Ink.stroke_hex(true), "#e4e4e7");
        assert_eq!(CanvasColor::Blue.stroke_hex(false), "#3b82f6");
        assert_eq!(CanvasColor::Blue.stroke_hex(true), "#60a5fa");
        assert_eq!(CanvasColor::Green.stroke_hex(false), "#16a34a");
        assert_eq!(CanvasColor::Green.stroke_hex(true), "#4ade80");
        assert_eq!(CanvasColor::Amber.stroke_hex(false), "#d97706");
        assert_eq!(CanvasColor::Amber.stroke_hex(true), "#fbbf24");
        assert_eq!(CanvasColor::Rose.stroke_hex(false), "#e11d48");
        assert_eq!(CanvasColor::Rose.stroke_hex(true), "#fb7185");
        assert_eq!(CanvasColor::Purple.stroke_hex(false), "#7c3aed");
        assert_eq!(CanvasColor::Purple.stroke_hex(true), "#a78bfa");
        assert_eq!(CanvasColor::Teal.stroke_hex(false), "#0d9488");
        assert_eq!(CanvasColor::Teal.stroke_hex(true), "#2dd4bf");
        assert_eq!(CanvasColor::Gray.stroke_hex(false), "#64748b");
        assert_eq!(CanvasColor::Gray.stroke_hex(true), "#94a3b8");

        assert_eq!(CanvasColor::card_fill_rgba(false).to_hex(), "#ffffff");
        assert_eq!(CanvasColor::card_fill_rgba(true).to_hex(), "#1b1b20");

        let custom = CanvasColor::Custom("#ff00aa".into());
        assert_eq!(custom.stroke_hex(false), "#ff00aa");
        let invalid = CanvasColor::Custom("not-a-color".into());
        assert_eq!(invalid.stroke_hex(false), "#1e293b");
    }

    #[test]
    fn next_id_and_limits_validation() {
        let mut doc = CanvasDoc::default();
        assert_eq!(doc.next_id(), 1);
        let id1 = doc.push(
            ElementKind::Rect {
                origin: Vec2::new(0.0, 0.0),
                size: Vec2::new(10.0, 10.0),
                radius: CornerRadius::Medium,
            },
            ElementStyle::default(),
        );
        let id2 = doc.push(
            ElementKind::Ellipse {
                origin: Vec2::new(20.0, 20.0),
                size: Vec2::new(30.0, 30.0),
            },
            ElementStyle::default(),
        );
        assert_eq!((id1, id2), (1, 2));
        assert_eq!(doc.next_id(), 3);
        assert!(doc.validate().is_ok());

        doc.version = 99;
        assert!(matches!(
            doc.validate(),
            Err(CanvasError::UnsupportedVersion(99))
        ));
    }
}
