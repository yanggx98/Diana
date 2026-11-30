//! App-wide appearance: light/dark mode, plain vs. colorful style, theme presets, accent colors,
//! and semantic colors shared across the workspace, Git panel, and editor palette.

use diana_core::{git::FileStatusKind, tags};
use gpui::{App, Global, Hsla, hsla, rgb};
use gpui_kit::component::{Theme, theme::ThemeMode};

use crate::config::{self, Config};

/// Light or dark window appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceMode {
    #[default]
    Light,
    Dark,
}

impl AppearanceMode {
    pub fn id(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    pub fn to_theme_mode(self) -> ThemeMode {
        match self {
            Self::Light => ThemeMode::Light,
            Self::Dark => ThemeMode::Dark,
        }
    }
}

/// Top-level color mode: monochrome (`Plain`) or rich (`Colorful`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorStyle {
    /// The classic monochrome zinc look.
    Plain,
    /// Tinted surfaces, accent colors, multi-hue tags, and semantic status colors.
    #[default]
    Colorful,
}

impl ColorStyle {
    pub fn id(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Colorful => "colorful",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "plain" => Some(Self::Plain),
            "colorful" => Some(Self::Colorful),
            _ => None,
        }
    }

    pub fn is_colorful(self) -> bool {
        matches!(self, Self::Colorful)
    }
}

/// Curated surface palettes, each tuned for both light and dark modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorTheme {
    #[default]
    Default,
    Paper,
    Ocean,
    Rose,
    Forest,
    Lavender,
}

impl ColorTheme {
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Paper,
        Self::Ocean,
        Self::Rose,
        Self::Forest,
        Self::Lavender,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Paper => "paper",
            Self::Ocean => "ocean",
            Self::Rose => "rose",
            Self::Forest => "forest",
            Self::Lavender => "lavender",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "default" => Some(Self::Default),
            "paper" => Some(Self::Paper),
            "ocean" => Some(Self::Ocean),
            "rose" => Some(Self::Rose),
            "forest" => Some(Self::Forest),
            "lavender" => Some(Self::Lavender),
            _ => None,
        }
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Default => "theme_default",
            Self::Paper => "theme_paper",
            Self::Ocean => "theme_ocean",
            Self::Rose => "theme_rose",
            Self::Forest => "theme_forest",
            Self::Lavender => "theme_lavender",
        }
    }

    pub fn default_accent(self) -> AccentColor {
        match self {
            Self::Default => AccentColor::Blue,
            Self::Paper => AccentColor::Amber,
            Self::Ocean => AccentColor::Teal,
            Self::Rose => AccentColor::Rose,
            Self::Forest => AccentColor::Emerald,
            Self::Lavender => AccentColor::Violet,
        }
    }

    /// Three representative swatch colors (background, sidebar, accent) for the theme picker.
    pub fn preview_swatches(self, dark: bool) -> [Hsla; 3] {
        let s = surface(self, dark);
        [s.bg, s.sidebar, self.default_accent().color(dark)]
    }
}

/// Accent colors driving primary controls, links, selection, carets, and highlights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccentColor {
    #[default]
    Blue,
    Indigo,
    Violet,
    Rose,
    Amber,
    Emerald,
    Teal,
}

