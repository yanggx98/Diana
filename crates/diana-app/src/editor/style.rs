//! How a display run looks: fonts, colors and decorations for live rendering.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use diana_core::display::RunStyle;
use diana_core::highlight::Token;
use diana_core::tags;
use gpui::{
    Font, FontStyle, FontWeight, Hsla, Pixels, StrikethroughStyle, TextRun, UnderlineStyle, hsla,
    px, transparent_black,
};

/// The colors the editor draws with besides the text color (which it takes from the text style
/// it is placed in). The code that hosts the editor builds this from whatever theme or UI
/// library it uses; the editor itself knows nothing about them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub link: Hsla,
    /// Optional tint for inline code text (falls back to body text when `None`).
    pub code_foreground: Option<Hsla>,
    pub code_background: Hsla,
    /// Revealed markers and frontmatter.
    pub marker: Hsla,
    /// List bullets and numbers in the gutter.
    pub list_marker: Hsla,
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
    /// Optional subtle background behind quoted lines (use transparent for none).
    pub quote_background: Hsla,
    /// The background behind a code block (include its transparency).
    pub code_block_background: Hsla,
    /// The language label shown in a code block's top-left corner.
    pub code_label: Hsla,
    /// An inline `#tag`: its text and the faint background behind it (include the transparency).
    pub tag: Hsla,
    pub tag_background: Hsla,
    /// Optional multi-hue tag palette; when `Some`, each `#tag` picks a pair by name hash.
    pub tag_palette: Option<[(Hsla, Hsla); 6]>,
    /// Optional accent colors for H1 and H2 headings.
    pub heading_1: Option<Hsla>,
    pub heading_2: Option<Hsla>,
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

