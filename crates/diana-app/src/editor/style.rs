//! How a display run looks: fonts, colors and decorations for live rendering.

use diana_core::callout::CalloutColor;
use diana_core::card::CardStyle;
use diana_core::display::RunStyle;
use diana_core::highlight::Token;
use gpui::{
    Font, FontStyle, FontWeight, Hsla, Pixels, StrikethroughStyle, TextRun, UnderlineStyle, hsla,
    px,
};

/// Visual style of `==highlight==` spans in Live mode (A through K).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HighlightStyle {
    /// A: Flat full-height `TextRun` background.
    Flat,
    /// B: Rounded highlighter pill behind the text.
    Pill,
    /// C: Half-height bottom highlighter stroke.
    #[default]
    HalfStroke,
    /// D: Faint full-height tint with a crisp bottom accent line.
    TintUnderline,
    /// E: Solid thick bottom underline without background fill.
    Underline,
    /// F: Native GPUI wavy underline.
    Wavy,
    /// G: Soft rounded pill with tinted foreground text.
    Badge,
    /// H: Dual-layered highlighter (faint wash + stronger bottom band).
    DualStroke,
    /// I: Hand-drawn chisel-tip marker brush stroke.
    SketchBrush,
    /// J: Hand-drawn double freehand underline.
    SketchDouble,
    /// K: Hand-drawn open-ended pen circle around the phrase.
    SketchCircle,
}

impl HighlightStyle {
    pub const ALL: &'static [Self] = &[
        Self::Flat,
        Self::Pill,
        Self::HalfStroke,
        Self::TintUnderline,
        Self::Underline,
        Self::Wavy,
        Self::Badge,
        Self::DualStroke,
        Self::SketchBrush,
        Self::SketchDouble,
        Self::SketchCircle,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Pill => "pill",
            Self::HalfStroke => "half_stroke",
            Self::TintUnderline => "tint_underline",
            Self::Underline => "underline",
            Self::Wavy => "wavy",
            Self::Badge => "badge",
            Self::DualStroke => "dual_stroke",
            Self::SketchBrush => "sketch_brush",
            Self::SketchDouble => "sketch_double",
            Self::SketchCircle => "sketch_circle",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }
}

/// Color palette for `==highlight==` spans in Live mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HighlightColor {
    #[default]
    Mint,
    Teal,
    Rose,
    Lavender,
    Sky,
    Warm,
    Peach,
}

/// Derived RGBA/HSLA tones for one [`HighlightColor`] in light or dark mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightTones {
    /// Very faint wash (used for style D, G, H upper half, I soft pass).
    pub soft_bg: Hsla,
    /// Standard highlighter fill (used for style A, B).
    pub mid_bg: Hsla,
    /// Stronger band / stroke (used for style C, D/E/F/J/K strokes, H/I lower band).
    pub strong: Hsla,
    /// Tinted foreground text color (used for style G).
    pub badge_fg: Hsla,
}

impl HighlightColor {
    pub const ALL: &'static [Self] = &[
        Self::Mint,
        Self::Teal,
        Self::Rose,
        Self::Lavender,
        Self::Sky,
        Self::Warm,
        Self::Peach,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Mint => "mint",
            Self::Teal => "teal",
            Self::Rose => "rose",
            Self::Lavender => "lavender",
            Self::Sky => "sky",
            Self::Warm => "warm",
            Self::Peach => "peach",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.id() == id)
    }

    /// Solid color dot for pickers and settings UI.
    pub fn swatch(self) -> Hsla {
        match self {
            Self::Mint => hsla(0.435, 0.72, 0.48, 1.0),
            Self::Teal => hsla(0.480, 0.72, 0.45, 1.0),
            Self::Rose => hsla(0.972, 0.88, 0.62, 1.0),
            Self::Lavender => hsla(0.717, 0.85, 0.68, 1.0),
            Self::Sky => hsla(0.550, 0.90, 0.56, 1.0),
            Self::Warm => hsla(0.130, 0.92, 0.52, 1.0),
            Self::Peach => hsla(0.075, 0.94, 0.62, 1.0),
        }
    }

    /// Theme-adapted tones for light or dark backgrounds.
    pub fn tones(self, dark: bool) -> HighlightTones {
        let (h, s, light_l, dark_l, badge_light_l, badge_dark_l) = match self {
            Self::Mint => (0.435, 0.72, 0.48, 0.52, 0.28, 0.74),
            Self::Teal => (0.480, 0.70, 0.46, 0.52, 0.27, 0.72),
            Self::Rose => (0.972, 0.86, 0.60, 0.62, 0.40, 0.78),
            Self::Lavender => (0.717, 0.82, 0.64, 0.66, 0.42, 0.80),
            Self::Sky => (0.550, 0.86, 0.56, 0.58, 0.34, 0.76),
            Self::Warm => (0.130, 0.92, 0.52, 0.50, 0.34, 0.74),
            Self::Peach => (0.075, 0.92, 0.58, 0.58, 0.38, 0.76),
        };
        if dark {
            HighlightTones {
                soft_bg: hsla(h, s, dark_l, 0.16),
                mid_bg: hsla(h, s, dark_l, 0.26),
                strong: hsla(h, s, dark_l, 0.44),
                badge_fg: hsla(h, s * 0.85, badge_dark_l, 1.0),
            }
        } else {
            let strong_a = if self == Self::Warm { 0.48 } else { 0.40 };
            HighlightTones {
                soft_bg: hsla(h, s, light_l, 0.13),
                mid_bg: hsla(h, s, light_l, 0.28),
                strong: hsla(h, s, light_l, strong_a),
                badge_fg: hsla(h, s * 0.88, badge_light_l, 1.0),
            }
        }
    }
}