impl AccentColor {
    pub const ALL: [Self; 7] = [
        Self::Blue,
        Self::Indigo,
        Self::Violet,
        Self::Rose,
        Self::Amber,
        Self::Emerald,
        Self::Teal,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Indigo => "indigo",
            Self::Violet => "violet",
            Self::Rose => "rose",
            Self::Amber => "amber",
            Self::Emerald => "emerald",
            Self::Teal => "teal",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "blue" => Some(Self::Blue),
            "indigo" => Some(Self::Indigo),
            "violet" => Some(Self::Violet),
            "rose" => Some(Self::Rose),
            "amber" => Some(Self::Amber),
            "emerald" => Some(Self::Emerald),
            "teal" => Some(Self::Teal),
            _ => None,
        }
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::Blue => "accent_blue",
            Self::Indigo => "accent_indigo",
            Self::Violet => "accent_violet",
            Self::Rose => "accent_rose",
            Self::Amber => "accent_amber",
            Self::Emerald => "accent_emerald",
            Self::Teal => "accent_teal",
        }
    }

    pub fn color(self, dark: bool) -> Hsla {
        let hex = match (self, dark) {
            (Self::Blue, false) => 0x2563eb,
            (Self::Blue, true) => 0x60a5fa,
            (Self::Indigo, false) => 0x4f46e5,
            (Self::Indigo, true) => 0x818cf8,
            (Self::Violet, false) => 0x7c3aed,
            (Self::Violet, true) => 0xa78bfa,
            (Self::Rose, false) => 0xe11d48,
            (Self::Rose, true) => 0xfb7185,
            (Self::Amber, false) => 0xd97706,
            (Self::Amber, true) => 0xfbbf24,
            (Self::Emerald, false) => 0x059669,
            (Self::Emerald, true) => 0x34d399,
            (Self::Teal, false) => 0x0d9488,
            (Self::Teal, true) => 0x2dd4bf,
        };
        hex_hsla(hex)
    }

    pub fn hover(self, dark: bool) -> Hsla {
        let hex = match (self, dark) {
            (Self::Blue, false) => 0x1d4ed8,
            (Self::Blue, true) => 0x93c5fd,
            (Self::Indigo, false) => 0x4338ca,
            (Self::Indigo, true) => 0xa5b4fc,
            (Self::Violet, false) => 0x6d28d9,
            (Self::Violet, true) => 0xc4b5fd,
            (Self::Rose, false) => 0xbe123c,
            (Self::Rose, true) => 0xfda4af,
            (Self::Amber, false) => 0xb45309,
            (Self::Amber, true) => 0xfcd34d,
            (Self::Emerald, false) => 0x047857,
            (Self::Emerald, true) => 0x6ee7b7,
            (Self::Teal, false) => 0x0f766e,
            (Self::Teal, true) => 0x5eead4,
        };
        hex_hsla(hex)
    }

    pub fn foreground(self, dark: bool) -> Hsla {
        if dark {
            hex_hsla(0x111318)
        } else {
            hex_hsla(0xffffff)
        }
    }

    pub fn soft(self, dark: bool) -> Hsla {
        self.color(dark).opacity(if dark { 0.16 } else { 0.12 })
    }
}

/// Persisted and live appearance state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub mode: AppearanceMode,
    pub style: ColorStyle,
    pub theme: ColorTheme,
    pub accent: AccentColor,
    pub colorful_tags: bool,
    pub colorful_headings: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: AppearanceMode::Light,
            style: ColorStyle::Colorful,
            theme: ColorTheme::Default,
            accent: AccentColor::Blue,
            colorful_tags: true,
            colorful_headings: true,
        }
    }
}

impl Appearance {
    pub fn from_config(config: &Config) -> Self {
        let theme = config
            .color_theme
            .as_deref()
            .and_then(ColorTheme::from_id)
            .unwrap_or_default();
        let accent = config
            .accent_color
            .as_deref()
            .and_then(AccentColor::from_id)
            .unwrap_or_else(|| theme.default_accent());
        Self {
            mode: config
                .theme_mode
                .as_deref()
                .and_then(AppearanceMode::from_id)
                .unwrap_or_default(),
            style: config
                .color_style
                .as_deref()
                .and_then(ColorStyle::from_id)
                .unwrap_or_default(),
            theme,
            accent,
            colorful_tags: config.colorful_tags.unwrap_or(true),
            colorful_headings: config.colorful_headings.unwrap_or(true),
        }
    }

    pub fn write_to_config(self, config: &mut Config) {
        config.theme_mode = Some(self.mode.id().to_owned());
        config.color_style = Some(self.style.id().to_owned());
        config.color_theme = Some(self.theme.id().to_owned());
        config.accent_color = Some(self.accent.id().to_owned());
        config.colorful_tags = Some(self.colorful_tags);
        config.colorful_headings = Some(self.colorful_headings);
    }

    pub fn is_colorful(self) -> bool {
        self.style.is_colorful()
    }
}

impl Global for Appearance {}

struct Surface {
    bg: Hsla,
    sidebar: Hsla,
    titlebar: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
    muted: Hsla,
    border: Hsla,
    table_head: Hsla,
    inline_code_fg: Hsla,
    inline_code_bg: Hsla,
}