impl Default for Palette {
    fn default() -> Self {
        Self {
            dark: false,
            link: hsla(0.6, 0.8, 0.45, 1.0),
            code_foreground: None,
            code_background: hsla(0.0, 0.0, 0.5, 0.15),
            marker: hsla(0.0, 0.0, 0.5, 1.0),
            list_marker: hsla(0.0, 0.0, 0.5, 1.0),
            caret: hsla(0.6, 0.8, 0.45, 1.0),
            selection: hsla(0.6, 0.8, 0.45, 0.3),
            search_match: hsla(0.13, 0.85, 0.55, 0.25),
            search_active_match: hsla(0.08, 0.9, 0.55, 0.45),
            quote_bar: hsla(0.0, 0.0, 0.6, 1.0),
            quote_background: transparent_black(),
            code_block_background: hsla(0.0, 0.0, 0.5, 0.12),
            code_label: hsla(0.0, 0.0, 0.5, 1.0),
            drag_background: hsla(0.0, 0.0, 1.0, 0.94),
            drag_shadow: hsla(0.0, 0.0, 0.0, 0.22),
            handle: hsla(0.0, 0.0, 0.5, 1.0),
            handle_hover: hsla(0.0, 0.0, 0.15, 1.0),
            code_block_border: hsla(0.0, 0.0, 0.5, 0.3),
            tag: hsla(0.58, 0.7, 0.42, 1.0),
            tag_background: hsla(0.58, 0.7, 0.5, 0.12),
            tag_palette: None,
            heading_1: None,
            heading_2: None,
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

    /// A digest of every color in the palette, for layout cache keys.
    pub fn bits(&self) -> u64 {
        fn feed(h: &mut DefaultHasher, c: Hsla) {
            c.h.to_bits().hash(h);
            c.s.to_bits().hash(h);
            c.l.to_bits().hash(h);
            c.a.to_bits().hash(h);
        }
        fn feed_opt(h: &mut DefaultHasher, c: Option<Hsla>) {
            c.is_some().hash(h);
            if let Some(c) = c {
                feed(h, c);
            }
        }
        let mut h = DefaultHasher::new();
        self.dark.hash(&mut h);
        for c in [
            self.link,
            self.code_background,
            self.marker,
            self.list_marker,
            self.caret,
            self.selection,
            self.search_match,
            self.search_active_match,
            self.quote_bar,
            self.quote_background,
            self.code_block_background,
            self.code_block_border,
            self.code_label,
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
        ] {
            feed(&mut h, c);
        }
        feed_opt(&mut h, self.code_foreground);
        feed_opt(&mut h, self.heading_1);
        feed_opt(&mut h, self.heading_2);
        self.tag_palette.is_some().hash(&mut h);
        if let Some(tp) = self.tag_palette {
            for (fg, bg) in tp {
                feed(&mut h, fg);
                feed(&mut h, bg);
            }
        }
        h.finish()
    }
}

/// Sizes of the block elements, derived from the body font size so they follow it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockMetrics {
    /// How far each list nesting level moves the text right.
    pub indent_per_level: Pixels,
    /// Room for the bullet or number left of a list item's text.
    pub gutter_width: Pixels,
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
}

/// The size of a code block's text, and its line height, relative to the body text.
pub const CODE_SCALE: f32 = 0.9;

impl BlockMetrics {
    pub const HANDLE_WIDTH: f32 = 20.0;
    pub const TABLE_HANDLE_BAND: f32 = 16.0;
    pub fn new(font_size: Pixels) -> Self {
        Self {
            indent_per_level: font_size * 1.6,
            // wide enough for a two-digit number ("10.") right-aligned against the text
            gutter_width: font_size * 2.0,
            quote_indent: font_size * 1.0,
            quote_bar_width: px(3.0),
            code_padding_x: font_size * 1.0,
            code_padding_y: font_size * 0.75,
            code_margin: font_size * 0.4,
            code_label_band: font_size * 0.85,
            code_radius: px(8.0),
            image_padding: font_size * 0.25,
            rule_thickness: px(1.0),
            table_cell_padding: font_size * 0.6,
            image_max_height: font_size * 28.0,
        }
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

/// The text run for `len` bytes drawn in `style`. `base` and `mono` are the body and the
/// fixed-width font; `color` is the body text color. `text` is the run's slice (used for
/// deterministic multi-hue tag coloring when `palette.tag_palette` is set).
pub fn run_for(
    style: RunStyle,
    len: usize,
    text: &str,
    base: &Font,
    mono: &Font,
    color: Hsla,
    palette: &Palette,
) -> TextRun {
    let fixed = style.code || style.block_code || style.front_matter;
    let mut font = if fixed { mono.clone() } else { base.clone() };
    if style.bold || style.heading > 0 {
        font.weight = FontWeight::BOLD;
    }
    // revealed markers stay upright so they do not lean with the text they surround
    if (style.italic && !style.marker) || style.token == Some(Token::Comment) {
        font.style = FontStyle::Italic;
    }
    let mut color = color;
    if style.heading == 1
        && let Some(h1) = palette.heading_1
    {
        color = h1;
    } else if style.heading == 2
        && let Some(h2) = palette.heading_2
    {
        color = h2;
    }
    if style.code
        && !style.marker
        && let Some(cf) = palette.code_foreground
    {
        color = cf;
    }
    if style.link {
        color = palette.link;
    }
    let mut tag_bg = None;
    if style.tag {
        if let Some(tp) = palette.tag_palette {
            let (fg, bg) = tp[tags::color_index(text, tp.len())];
            color = fg;
            tag_bg = Some(bg);
        } else {
            color = palette.tag;
            tag_bg = Some(palette.tag_background);
        }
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
    if style.front_matter || style.marker {
        color = palette.marker;
    }
    // a task checkbox is drawn by the editor over its placeholder text
    if style.checkbox.is_some() {
        color = hsla(0.0, 0.0, 0.0, 0.0);
    }
    TextRun {
        len,
        font,
        color,
        background_color: if style.code && !style.marker {
            Some(palette.code_background)
        } else {
            tag_bg
        },
        underline: style.link.then_some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.0),
            wavy: false,
        }),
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
            "#tag",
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
        let variants: [fn(&mut Palette, Hsla); 35] = [
            |p, c| p.link = c,
            |p, c| p.code_foreground = Some(c),
            |p, c| p.code_background = c,
            |p, c| p.marker = c,
            |p, c| p.list_marker = c,
            |p, c| p.caret = c,
            |p, c| p.selection = c,
            |p, c| p.search_match = c,
            |p, c| p.search_active_match = c,
            |p, c| p.quote_bar = c,
            |p, c| p.quote_background = c,
            |p, c| p.code_block_background = c,
            |p, c| p.code_label = c,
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
            |p, c| p.tag_palette = Some([(c, c); 6]),
            |p, c| p.heading_1 = Some(c),
            |p, c| p.heading_2 = Some(c),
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
    fn code_uses_mono_and_background() {
        let r = run(RunStyle {
            code: true,
            ..RunStyle::default()
        });
        assert_eq!(r.font.family, font("Mono").family);
        assert_eq!(r.background_color, Some(palette().code_background));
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
}