/// Visual container frame drawn behind an embedded Diana canvas SVG in Live mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CanvasFrameStyle {
    /// Opaque paper card + soft outer shadow + 1 px border.
    Card,
    /// Opaque paper card + subtle 16 px dot grid + 1 px border + soft outer shadow.
    #[default]
    DottedCard,
    /// Flat opaque paper card + subtle 16 px dot grid + 1 px border (no shadow).
    DottedFlat,
    /// Code-block sibling: faint surface tint + 1 px border (flat, no shadow).
    Tint,
}

impl CanvasFrameStyle {
    pub const ALL: &'static [Self] = &[Self::Card, Self::DottedCard, Self::DottedFlat, Self::Tint];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::DottedCard => "dotted_card",
            Self::DottedFlat => "dotted_flat",
            Self::Tint => "tint",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.id() == id)
    }
}

/// The colors the editor draws with besides the text color (which it takes from the text style
/// it is placed in). The code that hosts the editor builds this from whatever theme or UI
/// library it uses; the editor itself knows nothing about them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Editor page background color (used for overlays such as typewriter focus dimming).
    pub background: Hsla,
    pub block_control_background: Hsla,
    pub highlight_style: HighlightStyle,
    pub highlight_color: HighlightColor,
    pub card_style: CardStyle,
    pub canvas_frame_style: CanvasFrameStyle,
    pub canvas_stroke_feel: diana_core::canvas::StrokeFeel,
    pub canvas_stroke_brush: diana_core::canvas::StrokeBrush,
    /// Opaque surface behind embedded Diana canvas SVGs so outer drop shadows never bleed through.
    pub canvas_card_background: Hsla,
    /// Subtle dot color painted inside `DottedCard` / `DottedFlat` embedded canvas frames.
    pub canvas_dot_color: Hsla,
    pub link: Hsla,
    pub code_background: Hsla,
    /// Revealed markers and frontmatter.
    pub marker: Hsla,
    pub caret: Hsla,
    pub handle: Hsla,
    pub drag_background: Hsla,
    pub drag_shadow: Hsla,
    pub handle_hover: Hsla,
    /// The selection highlight (include its transparency).
    pub selection: Hsla,
    /// In-note search match highlight (include its transparency).
    pub search_match: Hsla,
    /// Active in-note search match highlight (include its transparency).
    pub search_active_match: Hsla,
    /// The vertical bar left of quoted text.
    pub quote_bar: Hsla,
    /// The background behind a code block (include its transparency).
    pub code_block_background: Hsla,
    /// An inline `#tag`: its text and the faint background behind it (include the transparency).
    pub tag: Hsla,
    pub tag_background: Hsla,
    /// The 1 px outline of a code block.
    pub code_block_border: Hsla,
    /// Horizontal rules.
    pub rule: Hsla,
    pub table_border: Hsla,
    pub table_header_background: Hsla,
    /// The thin line around a picture (a soft shadow is drawn with it).
    pub image_border: Hsla,
    /// The alt text shown while an image is missing or loading.
    pub image_placeholder: Hsla,
    /// A checked task box.
    pub checkbox: Hsla,
    /// The tick inside a checked task box.
    pub checkbox_check: Hsla,
    /// Syntax highlighting in code blocks.
    pub syntax_keyword: Hsla,
    pub syntax_string: Hsla,
    pub syntax_comment: Hsla,
    pub syntax_number: Hsla,
    pub syntax_constant: Hsla,
    pub syntax_function: Hsla,
    pub syntax_type: Hsla,
    /// Operators (`+`, `=`, `->`) and punctuation (brackets, `;`, `,`): quieter than the text.
    pub syntax_operator: Hsla,
    pub syntax_punctuation: Hsla,
}