fn hex_hsla(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

fn surface(theme: ColorTheme, dark: bool) -> Surface {
    match (theme, dark) {
        (ColorTheme::Default, false) => Surface {
            bg: hex_hsla(0xffffff),
            sidebar: hex_hsla(0xf7f8fa),
            titlebar: hex_hsla(0xf3f4f6),
            fg: hex_hsla(0x262930),
            muted_fg: hex_hsla(0x64748b),
            muted: hex_hsla(0xf1f3f6),
            border: hex_hsla(0xe2e6ec),
            table_head: hex_hsla(0xf4f6f9),
            inline_code_fg: hex_hsla(0xbe123c),
            inline_code_bg: hex_hsla(0xbe123c).opacity(0.08),
        },
        (ColorTheme::Default, true) => Surface {
            bg: hex_hsla(0x16181d),
            sidebar: hex_hsla(0x121419),
            titlebar: hex_hsla(0x101216),
            fg: hex_hsla(0xdce1ea),
            muted_fg: hex_hsla(0x8b95a7),
            muted: hex_hsla(0x1e222a),
            border: hex_hsla(0x2a303c),
            table_head: hex_hsla(0x1d2129),
            inline_code_fg: hex_hsla(0xfda4af),
            inline_code_bg: hex_hsla(0xfb7185).opacity(0.14),
        },
        (ColorTheme::Paper, false) => Surface {
            bg: hex_hsla(0xfbf7f0),
            sidebar: hex_hsla(0xf3ece0),
            titlebar: hex_hsla(0xefe6d7),
            fg: hex_hsla(0x332920),
            muted_fg: hex_hsla(0x7c6d5c),
            muted: hex_hsla(0xefe7da),
            border: hex_hsla(0xe2d6c3),
            table_head: hex_hsla(0xf1e8d9),
            inline_code_fg: hex_hsla(0xb45309),
            inline_code_bg: hex_hsla(0xb45309).opacity(0.10),
        },
        (ColorTheme::Paper, true) => Surface {
            bg: hex_hsla(0x1e1a16),
            sidebar: hex_hsla(0x181512),
            titlebar: hex_hsla(0x15120f),
            fg: hex_hsla(0xe5ddd2),
            muted_fg: hex_hsla(0xa39584),
            muted: hex_hsla(0x28231d),
            border: hex_hsla(0x383028),
            table_head: hex_hsla(0x26211c),
            inline_code_fg: hex_hsla(0xfcd34d),
            inline_code_bg: hex_hsla(0xfbbf24).opacity(0.14),
        },
        (ColorTheme::Ocean, false) => Surface {
            bg: hex_hsla(0xf7fafd),
            sidebar: hex_hsla(0xedf3f9),
            titlebar: hex_hsla(0xe5eef6),
            fg: hex_hsla(0x1e2c3a),
            muted_fg: hex_hsla(0x5c7288),
            muted: hex_hsla(0xe8f0f7),
            border: hex_hsla(0xd2e0ed),
            table_head: hex_hsla(0xe9f2f9),
            inline_code_fg: hex_hsla(0x0f766e),
            inline_code_bg: hex_hsla(0x0d9488).opacity(0.10),
        },
        (ColorTheme::Ocean, true) => Surface {
            bg: hex_hsla(0x141c24),
            sidebar: hex_hsla(0x10171f),
            titlebar: hex_hsla(0x0d131a),
            fg: hex_hsla(0xd8e6f2),
            muted_fg: hex_hsla(0x7f99b2),
            muted: hex_hsla(0x1b2632),
            border: hex_hsla(0x263647),
            table_head: hex_hsla(0x1a2530),
            inline_code_fg: hex_hsla(0x5eead4),
            inline_code_bg: hex_hsla(0x2dd4bf).opacity(0.14),
        },
        (ColorTheme::Rose, false) => Surface {
            bg: hex_hsla(0xfef9fa),
            sidebar: hex_hsla(0xf9eff2),
            titlebar: hex_hsla(0xf5e7eb),
            fg: hex_hsla(0x332229),
            muted_fg: hex_hsla(0x826470),
            muted: hex_hsla(0xf5eaee),
            border: hex_hsla(0xead6dd),
            table_head: hex_hsla(0xf6ebf0),
            inline_code_fg: hex_hsla(0xbe123c),
            inline_code_bg: hex_hsla(0xe11d48).opacity(0.09),
        },
        (ColorTheme::Rose, true) => Surface {
            bg: hex_hsla(0x1d1519),
            sidebar: hex_hsla(0x171014),
            titlebar: hex_hsla(0x140e11),
            fg: hex_hsla(0xeedce2),
            muted_fg: hex_hsla(0xa88995),
            muted: hex_hsla(0x281d22),
            border: hex_hsla(0x3a2a31),
            table_head: hex_hsla(0x261b20),
            inline_code_fg: hex_hsla(0xfda4af),
            inline_code_bg: hex_hsla(0xfb7185).opacity(0.14),
        },
        (ColorTheme::Forest, false) => Surface {
            bg: hex_hsla(0xf7fbf8),
            sidebar: hex_hsla(0xecf4ee),
            titlebar: hex_hsla(0xe4efe7),
            fg: hex_hsla(0x1f2e24),
            muted_fg: hex_hsla(0x5d7564),
            muted: hex_hsla(0xe9f2eb),
            border: hex_hsla(0xd3e3d7),
            table_head: hex_hsla(0xeaf3ec),
            inline_code_fg: hex_hsla(0x047857),
            inline_code_bg: hex_hsla(0x059669).opacity(0.10),
        },
        (ColorTheme::Forest, true) => Surface {
            bg: hex_hsla(0x141c17),
            sidebar: hex_hsla(0x101712),
            titlebar: hex_hsla(0x0d130f),
            fg: hex_hsla(0xd8e8dc),
            muted_fg: hex_hsla(0x829c8a),
            muted: hex_hsla(0x1c2720),
            border: hex_hsla(0x28382e),
            table_head: hex_hsla(0x1a251e),
            inline_code_fg: hex_hsla(0x6ee7b7),
            inline_code_bg: hex_hsla(0x34d399).opacity(0.14),
        },
        (ColorTheme::Lavender, false) => Surface {
            bg: hex_hsla(0xfaf9fd),
            sidebar: hex_hsla(0xf1eef9),
            titlebar: hex_hsla(0xebe6f6),
            fg: hex_hsla(0x262135),
            muted_fg: hex_hsla(0x6c6485),
            muted: hex_hsla(0xeeebf8),
            border: hex_hsla(0xddd6ee),
            table_head: hex_hsla(0xefeaf8),
            inline_code_fg: hex_hsla(0x6d28d9),
            inline_code_bg: hex_hsla(0x7c3aed).opacity(0.10),
        },
        (ColorTheme::Lavender, true) => Surface {
            bg: hex_hsla(0x181622),
            sidebar: hex_hsla(0x13111c),
            titlebar: hex_hsla(0x100e18),
            fg: hex_hsla(0xe1dcf2),
            muted_fg: hex_hsla(0x9088ab),
            muted: hex_hsla(0x211e30),
            border: hex_hsla(0x302c45),
            table_head: hex_hsla(0x201d2e),
            inline_code_fg: hex_hsla(0xc4b5fd),
            inline_code_bg: hex_hsla(0xa78bfa).opacity(0.15),
        },
    }
}

/// Loads saved appearance settings and applies them to the app theme.
pub fn init(cx: &mut App) {
    let appearance = Appearance::from_config(&Config::load());
    cx.set_global(appearance);
    apply(cx);
}

/// The active appearance settings.
pub fn current(cx: &App) -> Appearance {
    cx.try_global::<Appearance>().copied().unwrap_or_default()
}

/// Applies the current [`Appearance`] onto `gpui-component`'s [`Theme`].
pub fn apply(cx: &mut App) {
    let appearance = current(cx);
    Theme::change(appearance.mode.to_theme_mode(), None, cx);
    let dark = appearance.mode.is_dark();

    Theme::update(cx, |theme| {
        if !appearance.is_colorful() {
            // Classic plain monochrome look with softened foreground contrast.
            let fg = if dark {
                hsla(0.0, 0.0, 0.84, 1.0)
            } else {
                hsla(0.0, 0.0, 0.18, 1.0)
            };
            theme.colors.foreground = fg;
            theme.colors.popover_foreground = fg;
            theme.colors.sidebar_foreground = fg;
            return;
        }

        let s = surface(appearance.theme, dark);
        let accent = appearance.accent.color(dark);
        let accent_hover = appearance.accent.hover(dark);
        let accent_fg = appearance.accent.foreground(dark);
        let accent_soft = appearance.accent.soft(dark);

        theme.colors.background = s.bg;
        theme.colors.foreground = s.fg;
        theme.colors.popover = s.bg;
        theme.colors.popover_foreground = s.fg;
        theme.colors.sidebar = s.sidebar;
        theme.colors.sidebar_foreground = s.fg;
        theme.colors.sidebar_border = s.border;
        theme.colors.sidebar_accent = accent_soft;
        theme.colors.sidebar_accent_foreground = accent;
        theme.colors.sidebar_primary = accent;
        theme.colors.sidebar_primary_foreground = accent_fg;
        theme.colors.title_bar = s.titlebar;
        theme.colors.title_bar_border = s.border;
        theme.colors.status_bar = s.titlebar;
        theme.colors.status_bar_border = s.border;
        theme.colors.muted = s.muted;
        theme.colors.muted_foreground = s.muted_fg;
        theme.colors.secondary = s.muted;
        theme.colors.secondary_foreground = s.fg;
        theme.colors.border = s.border;
        theme.colors.input = s.border;
        theme.colors.list = s.bg;
        theme.colors.list_hover = s.muted;
        theme.colors.list_active = accent_soft;
        theme.colors.list_active_border = accent;
        theme.colors.table_head = s.table_head;
        theme.colors.table_row_border = s.border;

        theme.colors.primary = accent;
        theme.colors.primary_hover = accent_hover;
        theme.colors.primary_active = accent_hover;
        theme.colors.primary_foreground = accent_fg;
        theme.colors.button_primary = accent;
        theme.colors.button_primary_hover = accent_hover;
        theme.colors.button_primary_active = accent_hover;
        theme.colors.button_primary_foreground = accent_fg;
        theme.colors.link = accent;
        theme.colors.link_hover = accent_hover;
        theme.colors.link_active = accent_hover;
        theme.colors.caret = accent;
        theme.colors.ring = accent;
        theme.colors.selection = accent.opacity(if dark { 0.28 } else { 0.20 });
        theme.colors.progress_bar = accent;
        theme.colors.slider_bar = accent;
    });
    cx.refresh_windows();
}

fn update_and_save(cx: &mut App, edit: impl FnOnce(&mut Appearance)) {
    let mut appearance = current(cx);
    edit(&mut appearance);
    cx.set_global(appearance);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        appearance.write_to_config(&mut saved);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save appearance settings: {e}");
        }
    }
    apply(cx);
}