impl Palette {
    /// Returns a copy of this palette with every color's alpha scaled by `alpha` (0..=1).
    pub fn with_opacity(self, alpha: f32) -> Self {
        let f = |c: Hsla| Hsla {
            a: (c.a * alpha).clamp(0.0, 1.0),
            ..c
        };
        Self {
            dark: self.dark,
            background: f(self.background),
            block_control_background: f(self.block_control_background),
            highlight_style: self.highlight_style,
            highlight_color: self.highlight_color,
            card_style: self.card_style,
            canvas_frame_style: self.canvas_frame_style,
            canvas_stroke_feel: self.canvas_stroke_feel,
            canvas_stroke_brush: self.canvas_stroke_brush,
            canvas_card_background: f(self.canvas_card_background),
            canvas_dot_color: f(self.canvas_dot_color),
            link: f(self.link),
            code_background: f(self.code_background),
            marker: f(self.marker),
            caret: f(self.caret),
            handle: f(self.handle),
            drag_background: f(self.drag_background),
            drag_shadow: f(self.drag_shadow),
            handle_hover: f(self.handle_hover),
            selection: f(self.selection),
            search_match: f(self.search_match),
            search_active_match: f(self.search_active_match),
            quote_bar: f(self.quote_bar),
            code_block_background: f(self.code_block_background),
            tag: f(self.tag),
            tag_background: f(self.tag_background),
            code_block_border: f(self.code_block_border),
            rule: f(self.rule),
            table_border: f(self.table_border),
            table_header_background: f(self.table_header_background),
            image_border: f(self.image_border),
            image_placeholder: f(self.image_placeholder),
            checkbox: f(self.checkbox),
            checkbox_check: f(self.checkbox_check),
            syntax_keyword: f(self.syntax_keyword),
            syntax_string: f(self.syntax_string),
            syntax_comment: f(self.syntax_comment),
            syntax_number: f(self.syntax_number),
            syntax_constant: f(self.syntax_constant),
            syntax_function: f(self.syntax_function),
            syntax_type: f(self.syntax_type),
            syntax_operator: f(self.syntax_operator),
            syntax_punctuation: f(self.syntax_punctuation),
        }
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            dark: false,
            background: hsla(0.0, 0.0, 1.0, 1.0),
            block_control_background: hsla(0.0, 0.0, 1.0, 1.0),
            highlight_style: HighlightStyle::default(),
            highlight_color: HighlightColor::default(),
            card_style: CardStyle::default(),
            canvas_frame_style: CanvasFrameStyle::default(),
            canvas_stroke_feel: diana_core::canvas::StrokeFeel::default(),
            canvas_stroke_brush: diana_core::canvas::StrokeBrush::default(),
            canvas_card_background: hsla(0.0, 0.0, 1.0, 1.0),
            canvas_dot_color: hsla(0.0, 0.0, 0.1, 0.09),
            link: hsla(0.6, 0.8, 0.45, 1.0),
            code_background: hsla(0.0, 0.0, 0.5, 0.15),
            marker: hsla(0.0, 0.0, 0.5, 1.0),
            caret: hsla(0.6, 0.8, 0.45, 1.0),
            selection: hsla(0.6, 0.8, 0.45, 0.3),
            search_match: hsla(0.13, 0.85, 0.55, 0.25),
            search_active_match: hsla(0.08, 0.9, 0.55, 0.45),
            quote_bar: hsla(0.0, 0.0, 0.6, 1.0),
            code_block_background: hsla(0.0, 0.0, 0.5, 0.12),
            drag_background: hsla(0.0, 0.0, 1.0, 0.94),
            drag_shadow: hsla(0.0, 0.0, 0.0, 0.22),
            handle: hsla(0.0, 0.0, 0.5, 1.0),
            handle_hover: hsla(0.0, 0.0, 0.15, 1.0),
            code_block_border: hsla(0.0, 0.0, 0.5, 0.3),
            tag: hsla(0.58, 0.7, 0.42, 1.0),
            tag_background: hsla(0.58, 0.7, 0.5, 0.12),
            rule: hsla(0.0, 0.0, 0.6, 1.0),
            table_border: hsla(0.0, 0.0, 0.6, 1.0),
            table_header_background: hsla(0.0, 0.0, 0.5, 0.12),
            image_border: hsla(0.0, 0.0, 0.5, 0.3),
            image_placeholder: hsla(0.0, 0.0, 0.5, 1.0),
            checkbox: hsla(0.6, 0.8, 0.45, 1.0),
            checkbox_check: hsla(0.0, 0.0, 1.0, 1.0),
            syntax_keyword: hsla(0.8, 0.6, 0.45, 1.0),
            syntax_string: hsla(0.35, 0.6, 0.35, 1.0),
            syntax_comment: hsla(0.0, 0.0, 0.5, 1.0),
            syntax_number: hsla(0.5, 0.7, 0.35, 1.0),
            syntax_constant: hsla(0.5, 0.7, 0.35, 1.0),
            syntax_function: hsla(0.6, 0.7, 0.45, 1.0),
            syntax_type: hsla(0.1, 0.7, 0.4, 1.0),
            syntax_operator: hsla(0.55, 0.3, 0.4, 1.0),
            syntax_punctuation: hsla(0.0, 0.0, 0.42, 1.0),
        }
    }
}

impl Palette {
    /// The same palette with the syntax colors of a fixed code theme (after One Light and One
    /// Dark) for a light or a dark page. They are tuned to read on the code block background,
    /// which the theme's own accent colors are not.
    pub fn with_syntax(self, dark: bool) -> Self {
        if dark {
            Self {
                syntax_keyword: hsla(0.794, 0.60, 0.67, 1.0),
                syntax_string: hsla(0.264, 0.38, 0.62, 1.0),
                syntax_comment: hsla(0.611, 0.09, 0.52, 1.0),
                syntax_number: hsla(0.08, 0.54, 0.61, 1.0),
                syntax_constant: hsla(0.52, 0.47, 0.55, 1.0),
                syntax_function: hsla(0.575, 0.82, 0.66, 1.0),
                syntax_type: hsla(0.108, 0.67, 0.69, 1.0),
                syntax_operator: hsla(0.52, 0.30, 0.62, 1.0),
                syntax_punctuation: hsla(0.0, 0.0, 0.62, 1.0),
                ..self
            }
        } else {
            Self {
                syntax_keyword: hsla(0.833, 0.63, 0.40, 1.0),
                syntax_string: hsla(0.331, 0.34, 0.40, 1.0),
                syntax_comment: hsla(0.64, 0.06, 0.52, 1.0),
                syntax_number: hsla(0.07, 0.85, 0.38, 1.0),
                syntax_constant: hsla(0.547, 0.98, 0.36, 1.0),
                syntax_function: hsla(0.614, 0.87, 0.55, 1.0),
                syntax_type: hsla(0.114, 0.99, 0.34, 1.0),
                syntax_operator: hsla(0.556, 0.30, 0.40, 1.0),
                syntax_punctuation: hsla(0.0, 0.0, 0.42, 1.0),
                ..self
            }
        }
    }

    /// The colors as bits, for cache keys.
    pub fn bits(&self) -> [u32; 116] {
        let mut out = [0u32; 116];
        let colors = [
            self.link,
            self.code_background,
            self.marker,
            self.caret,
            self.selection,
            self.search_match,
            self.search_active_match,
            self.quote_bar,
            self.code_block_background,
            self.code_block_border,
            self.tag,
            self.tag_background,
            self.rule,
            self.table_border,
            self.table_header_background,
            self.image_border,
            self.image_placeholder,
            self.checkbox,
            self.checkbox_check,
            self.syntax_keyword,
            self.syntax_string,
            self.syntax_comment,
            self.syntax_number,
            self.syntax_constant,
            self.syntax_function,
            self.syntax_type,
            self.syntax_operator,
            self.syntax_punctuation,
        ];
        for (i, c) in colors.iter().enumerate() {
            out[i * 4] = c.h.to_bits();
            out[i * 4 + 1] = c.s.to_bits();
            out[i * 4 + 2] = c.l.to_bits();
            out[i * 4 + 3] = c.a.to_bits();
        }
        out[112] = u32::from(self.dark);
        out[113] = self.highlight_style as u32;
        out[114] = self.highlight_color as u32;
        out[115] = self.card_style as u32;
        out
    }
}

/// The appearance of unordered list markers in Live mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListStyle {
    #[default]
    Classic,
    Diamond,
    DiamondGuides,
}

impl ListStyle {
    pub const ALL: [Self; 3] = [Self::Classic, Self::Diamond, Self::DiamondGuides];

    pub fn id(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Diamond => "diamond",
            Self::DiamondGuides => "diamond_guides",
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|style| style.id() == id)
            .unwrap_or_default()
    }
}

/// Typography options for Live mode, independent of the UI theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Typography {
    /// Extra vertical space after a non-empty paragraph (px).
    pub paragraph_spacing: f32,
    /// Extra vertical space between items in a list (px).
    pub list_item_spacing: f32,
    pub list_style: ListStyle,
    /// Vertical breathing room above and below block elements (px).
    pub block_margin: f32,
    /// Multiplier for top spacing above headings (e.g. `1.35`).
    pub heading_spacing: f32,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            paragraph_spacing: 10.0,
            list_item_spacing: 6.0,
            list_style: ListStyle::default(),
            block_margin: 14.0,
            heading_spacing: 1.35,
        }
    }
}

impl Typography {
    /// Stable bit representation for layout cache keys.
    pub fn bits(&self) -> [u32; 5] {
        [
            self.paragraph_spacing.to_bits(),
            self.list_item_spacing.to_bits(),
            self.block_margin.to_bits(),
            self.heading_spacing.to_bits(),
            self.list_style as u32,
        ]
    }
}

/// Default monospace font family name for code and Source mode (bundled at start-up).
pub const fn default_mono_font_family() -> &'static str {
    "JetBrains Mono"
}