pub fn set_mode(mode: AppearanceMode, cx: &mut App) {
    update_and_save(cx, |a| a.mode = mode);
}

pub fn set_style(style: ColorStyle, cx: &mut App) {
    update_and_save(cx, |a| a.style = style);
}

pub fn set_theme(theme: ColorTheme, cx: &mut App) {
    update_and_save(cx, |a| {
        a.theme = theme;
        a.accent = theme.default_accent();
    });
}

pub fn set_accent(accent: AccentColor, cx: &mut App) {
    update_and_save(cx, |a| a.accent = accent);
}

pub fn set_colorful_tags(enabled: bool, cx: &mut App) {
    update_and_save(cx, |a| a.colorful_tags = enabled);
}

pub fn set_colorful_headings(enabled: bool, cx: &mut App) {
    update_and_save(cx, |a| a.colorful_headings = enabled);
}

/// Six harmonious `(foreground, background)` tag pairs tuned for light or dark backgrounds.
pub fn tag_palette(dark: bool) -> [(Hsla, Hsla); 6] {
    if dark {
        [
            (hex_hsla(0x93c5fd), hex_hsla(0x3b82f6).opacity(0.18)),
            (hex_hsla(0xc4b5fd), hex_hsla(0x8b5cf6).opacity(0.18)),
            (hex_hsla(0x6ee7b7), hex_hsla(0x10b981).opacity(0.18)),
            (hex_hsla(0xfcd34d), hex_hsla(0xf59e0b).opacity(0.18)),
            (hex_hsla(0xfda4af), hex_hsla(0xf43f5e).opacity(0.18)),
            (hex_hsla(0x67e8f9), hex_hsla(0x06b6d4).opacity(0.18)),
        ]
    } else {
        [
            (hex_hsla(0x2563eb), hex_hsla(0x2563eb).opacity(0.11)),
            (hex_hsla(0x7c3aed), hex_hsla(0x7c3aed).opacity(0.11)),
            (hex_hsla(0x059669), hex_hsla(0x059669).opacity(0.11)),
            (hex_hsla(0xd97706), hex_hsla(0xd97706).opacity(0.12)),
            (hex_hsla(0xe11d48), hex_hsla(0xe11d48).opacity(0.10)),
            (hex_hsla(0x0891b2), hex_hsla(0x0891b2).opacity(0.11)),
        ]
    }
}