/// Sizes of the block elements, derived from the body font size so they follow it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockMetrics {
    /// How far each list nesting level moves the text right.
    pub indent_per_level: Pixels,
    /// Room for the bullet or number left of a list item's text.
    pub gutter_width: Pixels,
    pub list_style: ListStyle,
    /// How far quoted text sits from the left edge (the bar is inside this space).
    pub quote_indent: Pixels,
    pub quote_bar_width: Pixels,
    /// Space between a code block's edge and its text, sideways and above the first and below
    /// the last line.
    pub code_padding_x: Pixels,
    pub code_padding_y: Pixels,
    /// Empty space outside a code block, above and below it.
    pub code_margin: Pixels,
    /// Extra room at the top of a block that shows its language label, so the label sits above
    /// the code instead of on it.
    pub code_label_band: Pixels,
    pub code_radius: Pixels,
    /// Space above and below an image.
    pub image_padding: Pixels,
    pub rule_thickness: Pixels,
    pub table_cell_padding: Pixels,
    pub image_max_height: Pixels,
    /// Padding and border geometry for callout cards.
    pub callout_padding_x: Pixels,
    pub callout_padding_y: Pixels,
    pub callout_margin: Pixels,
    pub callout_bar_width: Pixels,
    pub callout_radius: Pixels,
}

/// The size of a code block's text, and its line height, relative to the body text.
pub const CODE_SCALE: f32 = 0.9;

impl BlockMetrics {
    pub const HANDLE_WIDTH: f32 = 26.0;
    pub const TABLE_HANDLE_BAND: f32 = 16.0;
    pub fn new(font_size: Pixels) -> Self {
        Self {
            indent_per_level: font_size * 1.6,
            // wide enough for a two-digit number ("10.") right-aligned against the text
            gutter_width: font_size * 2.0,
            list_style: ListStyle::default(),
            quote_indent: font_size * 1.0,
            quote_bar_width: px(3.0),
            code_padding_x: font_size * 1.0,
            code_padding_y: font_size * 0.65,
            code_margin: font_size * 0.4,
            code_label_band: font_size * 1.15,
            code_radius: px(8.0),
            image_padding: font_size * 0.25,
            rule_thickness: px(1.0),
            table_cell_padding: font_size * 0.6,
            image_max_height: font_size * 28.0,
            callout_padding_x: font_size * 1.0,
            callout_padding_y: font_size * 0.65,
            callout_margin: font_size * 0.4,
            callout_bar_width: px(3.5),
            callout_radius: px(8.0),
        }
    }

    pub fn with_typography(font_size: Pixels, typography: &Typography) -> Self {
        let mut metrics = Self::new(font_size);
        metrics.list_style = typography.list_style;
        let bm = px(typography.block_margin.max(0.0));
        metrics.code_margin = bm;
        metrics.callout_margin = bm;
        metrics.image_padding = (bm * 0.75).max(px(4.0));
        metrics
    }
}

/// `(accent, background, border)` colors for a callout card in light or dark theme.
pub fn callout_colors(color: CalloutColor, dark: bool) -> (Hsla, Hsla, Hsla) {
    let (h, s) = match color {
        CalloutColor::Red => (0.00, 0.76),
        CalloutColor::Orange => (0.07, 0.85),
        CalloutColor::Yellow => (0.12, 0.85),
        CalloutColor::Green => (0.38, 0.62),
        CalloutColor::Teal => (0.49, 0.65),
        CalloutColor::Blue => (0.59, 0.78),
        CalloutColor::Purple => (0.75, 0.65),
        CalloutColor::Pink => (0.92, 0.70),
        CalloutColor::Gray => (0.00, 0.00),
    };
    if dark {
        let accent_l = if color == CalloutColor::Gray {
            0.68
        } else {
            0.66
        };
        let accent = hsla(h, s, accent_l, 1.0);
        let bg = hsla(h, s * 0.7, 0.55, 0.11);
        let border = hsla(h, s * 0.7, 0.60, 0.26);
        (accent, bg, border)
    } else {
        let accent_l = match color {
            CalloutColor::Yellow => 0.36,
            CalloutColor::Gray => 0.42,
            _ => 0.43,
        };
        let accent = hsla(h, s, accent_l, 1.0);
        let bg = hsla(h, s * 0.85, 0.50, 0.08);
        let border = hsla(h, s * 0.7, 0.48, 0.24);
        (accent, bg, border)
    }
}

/// How much bigger than the body text a heading of `level` is (1.0 for no heading).
pub fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 1.75,
        2 => 1.45,
        3 => 1.25,
        4 => 1.1,
        _ => 1.0,
    }
}

/// Compact line height for a heading of `level`, so wrapped multi-line headings stay cohesive
/// instead of inheriting the body's looser line height.
pub fn heading_line_height(level: u8, font_size: Pixels, body_line_height: Pixels) -> Pixels {
    let scale = heading_scale(level);
    let compact_mult = match level {
        1 => 1.26,
        2 => 1.30,
        3 => 1.35,
        4..=6 => 1.40,
        _ => return body_line_height,
    };
    let compact = (font_size * scale * compact_mult).round();
    compact.min(body_line_height * scale)
}