/// The `(foreground, background)` colors for a tag in front matter or the sidebar.
pub fn tag_colors(
    tag: &str,
    appearance: Appearance,
    dark: bool,
    fallback_fg: Hsla,
    fallback_bg: Hsla,
) -> (Hsla, Hsla) {
    if appearance.is_colorful() && appearance.colorful_tags {
        let palette = tag_palette(dark);
        palette[tags::color_index(tag, palette.len())]
    } else if appearance.is_colorful() {
        (appearance.accent.color(dark), appearance.accent.soft(dark))
    } else {
        (fallback_fg, fallback_bg)
    }
}

/// Inline code `(foreground, background)` when colorful mode is active.
pub fn inline_code_colors(appearance: Appearance, dark: bool) -> Option<(Hsla, Hsla)> {
    if !appearance.is_colorful() {
        return None;
    }
    let s = surface(appearance.theme, dark);
    Some((s.inline_code_fg, s.inline_code_bg))
}

/// Table header background for the active appearance.
pub fn table_header_background(appearance: Appearance, dark: bool, fallback: Hsla) -> Hsla {
    if appearance.is_colorful() {
        surface(appearance.theme, dark).table_head
    } else {
        fallback
    }
}

/// Folder icon tint in the sidebar.
pub fn folder_icon_color(appearance: Appearance, dark: bool, muted: Hsla) -> Hsla {
    if !appearance.is_colorful() {
        return muted;
    }
    if dark {
        hex_hsla(0xfbbf24).opacity(0.88)
    } else {
        hex_hsla(0xd97706).opacity(0.88)
    }
}

/// Status bar saved-indicator color.
pub fn status_saved_color(appearance: Appearance, dark: bool, muted: Hsla) -> Hsla {
    if !appearance.is_colorful() {
        return muted;
    }
    if dark {
        hex_hsla(0x34d399)
    } else {
        hex_hsla(0x10b981)
    }
}

/// Semantic color for a Git file status badge (`A`, `M`, `D`, `U`, ...).
pub fn git_status_color(
    kind: FileStatusKind,
    appearance: Appearance,
    dark: bool,
    muted: Hsla,
    danger: Hsla,
) -> Hsla {
    if !appearance.is_colorful() {
        return match kind {
            FileStatusKind::Conflicted | FileStatusKind::Deleted => danger,
            _ => muted,
        };
    }
    match kind {
        FileStatusKind::Added | FileStatusKind::Untracked => {
            if dark {
                hex_hsla(0x34d399)
            } else {
                hex_hsla(0x059669)
            }
        }
        FileStatusKind::Modified | FileStatusKind::Renamed => {
            if dark {
                hex_hsla(0xfbbf24)
            } else {
                hex_hsla(0xd97706)
            }
        }
        FileStatusKind::Deleted => {
            if dark {
                hex_hsla(0xf87171)
            } else {
                hex_hsla(0xdc2626)
            }
        }
        FileStatusKind::Conflicted => {
            if dark {
                hex_hsla(0xc4b5fd)
            } else {
                hex_hsla(0x7c3aed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_round_trips_through_config() {
        let appearance = Appearance {
            mode: AppearanceMode::Dark,
            style: ColorStyle::Plain,
            theme: ColorTheme::Lavender,
            accent: AccentColor::Rose,
            colorful_tags: false,
            colorful_headings: true,
        };
        let mut config = Config::default();
        appearance.write_to_config(&mut config);
        assert_eq!(Appearance::from_config(&config), appearance);
    }

    #[test]
    fn default_config_uses_colorful_default_theme() {
        let a = Appearance::from_config(&Config::default());
        assert_eq!(a.mode, AppearanceMode::Light);
        assert_eq!(a.style, ColorStyle::Colorful);
        assert_eq!(a.theme, ColorTheme::Default);
        assert_eq!(a.accent, AccentColor::Blue);
        assert!(a.colorful_tags);
        assert!(a.colorful_headings);
    }

    #[test]
    fn nested_tags_share_their_root_color() {
        let a = Appearance::default();
        let fallback = hsla(0.0, 0.0, 0.5, 1.0);
        let c1 = tag_colors("work/q4", a, false, fallback, fallback);
        let c2 = tag_colors("#WORK/review", a, false, fallback, fallback);
        assert_eq!(c1, c2);
    }

    #[test]
    fn plain_mode_uses_fallback_tag_colors() {
        let a = Appearance {
            style: ColorStyle::Plain,
            ..Appearance::default()
        };
        let fg = hsla(0.58, 0.7, 0.42, 1.0);
        let bg = hsla(0.58, 0.7, 0.42, 0.12);
        assert_eq!(tag_colors("design", a, false, fg, bg), (fg, bg));
    }
}