/// Extra vertical breathing room `(pad_top, pad_bottom)` around a heading of `level`, scaled
/// from the body `font_size` and `heading_spacing` so headings clearly separate sections while
/// staying visually anchored to the paragraph below them.
pub fn heading_padding(level: u8, font_size: Pixels, heading_spacing: f32) -> (Pixels, Pixels) {
    let s = heading_spacing.max(0.0);
    match level {
        1 => (font_size * 1.10 * s, font_size * 0.45),
        2 => (font_size * 0.92 * s, font_size * 0.35),
        3 => (font_size * 0.70 * s, font_size * 0.28),
        4..=6 => (font_size * 0.45 * s, font_size * 0.20),
        _ => (Pixels::ZERO, Pixels::ZERO),
    }
}

/// The text run for `len` bytes drawn in `style`. `base` and `mono` are the body and the
/// fixed-width font; `color` is the body text color.
pub fn run_for(
    style: RunStyle,
    len: usize,
    base: &Font,
    mono: &Font,
    color: Hsla,
    palette: &Palette,
) -> TextRun {
    let fixed = style.code || style.block_code || style.front_matter;
    let mut font = if fixed { mono.clone() } else { base.clone() };
    if style.bold {
        font.weight = FontWeight::BOLD;
    } else if style.heading > 0 {
        font.weight = match style.heading {
            1 | 2 => FontWeight::BOLD,
            3 | 4 => FontWeight::SEMIBOLD,
            _ => FontWeight::MEDIUM,
        };
    }
    // revealed markers stay upright so they do not lean with the text they surround
    if (style.italic && !style.marker) || style.token == Some(Token::Comment) {
        font.style = FontStyle::Italic;
    }
    let highlighted = style.highlight && !style.marker && !style.block_code && !style.front_matter;
    let hl_tones = highlighted.then(|| palette.highlight_color.tones(palette.dark));
    let mut color = color;
    if let Some(tones) = hl_tones
        && palette.highlight_style == HighlightStyle::Badge
    {
        color = tones.badge_fg;
    }
    if style.link {
        color = palette.link;
    }
    if style.tag {
        color = palette.tag;
    }
    if let Some(token) = style.token {
        color = match token {
            Token::Keyword => palette.syntax_keyword,
            Token::String => palette.syntax_string,
            Token::Comment => palette.syntax_comment,
            Token::Number => palette.syntax_number,
            Token::Constant => palette.syntax_constant,
            Token::Function => palette.syntax_function,
            Token::Type => palette.syntax_type,
            Token::Operator => palette.syntax_operator,
            Token::Punctuation => palette.syntax_punctuation,
        };
    }
    if style.strike && !style.marker {
        color = hsla(color.h, color.s, color.l, color.a * 0.55);
    }
    if style.front_matter || style.marker {
        color = palette.marker;
    }
    if style.delete_hint {
        color = gpui::rgb(0xe06c75).into();
    }
    // a task checkbox is drawn by the editor over its placeholder text
    if style.checkbox.is_some() {
        color = hsla(0.0, 0.0, 0.0, 0.0);
    }
    // Inline code (`code`) is painted as a rounded pill in `element.rs` instead of a flat run fill.
    let background_color = if style.tag {
        Some(palette.tag_background)
    } else if let Some(tones) = hl_tones
        && palette.highlight_style == HighlightStyle::Flat
    {
        Some(tones.mid_bg)
    } else {
        None
    };
    let underline = if style.link {
        Some(UnderlineStyle {
            color: Some(hsla(color.h, color.s, color.l, color.a * 0.38)),
            thickness: px(1.0),
            wavy: false,
        })
    } else if let Some(tones) = hl_tones
        && palette.highlight_style == HighlightStyle::Wavy
    {
        Some(UnderlineStyle {
            color: Some(hsla(tones.strong.h, tones.strong.s, tones.strong.l, 0.85)),
            thickness: px(1.5),
            wavy: true,
        })
    } else {
        None
    };
    TextRun {
        len,
        font,
        color,
        background_color,
        underline,
        strikethrough: style.strike.then_some(StrikethroughStyle {
            color: Some(color),
            thickness: px(1.0),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::font;

    fn palette() -> Palette {
        Palette {
            link: hsla(0.6, 1.0, 0.5, 1.0),
            code_background: hsla(0.0, 0.0, 0.9, 1.0),
            marker: hsla(0.0, 0.0, 0.5, 1.0),
            ..Palette::default()
        }
    }

    fn run(style: RunStyle) -> TextRun {
        run_for(
            style,
            4,
            &font("Body"),
            &font("Mono"),
            hsla(0.0, 0.0, 0.0, 1.0),
            &palette(),
        )
    }

    #[test]
    fn palette_bits_change_with_every_color() {
        let base = Palette::default();
        let other = hsla(0.123, 0.456, 0.789, 0.5);
        let variants: [fn(&mut Palette, Hsla); 28] = [
            |p, c| p.link = c,
            |p, c| p.code_background = c,
            |p, c| p.marker = c,
            |p, c| p.caret = c,
            |p, c| p.selection = c,
            |p, c| p.search_match = c,
            |p, c| p.search_active_match = c,
            |p, c| p.quote_bar = c,
            |p, c| p.code_block_background = c,
            |p, c| p.rule = c,
            |p, c| p.table_border = c,
            |p, c| p.table_header_background = c,
            |p, c| p.image_border = c,
            |p, c| p.image_placeholder = c,
            |p, c| p.checkbox = c,
            |p, c| p.checkbox_check = c,
            |p, c| p.code_block_border = c,
            |p, c| p.tag = c,
            |p, c| p.tag_background = c,
            |p, c| p.syntax_keyword = c,
            |p, c| p.syntax_string = c,
            |p, c| p.syntax_comment = c,
            |p, c| p.syntax_number = c,
            |p, c| p.syntax_constant = c,
            |p, c| p.syntax_function = c,
            |p, c| p.syntax_type = c,
            |p, c| p.syntax_operator = c,
            |p, c| p.syntax_punctuation = c,
        ];
        for (i, set) in variants.iter().enumerate() {
            let mut p = base;
            set(&mut p, other);
            assert_ne!(
                p.bits(),
                base.bits(),
                "color {i} is not part of the cache key"
            );
        }
    }

    #[test]
    fn metrics_scale_with_the_font_size() {
        let (a, b) = (BlockMetrics::new(px(10.0)), BlockMetrics::new(px(20.0)));
        assert_eq!(b.indent_per_level, a.indent_per_level * 2.0);
        assert_eq!(b.gutter_width, a.gutter_width * 2.0);
        assert_eq!(b.code_padding_x, a.code_padding_x * 2.0);
        assert_eq!(b.code_padding_y, a.code_padding_y * 2.0);
        assert_eq!(b.code_margin, a.code_margin * 2.0);
        assert_eq!(b.code_label_band, a.code_label_band * 2.0);
        assert_eq!(b.image_padding, a.image_padding * 2.0);
        assert_eq!(b.table_cell_padding, a.table_cell_padding * 2.0);
        assert_eq!(b.image_max_height, a.image_max_height * 2.0);
        // lines and bars keep their thickness
        assert_eq!(a.rule_thickness, b.rule_thickness);
        assert_eq!(a.quote_bar_width, b.quote_bar_width);
        assert!(a.indent_per_level > px(0.0) && a.gutter_width > px(0.0));
    }

    #[test]
    fn heading_scales() {
        assert_eq!(heading_scale(1), 1.75);
        assert_eq!(heading_scale(2), 1.45);
        assert_eq!(heading_scale(3), 1.25);
        assert_eq!(heading_scale(4), 1.1);
        assert_eq!(heading_scale(5), 1.0);
        assert_eq!(heading_scale(6), 1.0);
        assert_eq!(heading_scale(0), 1.0);
        assert_eq!(heading_scale(7), 1.0);
    }

    #[test]
    fn bold_sets_weight() {
        let plain = run(RunStyle::default());
        assert_ne!(plain.font.weight, FontWeight::BOLD);
        let bold = run(RunStyle {
            bold: true,
            ..RunStyle::default()
        });
        assert_eq!(bold.font.weight, FontWeight::BOLD);
    }

    #[test]
    fn heading_is_bold() {
        let h = run(RunStyle {
            heading: 2,
            ..RunStyle::default()
        });
        assert_eq!(h.font.weight, FontWeight::BOLD);
    }

    #[test]
    fn italic_and_strike() {
        let r = run(RunStyle {
            italic: true,
            strike: true,
            ..RunStyle::default()
        });
        assert_eq!(r.font.style, FontStyle::Italic);
        assert!(r.strikethrough.is_some());
        assert!(run(RunStyle::default()).strikethrough.is_none());
    }

    #[test]
    fn link_has_color_and_underline() {
        let r = run(RunStyle {
            link: true,
            ..RunStyle::default()
        });
        assert_eq!(r.color, palette().link);
        assert!(r.underline.is_some());
    }

    #[test]
    fn a_tag_has_its_own_color_and_a_faint_background_but_no_underline() {
        let r = run(RunStyle {
            tag: true,
            ..RunStyle::default()
        });
        assert_eq!(r.color, palette().tag);
        assert_eq!(r.background_color, Some(palette().tag_background));
        assert!(r.underline.is_none());
        // a link keeps its own color
        let link = run(RunStyle {
            link: true,
            ..RunStyle::default()
        });
        assert_eq!(link.color, palette().link);
        assert_eq!(link.background_color, None);
    }

    #[test]
    fn code_uses_mono_and_element_pill() {
        let r = run(RunStyle {
            code: true,
            ..RunStyle::default()
        });
        assert_eq!(r.font.family, font("Mono").family);
        assert_eq!(r.background_color, None);
        let block = run(RunStyle {
            block_code: true,
            ..RunStyle::default()
        });
        assert_eq!(block.font.family, font("Mono").family);
        assert_eq!(block.background_color, None);
    }

    #[test]
    fn syntax_tokens_take_their_palette_color() {
        let p = Palette::default();
        let colored = |token| {
            run(RunStyle {
                block_code: true,
                token: Some(token),
                ..RunStyle::default()
            })
            .color
        };
        // `run` uses a test palette that keeps the default syntax colors
        assert_eq!(colored(Token::Keyword), p.syntax_keyword);
        assert_eq!(colored(Token::String), p.syntax_string);
        assert_eq!(colored(Token::Comment), p.syntax_comment);
        assert_eq!(colored(Token::Number), p.syntax_number);
        assert_eq!(colored(Token::Constant), p.syntax_constant);
        assert_eq!(colored(Token::Function), p.syntax_function);
        assert_eq!(colored(Token::Type), p.syntax_type);
        assert_eq!(colored(Token::Operator), p.syntax_operator);
        assert_eq!(colored(Token::Punctuation), p.syntax_punctuation);
    }

    #[test]
    fn comments_are_slanted_and_the_code_themes_differ() {
        let comment = run(RunStyle {
            block_code: true,
            token: Some(Token::Comment),
            ..RunStyle::default()
        });
        assert_eq!(comment.font.style, FontStyle::Italic);
        let keyword = run(RunStyle {
            block_code: true,
            token: Some(Token::Keyword),
            ..RunStyle::default()
        });
        assert_eq!(keyword.font.style, FontStyle::Normal);
        let (light, dark) = (
            Palette::default().with_syntax(false),
            Palette::default().with_syntax(true),
        );
        assert_ne!(light.syntax_keyword, dark.syntax_keyword);
        // only the syntax colors change
        assert_eq!(light.link, dark.link);
        assert_eq!(light.code_block_background, dark.code_block_background);
        // dark code is lighter than light code
        assert!(dark.syntax_string.l > light.syntax_string.l);
    }

    #[test]
    fn marker_is_dimmed() {
        let r = run(RunStyle {
            marker: true,
            code: true,
            ..RunStyle::default()
        });
        assert_eq!(r.color, palette().marker);
        assert_eq!(r.background_color, None);
    }

    #[test]
    fn marker_is_not_slanted() {
        let r = run(RunStyle {
            marker: true,
            italic: true,
            ..RunStyle::default()
        });
        assert_eq!(r.font.style, FontStyle::Normal);
        // the text inside the same element stays italic
        let text = run(RunStyle {
            italic: true,
            ..RunStyle::default()
        });
        assert_eq!(text.font.style, FontStyle::Italic);
    }

    #[test]
    fn run_length_is_kept() {
        assert_eq!(run(RunStyle::default()).len, 4);
    }

    #[test]
    fn highlight_enums_roundtrip_and_affect_runs_and_cache_bits() {
        for &s in HighlightStyle::ALL {
            assert_eq!(HighlightStyle::from_id(s.id()), Some(s));
        }
        assert_eq!(HighlightStyle::from_id("unknown"), None);
        for &c in HighlightColor::ALL {
            assert_eq!(HighlightColor::from_id(c.id()), Some(c));
        }
        assert_eq!(HighlightColor::from_id("unknown"), None);

        let base = Palette::default();
        let mut flat = base;
        flat.highlight_style = HighlightStyle::Flat;
        let mut wavy = base;
        wavy.highlight_style = HighlightStyle::Wavy;
        let mut badge = base;
        badge.highlight_style = HighlightStyle::Badge;
        assert_ne!(base.bits(), flat.bits());
        assert_ne!(flat.bits(), wavy.bits());

        let hl = RunStyle {
            highlight: true,
            ..RunStyle::default()
        };
        let r_flat = run_for(
            hl,
            4,
            &font("A"),
            &font("B"),
            hsla(0.0, 0.0, 0.0, 1.0),
            &flat,
        );
        assert!(r_flat.background_color.is_some());
        let r_wavy = run_for(
            hl,
            4,
            &font("A"),
            &font("B"),
            hsla(0.0, 0.0, 0.0, 1.0),
            &wavy,
        );
        assert!(r_wavy.underline.is_some_and(|u| u.wavy));
        let r_badge = run_for(
            hl,
            4,
            &font("A"),
            &font("B"),
            hsla(0.0, 0.0, 0.0, 1.0),
            &badge,
        );
        assert_eq!(r_badge.color, badge.highlight_color.tones(false).badge_fg);
    }
}
