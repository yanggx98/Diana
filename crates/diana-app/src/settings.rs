//! The settings window: a window of its own, opened from the sidebar.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use crate::i18n::{self, Language, message, tr};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Font, FontFallbacks, Global,
    IntoElement, MouseButton, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions, div, img, prelude::*, px,
    relative, size, uniform_list,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, Theme, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    theme::ThemeMode,
    v_flex,
};

use crate::config::{self, Config};
use crate::editor::{
    AutoSpace, BlockAnim, BlockAnimStyle, CaretBlink, FOCUS_DIM_OPACITY_DEFAULT,
    FOCUS_DIM_OPACITY_STEP, FOCUS_SHADE_OPACITY_DEFAULT, FOCUS_SHADE_OPACITY_STEP, HighlightColor,
    HighlightPreview, HighlightStyle, ListStyle, OutlineScroll, OutlineScrollStyle, SmartDelete,
    SmoothCaret, TypewriterDim, TypewriterMode, Typography, clamp_focus_dim_opacity,
    clamp_focus_shade_opacity, default_mono_font_family,
};
use crate::emoji_packs::{self, DownloadState};
use crate::sound::{
    self, SoundProfile, TypingSoundSettings, VOLUME_DEFAULT, VOLUME_STEP, clamp_volume,
};
use crate::update::{self, UpdateState};

/// How far one mouse wheel step scrolls a note, relative to the usual (1.0).
#[derive(Clone, Copy)]
pub struct ScrollSpeed(pub f32);

impl Global for ScrollSpeed {}

const SCROLL_SPEED_MIN: f32 = 0.25;
const SCROLL_SPEED_MAX: f32 = 2.0;
const SCROLL_SPEED_STEP: f32 = 0.25;

/// The scroll speed in force.
pub fn scroll_speed(cx: &App) -> f32 {
    cx.try_global::<ScrollSpeed>().map_or(1.0, |s| s.0)
}

/// Editor line height multiplier relative to the font size (1.75 by default).
#[derive(Clone, Copy)]
pub struct LineHeight(pub f32);

impl Global for LineHeight {}

const LINE_HEIGHT_DEFAULT: f32 = 1.75;
const LINE_HEIGHT_MIN: f32 = 1.2;
const LINE_HEIGHT_MAX: f32 = 2.4;
const LINE_HEIGHT_STEP: f32 = 0.05;

/// The editor line height multiplier in force.
pub fn line_height(cx: &App) -> f32 {
    cx.try_global::<LineHeight>()
        .map_or(LINE_HEIGHT_DEFAULT, |h| h.0)
}

/// Editor typeface style preset for Live mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorFont {
    #[default]
    Sans,
    Serif,
    Mono,
    Custom,
}

impl EditorFont {
    pub const ALL: &'static [Self] = &[Self::Sans, Self::Serif, Self::Mono, Self::Custom];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Sans => "sans",
            Self::Serif => "serif",
            Self::Mono => "mono",
            Self::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|f| f.id() == id)
    }
}

const BUNDLED_WENKAI_LITE: &[u8] =
    include_bytes!("../../../assets/fonts/LXGWWenKaiLite-Regular.ttf");
const BUNDLED_JETBRAINS_MONO: &[u8] =
    include_bytes!("../../../assets/fonts/JetBrainsMono-Variable.ttf");

/// Registers Diana's bundled open-source fonts with GPUI's text system so they work offline on
/// every platform without system installation.
fn register_bundled_fonts(cx: &App) {
    if let Err(e) = cx.text_system().add_fonts(vec![
        Cow::Borrowed(BUNDLED_WENKAI_LITE),
        Cow::Borrowed(BUNDLED_JETBRAINS_MONO),
    ]) {
        eprintln!("cannot register bundled fonts: {e}");
    }
}

/// Candidate font families ordered by preference (bundled & CJK-capable fonts first so Chinese
/// text visibly changes along with Latin text).
impl EditorFont {
    const fn candidates(self) -> &'static [&'static str] {
        match self {
            Self::Sans | Self::Custom => &[],
            Self::Serif => &[
                "LXGW WenKai Lite",
                "Noto Serif SC",
                "Source Han Serif SC",
                "Songti SC",
                "LXGW WenKai",
                "STSong",
                "FangSong",
                "SimSun",
                "KaiTi",
                "Georgia",
                "serif",
            ],
            Self::Mono => &[
                "Sarasa Mono SC",
                "Sarasa Term SC",
                "Maple Mono NF CN",
                "Maple Mono SC NF",
                "Noto Sans Mono CJK SC",
                "LXGW WenKai Mono",
                "NSimSun",
                "FangSong",
                "JetBrains Mono",
                "Cascadia Mono",
                "Menlo",
                "Consolas",
                "monospace",
            ],
        }
    }

    /// Fallback font family when the platform font list is unavailable (e.g. headless tests).
    const fn fallback_family(self) -> Option<&'static str> {
        match self {
            Self::Sans | Self::Custom => None,
            Self::Serif => Some("LXGW WenKai Lite"),
            Self::Mono => Some(if cfg!(target_os = "windows") {
                "NSimSun"
            } else {
                default_mono_font_family()
            }),
        }
    }
}

/// User-selected primary and fallback font families for custom body mode and code/Source mode.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomFonts {
    pub body_primary: Option<SharedString>,
    pub body_fallback: Option<SharedString>,
    pub code_primary: Option<SharedString>,
    pub code_fallback: Option<SharedString>,
}

impl Global for CustomFonts {}

pub fn custom_fonts(cx: &App) -> CustomFonts {
    cx.try_global::<CustomFonts>().cloned().unwrap_or_default()
}

fn normalize_font_name(name: Option<String>) -> Option<SharedString> {
    name.map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(SharedString::from)
}

/// Cached concrete font families resolved from the host's installed fonts at start-up.
#[derive(Clone, Debug, Default)]
struct ResolvedFonts {
    serif: Option<SharedString>,
    mono: Option<SharedString>,
    installed: Vec<SharedString>,
}

impl Global for ResolvedFonts {}

impl ResolvedFonts {
    fn from_names(raw_names: Vec<String>) -> Self {
        let pick = |preset: EditorFont| -> Option<SharedString> {
            preset
                .candidates()
                .iter()
                .find_map(|candidate| {
                    raw_names
                        .iter()
                        .find(|name| name.eq_ignore_ascii_case(candidate))
                        .cloned()
                })
                .map(SharedString::from)
                .or_else(|| preset.fallback_family().map(SharedString::from))
        };
        let mut installed: Vec<String> = raw_names
            .iter()
            .map(|s| s.trim())
            // Skip platform-private hidden/vertical font entries (macOS `.SF*`, Windows `@SimSun`).
            .filter(|s| !s.is_empty() && !s.starts_with('.') && !s.starts_with('@'))
            .map(ToOwned::to_owned)
            .collect();
        installed.sort_by_key(|a| a.to_lowercase());
        installed.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        Self {
            serif: pick(EditorFont::Serif),
            mono: pick(EditorFont::Mono),
            installed: installed.into_iter().map(SharedString::from).collect(),
        }
    }

    fn detect(cx: &App) -> Self {
        Self::from_names(cx.text_system().all_font_names())
    }

    /// Resolves `name` to its canonical installed family name (case-insensitive).
    /// When the host font list is empty (headless test stub), accepts `name` as-is.
    fn resolve_name(&self, name: &str) -> Option<SharedString> {
        if self.installed.is_empty() {
            return Some(SharedString::from(name.to_owned()));
        }
        self.installed
            .iter()
            .find(|installed| installed.eq_ignore_ascii_case(name))
            .cloned()
    }
}

fn installed_fonts(cx: &App) -> Vec<SharedString> {
    cx.try_global::<ResolvedFonts>()
        .map(|r| r.installed.clone())
        .unwrap_or_default()
}

fn font_is_available(name: &str, cx: &App) -> bool {
    match cx.try_global::<ResolvedFonts>() {
        Some(resolved) => resolved.resolve_name(name).is_some(),
        None => true,
    }
}

fn build_font(primary: SharedString, fallback: Option<SharedString>) -> Font {
    let mut font = gpui::font(primary);
    if let Some(fb) = fallback
        && !fb.eq_ignore_ascii_case(font.family.as_ref())
    {
        font.fallbacks = Some(FontFallbacks::from_fonts(vec![fb.to_string()]));
    }
    font
}

fn resolve_configured(opt: &Option<SharedString>, cx: &App) -> Option<SharedString> {
    let name = opt.as_deref()?;
    match cx.try_global::<ResolvedFonts>() {
        Some(resolved) => resolved.resolve_name(name),
        None => Some(SharedString::from(name.to_owned())),
    }
}

/// Concrete font (with optional fallback) to apply to the Live editor.
pub fn editor_body_font(cx: &App) -> Option<Font> {
    let preset = editor_font(cx);
    match preset {
        EditorFont::Sans => None,
        EditorFont::Serif => cx
            .try_global::<ResolvedFonts>()
            .and_then(|r| r.serif.clone())
            .or_else(|| preset.fallback_family().map(SharedString::from))
            .map(gpui::font),
        EditorFont::Mono => cx
            .try_global::<ResolvedFonts>()
            .and_then(|r| r.mono.clone())
            .or_else(|| preset.fallback_family().map(SharedString::from))
            .map(gpui::font),
        EditorFont::Custom => {
            let custom = custom_fonts(cx);
            let primary = resolve_configured(&custom.body_primary, cx);
            let fallback = resolve_configured(&custom.body_fallback, cx);
            match (primary, fallback) {
                (Some(p), fb) => Some(build_font(p, fb)),
                (None, Some(fb)) => Some(gpui::font(fb)),
                (None, None) => None,
            }
        }
    }
}

/// Concrete fixed-width font (with optional fallback) for inline code, code blocks and Source mode.
pub fn editor_code_font(cx: &App) -> Font {
    let custom = custom_fonts(cx);
    let primary = resolve_configured(&custom.code_primary, cx)
        .unwrap_or_else(|| SharedString::from(default_mono_font_family()));
    let fallback = resolve_configured(&custom.code_fallback, cx);
    build_font(primary, fallback)
}

/// Maximum reading column width preset for the note pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorWidth {
    Narrow,
    #[default]
    Normal,
    Wide,
    Full,
}

impl EditorWidth {
    pub const ALL: &'static [Self] = &[Self::Narrow, Self::Normal, Self::Wide, Self::Full];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Narrow => "narrow",
            Self::Normal => "normal",
            Self::Wide => "wide",
            Self::Full => "full",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|w| w.id() == id)
    }

    /// Maximum column width in pixels, or `None` for full width.
    pub const fn max_width_px(self) -> Option<f32> {
        match self {
            Self::Narrow => Some(640.0),
            Self::Normal => Some(720.0),
            Self::Wide => Some(880.0),
            Self::Full => None,
        }
    }
}

const FONT_SIZE_DEFAULT: f32 = 16.0;
const FONT_SIZE_MIN: f32 = 13.0;
const FONT_SIZE_MAX: f32 = 22.0;
const FONT_SIZE_STEP: f32 = 1.0;

const PARAGRAPH_SPACING_MIN: f32 = 0.0;
const PARAGRAPH_SPACING_MAX: f32 = 24.0;
const PARAGRAPH_SPACING_STEP: f32 = 2.0;

const LIST_ITEM_SPACING_MIN: f32 = 0.0;
const LIST_ITEM_SPACING_MAX: f32 = 16.0;
const LIST_ITEM_SPACING_STEP: f32 = 1.0;

const BLOCK_MARGIN_MIN: f32 = 0.0;
const BLOCK_MARGIN_MAX: f32 = 28.0;
const BLOCK_MARGIN_STEP: f32 = 2.0;

const HEADING_SPACING_MIN: f32 = 0.75;
const HEADING_SPACING_MAX: f32 = 1.80;
const HEADING_SPACING_STEP: f32 = 0.15;

/// Global typography preferences shared by the workspace and editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorTypography {
    pub font: EditorFont,
    pub font_size: f32,
    pub width: EditorWidth,
    pub rhythm: Typography,
}

impl Default for EditorTypography {
    fn default() -> Self {
        Self {
            font: EditorFont::default(),
            font_size: FONT_SIZE_DEFAULT,
            width: EditorWidth::default(),
            rhythm: Typography::default(),
        }
    }
}

impl Global for EditorTypography {}

pub fn editor_typography(cx: &App) -> EditorTypography {
    cx.try_global::<EditorTypography>()
        .copied()
        .unwrap_or_default()
}

pub fn editor_font(cx: &App) -> EditorFont {
    editor_typography(cx).font
}

pub fn font_size(cx: &App) -> f32 {
    editor_typography(cx).font_size
}

pub fn editor_width(cx: &App) -> EditorWidth {
    editor_typography(cx).width
}

pub fn typography(cx: &App) -> Typography {
    editor_typography(cx).rhythm
}

/// Steps the editor body font size by `delta` (for keyboard zoom shortcuts).
pub fn step_font_size(delta: f32, cx: &mut App) {
    set_font_size(font_size(cx) + delta, cx);
}

/// Resets the editor body font size to the default (`16px`).
pub fn reset_font_size(cx: &mut App) {
    set_font_size(FONT_SIZE_DEFAULT, cx);
}

/// Visual style and color of `==highlight==` spans in Live mode.
#[derive(Clone, Copy, Default)]
pub struct HighlightAppearance {
    pub style: HighlightStyle,
    pub color: HighlightColor,
}

impl Global for HighlightAppearance {}

pub fn highlight_style(cx: &App) -> HighlightStyle {
    cx.try_global::<HighlightAppearance>()
        .map_or_else(HighlightStyle::default, |h| h.style)
}

pub fn highlight_color(cx: &App) -> HighlightColor {
    cx.try_global::<HighlightAppearance>()
        .map_or_else(HighlightColor::default, |h| h.color)
}

/// Global settings for ` ```card ` link cards.
#[derive(Clone, Copy)]
pub struct CardAppearance {
    pub style: diana_core::card::CardStyle,
    pub fetch_enabled: bool,
    pub cache_rev: u64,
}

impl Default for CardAppearance {
    fn default() -> Self {
        Self {
            style: diana_core::card::CardStyle::default(),
            fetch_enabled: true,
            cache_rev: 0,
        }
    }
}

impl Global for CardAppearance {}

pub fn card_style(cx: &App) -> diana_core::card::CardStyle {
    cx.try_global::<CardAppearance>()
        .map_or_else(diana_core::card::CardStyle::default, |c| c.style)
}

pub fn card_fetch_enabled(cx: &App) -> bool {
    cx.try_global::<CardAppearance>()
        .is_none_or(|c| c.fetch_enabled)
}

pub fn card_cache_rev(cx: &App) -> u64 {
    cx.try_global::<CardAppearance>().map_or(0, |c| c.cache_rev)
}

/// Loads the saved settings into their globals.
pub fn init(cx: &mut App) {
    let config = Config::load();
    let saved_speed = config.scroll_speed.unwrap_or(1.0);
    cx.set_global(ScrollSpeed(
        saved_speed.clamp(SCROLL_SPEED_MIN, SCROLL_SPEED_MAX),
    ));
    let saved_lh = config.line_height.unwrap_or(LINE_HEIGHT_DEFAULT);
    cx.set_global(LineHeight(
        ((saved_lh * 20.0).round() / 20.0).clamp(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX),
    ));
    let default_rhythm = Typography::default();
    let font = config
        .font_family
        .as_deref()
        .and_then(EditorFont::from_id)
        .unwrap_or_default();
    let font_size = config
        .font_size
        .unwrap_or(FONT_SIZE_DEFAULT)
        .round()
        .clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    let width = config
        .editor_width
        .as_deref()
        .and_then(EditorWidth::from_id)
        .unwrap_or_default();
    let paragraph_spacing = config
        .paragraph_spacing
        .unwrap_or(default_rhythm.paragraph_spacing)
        .round()
        .clamp(PARAGRAPH_SPACING_MIN, PARAGRAPH_SPACING_MAX);
    let list_item_spacing = config
        .list_item_spacing
        .unwrap_or(default_rhythm.list_item_spacing)
        .round()
        .clamp(LIST_ITEM_SPACING_MIN, LIST_ITEM_SPACING_MAX);
    let block_margin = config
        .block_margin
        .unwrap_or(default_rhythm.block_margin)
        .round()
        .clamp(BLOCK_MARGIN_MIN, BLOCK_MARGIN_MAX);
    let heading_spacing = ((config
        .heading_spacing
        .unwrap_or(default_rhythm.heading_spacing)
        * 20.0)
        .round()
        / 20.0)
        .clamp(HEADING_SPACING_MIN, HEADING_SPACING_MAX);
    cx.set_global(EditorTypography {
        font,
        font_size,
        width,
        rhythm: Typography {
            paragraph_spacing,
            list_item_spacing,
            list_style: ListStyle::from_id(config.list_style.as_deref().unwrap_or_default()),
            block_margin,
            heading_spacing,
        },
    });
    cx.set_global(CustomFonts {
        body_primary: normalize_font_name(config.custom_font_family),
        body_fallback: normalize_font_name(config.custom_font_fallback),
        code_primary: normalize_font_name(config.code_font_family),
        code_fallback: normalize_font_name(config.code_font_fallback),
    });
    register_bundled_fonts(cx);
    cx.set_global(ResolvedFonts::detect(cx));
    let style = config
        .highlight_style
        .as_deref()
        .and_then(HighlightStyle::from_id)
        .unwrap_or_default();
    let color = config
        .highlight_color
        .as_deref()
        .and_then(HighlightColor::from_id)
        .unwrap_or_default();
    cx.set_global(HighlightAppearance { style, color });
    let c_style = config
        .card_style
        .as_deref()
        .and_then(diana_core::card::CardStyle::from_id)
        .unwrap_or_default();
    let c_fetch = config.card_fetch_enabled.unwrap_or(true);
    cx.set_global(CardAppearance {
        style: c_style,
        fetch_enabled: c_fetch,
        cache_rev: 0,
    });
    cx.set_global(SmoothCaret(config.smooth_caret.unwrap_or(true)));
    cx.set_global(AutoSpace(config.auto_space.unwrap_or(true)));

    cx.set_global(SmartDelete(config.smart_delete.unwrap_or(true)));
    cx.set_global(TypewriterMode(config.typewriter_mode.unwrap_or(false)));
    cx.set_global(TypewriterDim {
        enabled: config.typewriter_dim.unwrap_or(true),
        dim_opacity: config
            .typewriter_dim_opacity
            .map_or(FOCUS_DIM_OPACITY_DEFAULT, clamp_focus_dim_opacity),
        shade_opacity: config
            .typewriter_dim_shade
            .map_or(FOCUS_SHADE_OPACITY_DEFAULT, clamp_focus_shade_opacity),
        divider: config.typewriter_dim_divider.unwrap_or(true),
    });
    let o_scroll = config
        .outline_scroll
        .as_deref()
        .and_then(OutlineScrollStyle::from_id)
        .unwrap_or_default();
    cx.set_global(OutlineScroll(o_scroll));
    let b_anim = config
        .block_anim
        .as_deref()
        .and_then(BlockAnimStyle::from_id)
        .unwrap_or_default();
    cx.set_global(BlockAnim(b_anim));
    let ts_enabled = config.typing_sound.unwrap_or(false);
    let ts_profile = config
        .typing_sound_profile
        .as_deref()
        .and_then(SoundProfile::from_id)
        .unwrap_or_default();
    let ts_volume = config
        .typing_sound_volume
        .map_or(VOLUME_DEFAULT, clamp_volume);
    cx.set_global(TypingSoundSettings {
        enabled: ts_enabled,
        muted: false,
        profile: ts_profile,
        volume: ts_volume,
    });
    if ts_enabled {
        sound::preload(ts_profile);
    }
    let pet_species = config
        .enabled_pets
        .as_ref()
        .map(|ids| {
            diana_core::pet::PetSpecies::ALL
                .into_iter()
                .filter(|sp| ids.iter().any(|id| id == sp.id()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| diana_core::pet::PetSpecies::ALL.to_vec());
    let pet_prop = config
        .pet_prop
        .as_deref()
        .and_then(diana_core::pet::HabitatPropMode::from_id)
        .unwrap_or_default();
    let pet_style = config
        .pet_style
        .as_deref()
        .and_then(diana_core::pet::PetStyle::from_id)
        .unwrap_or_default();
    cx.set_global(crate::pet::PetSettings {
        enabled: config.show_pet.unwrap_or(true),
        species: pet_species,
        prop_mode: pet_prop,
        style: pet_style,
        roam_blocks: config.pet_roam_blocks.unwrap_or(true),
    });
    cx.set_global(crate::weather::WeatherSettings {
        precip: config
            .weather_precip
            .as_deref()
            .and_then(diana_core::weather::Precip::from_id)
            .unwrap_or_default(),
        wind: config
            .weather_wind
            .as_deref()
            .and_then(diana_core::weather::Wind::from_id)
            .unwrap_or_default(),
        avoid_text: config.weather_avoid_text.unwrap_or(true),
        lightning: config.weather_lightning.unwrap_or(true),
    });
    install_themes(cx);
}

/// Customizes the built-in light and dark themes: softens text foregrounds in both modes and lifts
/// dark mode from near-black (`#0a0a0a`) into a calmer, layered charcoal palette.
pub fn install_themes(cx: &mut App) {
    let mode = Theme::update(cx, |theme| {
        let light = Rc::make_mut(&mut theme.light_theme);
        let light_fg = Some("#2e2e2e".into());
        light.colors.foreground = light_fg.clone();
        light.colors.popover_foreground = light_fg.clone();
        light.colors.sidebar_foreground = light_fg;

        let dark = Rc::make_mut(&mut theme.dark_theme);
        let c = &mut dark.colors;
        // Layered charcoal surfaces: recessed sidebar < main canvas < elevated popover.
        c.background = Some("#212124".into());
        c.sidebar = Some("#1b1b1e".into());
        c.title_bar = Some("#1c1c1f".into());
        c.status_bar = Some("#1c1c1f".into());
        c.popover = Some("#29292e".into());
        c.accordion = Some("#212124".into());
        c.group_box = Some("#212124".into());
        c.list = Some("#212124".into());
        c.list_even = Some("#27272c".into());
        c.list_head = Some("#27272c".into());
        c.list_hover = Some("#2b2b30".into());
        c.table = Some("#212124".into());
        c.table_even = Some("#27272c".into());
        c.table_head = Some("#27272c".into());
        c.table_head_foreground = Some("#9a9aa2".into());
        c.table_hover = Some("#2b2b30".into());
        c.tab_active = Some("#212124".into());
        c.tab_bar = Some("#1b1b1e".into());
        c.tab_bar_segmented = Some("#1b1b1e".into());
        c.skeleton = Some("#27272c".into());
        c.description_list_label = Some("#27272c".into());
        c.slider_thumb = Some("#212124".into());
        c.sidebar_primary_foreground = Some("#1b1b1e".into());

        // Interactive fills and borders tuned to read clearly on `#212124` and `#1b1b1e`.
        c.muted = Some("#2a2a2f".into());
        c.accent = Some("#313137".into());
        c.sidebar_accent = Some("#313137".into());
        c.secondary = Some("#2e2e34".into());
        c.secondary_hover = Some("#36363d".into());
        c.secondary_active = Some("#3e3e46".into());
        c.border = Some("#34343a".into());
        c.sidebar_border = Some("#2e2e34".into());
        c.title_bar_border = Some("#34343a".into());
        c.status_bar_border = Some("#34343a".into());
        c.window_border = Some("#34343a".into());
        c.table_row_border = Some("#34343ab3".into());
        c.input = Some("#3f3f46".into());
        c.switch = Some("#484850".into());
        c.scrollbar = Some("#21212400".into());
        c.scrollbar_thumb = Some("#5e5e66e6".into());
        c.scrollbar_thumb_hover = Some("#75757e".into());

        // Softened off-white text so dark mode reads comfortably without glare.
        let dark_fg = Some("#d8d8dc".into());
        c.foreground = dark_fg.clone();
        c.popover_foreground = dark_fg.clone();
        c.sidebar_foreground = dark_fg;
        c.muted_foreground = Some("#9a9aa2".into());
        c.primary_foreground = Some("#1b1b1e".into());

        // Window close hover (`TitleBar` uses `danger` / `danger_active` / `danger_foreground`)
        // and danger buttons: replace gpui-component's dark default (red-400 bg + red-600 fg)
        // with native deep red + crisp white icon, while keeping danger button text legible.
        c.danger = Some("#c42b1c".into());
        c.danger_hover = Some("#d43526".into());
        c.danger_active = Some("#a82417".into());
        c.danger_foreground = Some("#ffffff".into());
        c.button_danger_foreground = Some("#f87171".into());

        theme.mode
    });
    Theme::change(mode, None, cx);
}

/// Applies a new scroll speed and remembers it.
fn set_smooth_caret(enabled: bool, cx: &mut App) {
    cx.set_global(SmoothCaret(enabled));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.smooth_caret = Some(enabled);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save smooth_caret: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_auto_space(enabled: bool, cx: &mut App) {
    cx.set_global(AutoSpace(enabled));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.auto_space = Some(enabled);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save auto_space: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_smart_delete(enabled: bool, cx: &mut App) {
    cx.set_global(SmartDelete(enabled));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.smart_delete = Some(enabled);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save smart_delete: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_show_pet(enabled: bool, cx: &mut App) {
    let mut current = crate::pet::settings(cx);
    current.enabled = enabled;
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.show_pet = Some(enabled);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save show_pet: {e}");
        }
    }
    cx.refresh_windows();
}

fn toggle_pet_species(species: diana_core::pet::PetSpecies, cx: &mut App) {
    let mut current = crate::pet::settings(cx);
    if current.species.contains(&species) {
        current.species.retain(|&sp| sp != species);
    } else {
        current.species.push(species);
        current.species.sort_by_key(|sp| {
            diana_core::pet::PetSpecies::ALL
                .iter()
                .position(|all| all == sp)
                .unwrap_or(usize::MAX)
        });
    }
    let saved_ids: Vec<String> = current
        .species
        .iter()
        .map(|sp| sp.id().to_owned())
        .collect();
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.enabled_pets = Some(saved_ids);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save enabled_pets: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_pet_prop_mode(mode: diana_core::pet::HabitatPropMode, cx: &mut App) {
    let mut current = crate::pet::settings(cx);
    current.prop_mode = mode;
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.pet_prop = Some(mode.id().to_owned());
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save pet_prop: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_pet_style(style: diana_core::pet::PetStyle, cx: &mut App) {
    let mut current = crate::pet::settings(cx);
    current.style = style;
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.pet_style = Some(style.id().to_owned());
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save pet_style: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_pet_roam_blocks(enabled: bool, cx: &mut App) {
    let mut current = crate::pet::settings(cx);
    current.roam_blocks = enabled;
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.pet_roam_blocks = Some(enabled);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save pet_roam_blocks: {e}");
        }
    }
    cx.refresh_windows();
}

/// Changes the weather settings, saves them and redraws every window.
fn update_weather(
    cx: &mut App,
    mutate: impl FnOnce(&mut crate::weather::WeatherSettings),
    persist: impl FnOnce(&mut Config, crate::weather::WeatherSettings),
) {
    let mut current = crate::weather::settings(cx);
    mutate(&mut current);
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        persist(&mut saved, current);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save weather settings: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_weather_precip(precip: diana_core::weather::Precip, cx: &mut App) {
    update_weather(
        cx,
        |w| w.precip = precip,
        |c, w| c.weather_precip = Some(w.precip.id().to_owned()),
    );
}

fn set_weather_wind(wind: diana_core::weather::Wind, cx: &mut App) {
    update_weather(
        cx,
        |w| w.wind = wind,
        |c, w| c.weather_wind = Some(w.wind.id().to_owned()),
    );
}

fn set_weather_avoid_text(enabled: bool, cx: &mut App) {
    update_weather(
        cx,
        |w| w.avoid_text = enabled,
        |c, w| c.weather_avoid_text = Some(w.avoid_text),
    );
}

fn set_weather_lightning(enabled: bool, cx: &mut App) {
    update_weather(
        cx,
        |w| w.lightning = enabled,
        |c, w| c.weather_lightning = Some(w.lightning),
    );
}

fn set_typewriter_mode(enabled: bool, cx: &mut App) {
    cx.set_global(TypewriterMode(enabled));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.typewriter_mode = Some(enabled);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save typewriter_mode: {e}");
        }
    }
    cx.refresh_windows();
}

fn update_typewriter_dim(
    cx: &mut App,
    mutate: impl FnOnce(&mut TypewriterDim),
    persist: impl FnOnce(&mut Config, TypewriterDim),
) {
    let mut cfg = cx
        .try_global::<TypewriterDim>()
        .copied()
        .unwrap_or_default();
    mutate(&mut cfg);
    cx.set_global(cfg);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        persist(&mut saved, cfg);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save typewriter_dim: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_typewriter_dim(enabled: bool, cx: &mut App) {
    update_typewriter_dim(
        cx,
        |s| s.enabled = enabled,
        |c, s| c.typewriter_dim = Some(s.enabled),
    );
}

fn set_typewriter_dim_opacity(opacity: f32, cx: &mut App) {
    let opacity = clamp_focus_dim_opacity(opacity);
    update_typewriter_dim(
        cx,
        |s| s.dim_opacity = opacity,
        |c, s| c.typewriter_dim_opacity = Some(s.dim_opacity),
    );
}

fn set_typewriter_dim_shade(shade: f32, cx: &mut App) {
    let shade = clamp_focus_shade_opacity(shade);
    update_typewriter_dim(
        cx,
        |s| s.shade_opacity = shade,
        |c, s| c.typewriter_dim_shade = Some(s.shade_opacity),
    );
}

fn set_typewriter_dim_divider(divider: bool, cx: &mut App) {
    update_typewriter_dim(
        cx,
        |s| s.divider = divider,
        |c, s| c.typewriter_dim_divider = Some(s.divider),
    );
}

fn set_outline_scroll(style: OutlineScrollStyle, cx: &mut App) {
    cx.set_global(OutlineScroll(style));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.outline_scroll = Some(style.id().to_owned());
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save outline_scroll: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_block_anim(style: BlockAnimStyle, cx: &mut App) {
    cx.set_global(BlockAnim(style));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.block_anim = Some(style.id().to_owned());
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save block_anim: {e}");
        }
    }
    cx.refresh_windows();
}

fn update_typing_sound(
    cx: &mut App,
    mutate: impl FnOnce(&mut TypingSoundSettings),
    persist: impl FnOnce(&mut Config, &TypingSoundSettings),
) -> TypingSoundSettings {
    let mut current = sound::settings(cx);
    mutate(&mut current);
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        persist(&mut saved, &current);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save typing_sound settings: {e}");
        }
    }
    cx.refresh_windows();
    current
}

fn set_typing_sound_enabled(enabled: bool, cx: &mut App) {
    let current = update_typing_sound(
        cx,
        |s| {
            s.enabled = enabled;
            if enabled {
                s.muted = false;
            }
        },
        |c, s| c.typing_sound = Some(s.enabled),
    );
    if enabled {
        sound::preload(current.profile);
        sound::play_preview(
            current.profile,
            current.volume,
            crate::editor::TypeSoundKind::Key,
        );
    }
}

fn set_typing_sound_profile(profile: SoundProfile, cx: &mut App) {
    let current = update_typing_sound(
        cx,
        |s| s.profile = profile,
        |c, s| c.typing_sound_profile = Some(s.profile.id().to_owned()),
    );
    sound::preload(current.profile);
    sound::play_preview(
        current.profile,
        current.volume,
        crate::editor::TypeSoundKind::Key,
    );
}

fn set_typing_sound_volume(volume: f32, cx: &mut App) {
    let volume = clamp_volume(volume);
    let current = update_typing_sound(
        cx,
        |s| s.volume = volume,
        |c, s| c.typing_sound_volume = Some(s.volume),
    );
    sound::play_preview(
        current.profile,
        current.volume,
        crate::editor::TypeSoundKind::Key,
    );
}

fn set_scroll_speed(speed: f32, cx: &mut App) {
    let speed = speed.clamp(SCROLL_SPEED_MIN, SCROLL_SPEED_MAX);
    cx.set_global(ScrollSpeed(speed));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.scroll_speed = Some(speed);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save the scroll speed: {e}");
        }
    }
    cx.refresh_windows();
}

/// Applies a new editor line height multiplier and remembers it.
fn set_line_height(value: f32, cx: &mut App) {
    let value = ((value * 20.0).round() / 20.0).clamp(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX);
    cx.set_global(LineHeight(value));
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.line_height = Some(value);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save the line height: {e}");
        }
    }
    cx.refresh_windows();
}

fn update_typography(
    cx: &mut App,
    mutate: impl FnOnce(&mut EditorTypography),
    persist: impl FnOnce(&mut Config, &EditorTypography),
) {
    let mut current = editor_typography(cx);
    mutate(&mut current);
    cx.set_global(current);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        persist(&mut saved, &current);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save typography settings: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_editor_font(font: EditorFont, cx: &mut App) {
    update_typography(
        cx,
        |t| t.font = font,
        |c, t| c.font_family = Some(t.font.id().to_owned()),
    );
}

fn update_custom_fonts(
    cx: &mut App,
    mutate: impl FnOnce(&mut CustomFonts),
    persist: impl FnOnce(&mut Config, &CustomFonts),
) {
    let mut current = custom_fonts(cx);
    mutate(&mut current);
    cx.set_global(current.clone());
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        persist(&mut saved, &current);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save custom font settings: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_custom_body_primary(font: Option<String>, cx: &mut App) {
    let value = normalize_font_name(font);
    update_custom_fonts(
        cx,
        |f| f.body_primary = value,
        |c, f| c.custom_font_family = f.body_primary.as_ref().map(|s| s.to_string()),
    );
}

fn set_custom_body_fallback(font: Option<String>, cx: &mut App) {
    let value = normalize_font_name(font);
    update_custom_fonts(
        cx,
        |f| f.body_fallback = value,
        |c, f| c.custom_font_fallback = f.body_fallback.as_ref().map(|s| s.to_string()),
    );
}

fn set_code_primary(font: Option<String>, cx: &mut App) {
    let value = normalize_font_name(font);
    update_custom_fonts(
        cx,
        |f| f.code_primary = value,
        |c, f| c.code_font_family = f.code_primary.as_ref().map(|s| s.to_string()),
    );
}

fn set_code_fallback(font: Option<String>, cx: &mut App) {
    let value = normalize_font_name(font);
    update_custom_fonts(
        cx,
        |f| f.code_fallback = value,
        |c, f| c.code_font_fallback = f.code_fallback.as_ref().map(|s| s.to_string()),
    );
}

fn set_font_size(value: f32, cx: &mut App) {
    let value = value.round().clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    update_typography(
        cx,
        |t| t.font_size = value,
        |c, t| c.font_size = Some(t.font_size),
    );
}

fn set_editor_width(width: EditorWidth, cx: &mut App) {
    update_typography(
        cx,
        |t| t.width = width,
        |c, t| c.editor_width = Some(t.width.id().to_owned()),
    );
}

fn set_paragraph_spacing(value: f32, cx: &mut App) {
    let value = value
        .round()
        .clamp(PARAGRAPH_SPACING_MIN, PARAGRAPH_SPACING_MAX);
    update_typography(
        cx,
        |t| t.rhythm.paragraph_spacing = value,
        |c, t| c.paragraph_spacing = Some(t.rhythm.paragraph_spacing),
    );
}

fn set_list_item_spacing(value: f32, cx: &mut App) {
    let value = value
        .round()
        .clamp(LIST_ITEM_SPACING_MIN, LIST_ITEM_SPACING_MAX);
    update_typography(
        cx,
        |t| t.rhythm.list_item_spacing = value,
        |c, t| c.list_item_spacing = Some(t.rhythm.list_item_spacing),
    );
}

fn list_style_previews(typography: Typography, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let marker = theme.muted_foreground;
    let rows = [
        (1, "list_preview_parent"),
        (2, "list_preview_child"),
        (3, "list_preview_nested"),
        (1, "list_preview_sibling"),
    ];
    let row_height = 16.0;
    let item_spacing = typography.list_item_spacing;
    let indent_step = 16.0;
    let marker_x = 6.0;
    let cards = ListStyle::ALL.into_iter().map(|style| {
        let active = typography.list_style == style;
        let label = tr(match style {
            ListStyle::Classic => "list_style_classic",
            ListStyle::Diamond => "list_style_diamond",
            ListStyle::DiamondGuides => "list_style_diamond_guides",
        });
        let mut preview = v_flex()
            .relative()
            .text_xs()
            .gap(px(item_spacing))
            .children(rows.map(|(depth, key)| {
                let indent = f32::from(depth - 1) * indent_step;
                h_flex()
                    .h(px(row_height))
                    .pl(px(indent))
                    .child(
                        div()
                            .w(px(16.0))
                            .flex_shrink_0()
                            .text_color(marker)
                            .when(style == ListStyle::Classic, |d| {
                                d.child(crate::editor::list_gutter_text("•", depth))
                            }),
                    )
                    .child(tr(key))
            }));
        if style != ListStyle::Classic {
            preview = preview.child(
                gpui::canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let row_y = |index: usize| {
                            bounds.origin.y
                                + px(row_height * 0.5 + index as f32 * (row_height + item_spacing))
                        };
                        if style == ListStyle::DiamondGuides {
                            for (start, end, reaches_sibling) in [(0, 3, true), (1, 2, false)] {
                                let x = bounds.origin.x + px(marker_x + start as f32 * indent_step);
                                let top = row_y(start) + px(3.84);
                                let bottom = row_y(end)
                                    + if reaches_sibling {
                                        px(-3.84)
                                    } else {
                                        px(row_height * 0.5)
                                    };
                                window.paint_quad(gpui::fill(
                                    Bounds::new(
                                        gpui::point(x - px(0.5), top),
                                        size(px(1.0), bottom - top),
                                    ),
                                    marker.opacity(0.4),
                                ));
                            }
                        }
                        for (index, (depth, _)) in rows.into_iter().enumerate() {
                            let x =
                                bounds.origin.x + px(marker_x + f32::from(depth - 1) * indent_step);
                            crate::editor::paint_list_diamond(
                                gpui::point(x, row_y(index)),
                                depth,
                                px(12.0),
                                marker,
                                window,
                            );
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .w(px(46.0))
                .h(px(row_height * 4.0 + item_spacing * 3.0)),
            );
        }
        v_flex()
            .id(format!("list-style-{}", style.id()))
            .flex_1()
            .min_w(px(138.0))
            .gap_2()
            .p_3()
            .items_center()
            .rounded(theme.radius)
            .border_1()
            .border_color(if active { theme.primary } else { theme.border })
            .bg(if active {
                theme.secondary
            } else {
                theme.background
            })
            .hover(|d| d.bg(theme.secondary))
            .cursor_pointer()
            .child(preview)
            .child(div().text_xs().font_medium().child(label))
            .on_click(move |_, _, cx| {
                update_typography(
                    cx,
                    |t| t.rhythm.list_style = style,
                    |c, _| c.list_style = Some(style.id().into()),
                );
            })
    });
    v_flex()
        .gap_2()
        .px_4()
        .py_3()
        .child(h_flex().flex_wrap().gap_2().children(cards))
        .child(
            div()
                .text_xs()
                .text_color(marker)
                .child(tr("list_style_hint")),
        )
}

fn set_block_margin(value: f32, cx: &mut App) {
    let value = value.round().clamp(BLOCK_MARGIN_MIN, BLOCK_MARGIN_MAX);
    update_typography(
        cx,
        |t| t.rhythm.block_margin = value,
        |c, t| c.block_margin = Some(t.rhythm.block_margin),
    );
}

fn set_heading_spacing(value: f32, cx: &mut App) {
    let value = ((value * 20.0).round() / 20.0).clamp(HEADING_SPACING_MIN, HEADING_SPACING_MAX);
    update_typography(
        cx,
        |t| t.rhythm.heading_spacing = value,
        |c, t| c.heading_spacing = Some(t.rhythm.heading_spacing),
    );
}

/// Applies a new highlight style and remembers it.
fn set_highlight_style(style: HighlightStyle, cx: &mut App) {
    let color = highlight_color(cx);
    cx.set_global(HighlightAppearance { style, color });
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.highlight_style = Some(style.id().to_owned());
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save the highlight style: {e}");
        }
    }
    cx.refresh_windows();
}

/// Applies a new highlight color and remembers it.
fn set_highlight_color(color: HighlightColor, cx: &mut App) {
    let style = highlight_style(cx);
    cx.set_global(HighlightAppearance { style, color });
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.highlight_color = Some(color.id().to_owned());
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save the highlight color: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_card_style(style: diana_core::card::CardStyle, cx: &mut App) {
    let mut cur = cx
        .try_global::<CardAppearance>()
        .copied()
        .unwrap_or_default();
    cur.style = style;
    cx.set_global(cur);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.card_style = Some(style.id().to_owned());
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save the card style: {e}");
        }
    }
    cx.refresh_windows();
}

fn set_card_fetch_enabled(enabled: bool, cx: &mut App) {
    let mut cur = cx
        .try_global::<CardAppearance>()
        .copied()
        .unwrap_or_default();
    cur.fetch_enabled = enabled;
    cx.set_global(cur);
    if let Some(path) = config::default_path() {
        let mut saved = Config::load_from(&path);
        saved.card_fetch_enabled = Some(enabled);
        if let Err(e) = saved.save_to(&path) {
            eprintln!("cannot save card_fetch_enabled: {e}");
        }
    }
    cx.refresh_windows();
}

fn clear_active_card_cache(cx: &mut App) {
    if let Some(root) = cx.try_global::<ActiveVault>().and_then(|v| v.root.clone()) {
        let db = diana_core::VaultDb::open(&root).ok();
        crate::link_card::clear_cache(&root, db.as_ref());
    }
    let mut cur = cx
        .try_global::<CardAppearance>()
        .copied()
        .unwrap_or_default();
    cur.cache_rev = cur.cache_rev.wrapping_add(1);
    cx.set_global(cur);
    cx.refresh_windows();
}

/// Snapshot of the currently open vault root and any unsaved open note text, used by
/// Settings > Attachments to scan unreferenced images without touching unsaved pastes.
#[derive(Clone, Debug, Default)]
struct ActiveVault {
    root: Option<PathBuf>,
    unsaved: HashMap<PathBuf, String>,
}

impl Global for ActiveVault {}

/// Publishes the active vault root and unsaved open note text for Settings.
pub fn set_active_vault(root: Option<PathBuf>, unsaved: HashMap<PathBuf, String>, cx: &mut App) {
    cx.set_global(ActiveVault { root, unsaved });
}

fn active_vault(cx: &App) -> ActiveVault {
    cx.try_global::<ActiveVault>().cloned().unwrap_or_default()
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// The open settings window, so a second click brings it forward instead of opening another.
struct SettingsWindow(AnyWindowHandle);

impl Global for SettingsWindow {}

/// Opens the settings window, or brings the one that is open to the front.
pub fn open(cx: &mut App) {
    if let Some(SettingsWindow(handle)) = cx.try_global::<SettingsWindow>()
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let bounds = Bounds::centered(None, size(px(740.0), px(560.0)), cx);
    let opened = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| cx.new(|cx| SettingsView::new(window, cx)),
    );
    match opened {
        Ok((handle, _)) => cx.set_global(SettingsWindow(handle)),
        Err(e) => report_open_error(&e),
    }
}

/// Reports a window that could not be opened (there is no logger in the app yet).
fn report_open_error(e: &anyhow::Error) {
    eprintln!("cannot open the settings window: {e:#}");
}

/// Whether the settings window is the only one left, which means the app should quit.
pub fn only_settings_left(cx: &App) -> bool {
    let windows = cx.windows();
    match cx.try_global::<SettingsWindow>() {
        Some(SettingsWindow(settings)) => windows.iter().all(|w| w == settings),
        None => windows.is_empty(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SettingsTab {
    #[default]
    General,
    Editor,
    Rendering,
    Emoji,
    Pets,
    Attachments,
    About,
}

impl SettingsTab {
    const ALL: &'static [Self] = &[
        Self::General,
        Self::Editor,
        Self::Rendering,
        Self::Emoji,
        Self::Pets,
        Self::Attachments,
        Self::About,
    ];

    const fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Editor => "editor",
            Self::Rendering => "rendering",
            Self::Emoji => "emoji",
            Self::Pets => "pets",
            Self::Attachments => "attachments",
            Self::About => "about",
        }
    }

    const fn label_key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Editor => "editor",
            Self::Rendering => "settings_rendering",
            Self::Emoji => "emoji",
            Self::Pets => "settings_pets",
            Self::Attachments => "attachments",
            Self::About => "about",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::General => IconName::Settings,
            Self::Editor => IconName::FileText,
            Self::Rendering => IconName::Eye,
            Self::Emoji => IconName::Sticker,
            Self::Pets => IconName::Sparkles,
            Self::Attachments => IconName::Image,
            Self::About => IconName::Info,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FontPickerTarget {
    BodyPrimary,
    BodyFallback,
    CodePrimary,
    CodeFallback,
}

impl FontPickerTarget {
    const fn default_label_key(self) -> &'static str {
        match self {
            Self::BodyPrimary => "font_system_default",
            Self::BodyFallback | Self::CodeFallback => "font_fallback_auto",
            Self::CodePrimary => "font_code_default",
        }
    }

    fn current(self, custom: &CustomFonts) -> Option<SharedString> {
        match self {
            Self::BodyPrimary => custom.body_primary.clone(),
            Self::BodyFallback => custom.body_fallback.clone(),
            Self::CodePrimary => custom.code_primary.clone(),
            Self::CodeFallback => custom.code_fallback.clone(),
        }
    }

    fn apply(self, value: Option<String>, cx: &mut App) {
        match self {
            Self::BodyPrimary => set_custom_body_primary(value, cx),
            Self::BodyFallback => set_custom_body_fallback(value, cx),
            Self::CodePrimary => set_code_primary(value, cx),
            Self::CodeFallback => set_code_fallback(value, cx),
        }
    }
}

struct SettingsView {
    tab: SettingsTab,
    language_error: Option<String>,
    fluent_tab: &'static str,
    google_tab: &'static str,
    font_picker: Option<FontPickerTarget>,
    font_search: Entity<InputState>,
    font_query: String,
    font_scroll: UniformListScrollHandle,
    _font_search_sub: Subscription,
    unused_scanned: bool,
    unused_scanning: bool,
    unused_trashing: bool,
    unused_items: Vec<diana_core::attachment::UnusedAttachment>,
    unused_selected: HashSet<PathBuf>,
    unused_preview: Option<usize>,
    unused_error: Option<SharedString>,
    unused_status: Option<SharedString>,
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let active = emoji_packs::active_id(cx);
        let fluent_tab = match active {
            Some("fluent-3d") => "fluent-3d",
            Some("fluent-color") => "fluent-color",
            Some("fluent-flat") => "fluent-flat",
            _ => "fluent-3d",
        };
        let google_tab = match active {
            Some("noto") => "noto",
            Some("blobmoji") => "blobmoji",
            _ => "noto",
        };
        let font_search = i18n::input("search_font", window, cx);
        let font_search_sub = cx.subscribe(&font_search, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.font_query = state.read(cx).value().to_string();
                this.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        Self {
            tab: SettingsTab::General,
            language_error: None,
            fluent_tab,
            google_tab,
            font_picker: None,
            font_search,
            font_query: String::new(),
            font_scroll: UniformListScrollHandle::new(),
            _font_search_sub: font_search_sub,
            unused_scanned: false,
            unused_scanning: false,
            unused_trashing: false,
            unused_items: Vec::new(),
            unused_selected: HashSet::new(),
            unused_preview: None,
            unused_error: None,
            unused_status: None,
        }
    }

    fn scan_unused_attachments(&mut self, cx: &mut Context<Self>) {
        let vault = active_vault(cx);
        let Some(root) = vault.root else {
            self.unused_scanned = true;
            self.unused_scanning = false;
            self.unused_items.clear();
            self.unused_selected.clear();
            self.unused_preview = None;
            self.unused_error = None;
            cx.notify();
            return;
        };
        let unsaved = vault.unsaved;
        self.unused_scanned = true;
        self.unused_scanning = true;
        self.unused_error = None;
        self.unused_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let items = cx
                .background_executor()
                .spawn(async move { diana_core::attachment::find_unused_images(&root, &unsaved) })
                .await;
            this.update(cx, |this, cx| {
                this.unused_scanning = false;
                this.unused_selected = items.iter().map(|i| i.path.clone()).collect();
                this.unused_preview = (!items.is_empty()).then_some(0);
                this.unused_items = items;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn trash_selected_unused(&mut self, cx: &mut Context<Self>) {
        if self.unused_scanning || self.unused_trashing || self.unused_selected.is_empty() {
            return;
        }
        let Some(root) = active_vault(cx).root else {
            return;
        };
        let paths: Vec<PathBuf> = self
            .unused_items
            .iter()
            .filter(|i| self.unused_selected.contains(&i.path))
            .map(|i| i.path.clone())
            .collect();
        let trashed_set: HashSet<PathBuf> = paths.iter().cloned().collect();
        self.unused_trashing = true;
        self.unused_error = None;
        self.unused_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { diana_core::attachment::trash_attachments(&root, &paths) })
                .await;
            this.update(cx, |this, cx| {
                this.unused_trashing = false;
                match result {
                    Ok(count) => {
                        this.unused_items.retain(|i| !trashed_set.contains(&i.path));
                        this.unused_selected.retain(|p| !trashed_set.contains(p));
                        this.unused_preview = if this.unused_items.is_empty() {
                            None
                        } else {
                            Some(
                                this.unused_preview
                                    .unwrap_or(0)
                                    .min(this.unused_items.len().saturating_sub(1)),
                            )
                        };
                        this.unused_status =
                            Some(message("unused_trashed_status", &[("count", &count)]).into());
                    }
                    Err(e) => {
                        this.unused_error = Some(e.to_string().into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_attachments_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (border, bg, muted, hover, primary, danger, radius) = (
            t.border,
            t.background,
            t.muted_foreground,
            t.list_hover,
            t.primary,
            t.danger,
            t.radius,
        );
        let has_vault = active_vault(cx).root.is_some();
        let total_count = self.unused_items.len();
        let total_bytes: u64 = self.unused_items.iter().map(|i| i.bytes).sum();
        let selected_count = self.unused_selected.len();
        let all_selected = total_count > 0 && selected_count == total_count;
        let scanning = self.unused_scanning;
        let trashing = self.unused_trashing;

        let subtitle = if !has_vault {
            tr("unused_no_vault").to_owned()
        } else if scanning {
            tr("unused_scanning").to_owned()
        } else if total_count == 0 {
            tr("unused_empty_hint").to_owned()
        } else {
            let size_text = format_bytes(total_bytes);
            message(
                "unused_summary",
                &[("count", &total_count), ("size", &size_text)],
            )
        };

        let header = h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                v_flex()
                    .min_w(px(0.0))
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .child(tr("unused_attachments")),
                    )
                    .child(div().text_xs().text_color(muted).child(subtitle)),
            )
            .child(
                Button::new("settings-unused-rescan")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(tr("unused_rescan"))
                    .disabled(!has_vault || scanning || trashing)
                    .on_click(cx.listener(|this, _, _, cx| this.scan_unused_attachments(cx))),
            );

        let body = if !has_vault {
            div()
                .py_6()
                .text_xs()
                .text_color(muted)
                .child(tr("unused_no_vault"))
                .into_any_element()
        } else if scanning {
            div()
                .h(px(220.0))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(muted)
                .child(tr("unused_scanning"))
                .into_any_element()
        } else if total_count == 0 {
            v_flex()
                .h(px(180.0))
                .items_center()
                .justify_center()
                .gap_2()
                .rounded(radius)
                .border_1()
                .border_color(border.opacity(0.6))
                .child(Icon::new(IconName::Check).size_5().text_color(primary))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(tr("unused_empty_hint")),
                )
                .into_any_element()
        } else {
            let preview_item = self
                .unused_preview
                .and_then(|idx| self.unused_items.get(idx))
                .cloned();
            let list_rows = self.unused_items.iter().enumerate().map(|(ix, item)| {
                let checked = self.unused_selected.contains(&item.path);
                let is_preview = self.unused_preview == Some(ix);
                let toggle_path = item.path.clone();
                let size_str = format_bytes(item.bytes);
                h_flex()
                    .id(("settings-unused-item", ix))
                    .h(px(44.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(radius)
                    .cursor_pointer()
                    .when(is_preview, |d| d.bg(hover))
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.unused_preview = Some(ix);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id(("settings-unused-check", ix))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(16.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(if checked { primary } else { border })
                            .when(checked, |d| d.bg(primary))
                            .when(checked, |d| {
                                d.child(
                                    Icon::new(IconName::Check)
                                        .size_3()
                                        .text_color(t.primary_foreground),
                                )
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.unused_selected.remove(&toggle_path) {
                                    this.unused_selected.insert(toggle_path.clone());
                                }
                                this.unused_preview = Some(ix);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .size(px(28.0))
                            .flex_none()
                            .rounded(px(4.0))
                            .overflow_hidden()
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .child(
                                img(item.path.clone())
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(div().truncate().text_xs().child(item.relative.clone()))
                            .child(div().text_xs().text_color(muted).child(size_str)),
                    )
            });

            let preview_pane = v_flex()
                .w(px(210.0))
                .flex_none()
                .h_full()
                .p_3()
                .gap_2()
                .rounded(radius)
                .border_1()
                .border_color(border)
                .bg(bg)
                .items_center()
                .justify_center()
                .when_some(preview_item, |d, item| {
                    let size_str = format_bytes(item.bytes);
                    d.child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_h(px(0.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .child(
                                img(item.path.clone())
                                    .max_w_full()
                                    .max_h(px(210.0))
                                    .object_fit(gpui::ObjectFit::Contain),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .font_medium()
                                    .child(item.relative),
                            )
                            .child(div().text_xs().text_color(muted).child(size_str)),
                    )
                });

            let trash_label = if trashing {
                tr("unused_trashing").to_owned()
            } else {
                message("unused_trash_selected", &[("count", &selected_count)])
            };

            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .h(px(280.0))
                        .gap_3()
                        .child(
                            v_flex()
                                .id("settings-unused-list")
                                .flex_1()
                                .min_w(px(0.0))
                                .h_full()
                                .overflow_y_scroll()
                                .gap_1()
                                .children(list_rows),
                        )
                        .child(preview_pane),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .pt_2()
                        .border_t_1()
                        .border_color(border.opacity(0.65))
                        .child(
                            Button::new("settings-unused-toggle-all")
                                .ghost()
                                .small()
                                .disabled(scanning || trashing)
                                .label(if all_selected {
                                    tr("unused_deselect_all")
                                } else {
                                    tr("unused_select_all")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.unused_selected.len() == this.unused_items.len() {
                                        this.unused_selected.clear();
                                    } else {
                                        this.unused_selected = this
                                            .unused_items
                                            .iter()
                                            .map(|i| i.path.clone())
                                            .collect();
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("settings-unused-trash")
                                .danger()
                                .small()
                                .disabled(scanning || trashing || selected_count == 0)
                                .label(trash_label)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.trash_selected_unused(cx)),
                                ),
                        ),
                )
                .into_any_element()
        };

        v_flex()
            .py_3()
            .gap_3()
            .child(header)
            .when_some(self.unused_status.clone(), |d, msg| {
                d.child(div().text_xs().text_color(primary).child(msg))
            })
            .when_some(self.unused_error.clone(), |d, err| {
                d.child(div().text_xs().text_color(danger).child(err))
            })
            .child(body)
    }

    fn toggle_font_picker(
        &mut self,
        target: FontPickerTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.font_picker == Some(target) {
            self.font_picker = None;
        } else {
            self.font_picker = Some(target);
            self.font_query.clear();
            self.font_search.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
            self.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn font_slot_row(
        &self,
        id_prefix: &'static str,
        label: &'static str,
        target: FontPickerTarget,
        current: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let border = t.border;
        let muted = t.muted_foreground;
        let danger = t.danger;
        let radius = t.radius;
        let is_open = self.font_picker == Some(target);
        let missing = current
            .as_deref()
            .is_some_and(|name| !font_is_available(name, cx));
        let display = match &current {
            Some(name) => name.clone(),
            None => SharedString::from(tr(target.default_label_key())),
        };
        let has_value = current.is_some();

        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().text_xs().text_color(muted).child(label))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new(format!("{id_prefix}-pick"))
                                    .ghost()
                                    .xsmall()
                                    .selected(is_open)
                                    .border_1()
                                    .border_color(if missing {
                                        danger.opacity(0.6)
                                    } else {
                                        border.opacity(0.8)
                                    })
                                    .rounded(radius)
                                    .max_w(px(230.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .max_w(px(190.0))
                                                    .text_xs()
                                                    .when(!has_value, |d| d.text_color(muted))
                                                    .child(display),
                                            )
                                            .child(
                                                Icon::new(if is_open {
                                                    IconName::ChevronUp
                                                } else {
                                                    IconName::ChevronDown
                                                })
                                                .size_3(),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_font_picker(target, window, cx);
                                    })),
                            )
                            .when(has_value, |d| {
                                d.child(
                                    Button::new(format!("{id_prefix}-clear"))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .tooltip(tr("font_reset"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            target.apply(None, cx);
                                            if this.font_picker == Some(target) {
                                                this.font_picker = None;
                                            }
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .when(missing, |d| {
                let name = current.as_deref().unwrap_or("");
                d.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(message("font_not_installed", &[("font", &name)])),
                )
            })
            .when(is_open, |d| d.child(self.font_picker_panel(target, cx)))
    }

    fn font_picker_panel(
        &self,
        target: FontPickerTarget,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let bg = t.popover;
        let border = t.border;
        let fg = t.foreground;
        let muted = t.muted_foreground;
        let hover = t.list_hover;
        let accent = t.primary;
        let radius = t.radius;

        let custom = custom_fonts(cx);
        let selected = target.current(&custom);
        let query = self.font_query.trim().to_lowercase();
        let all = installed_fonts(cx);

        // Item 0 (when search is empty) resets to default/auto; remaining items are matching fonts.
        let mut items: Vec<Option<SharedString>> = Vec::new();
        if query.is_empty() {
            items.push(None);
        }
        for name in all {
            if query.is_empty() || name.to_lowercase().contains(&query) {
                items.push(Some(name));
            }
        }
        let total = items.len();
        let items = Rc::new(items);
        let default_label = SharedString::from(tr(target.default_label_key()));

        v_flex()
            .mt_1()
            .p_2()
            .gap_2()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(Input::new(&self.font_search).xsmall().cleanable(true))
            .child(if total == 0 {
                div()
                    .py_4()
                    .text_xs()
                    .text_center()
                    .text_color(muted)
                    .child(tr("font_no_matches"))
                    .into_any_element()
            } else {
                uniform_list(
                    "font-picker-list",
                    total,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let _ = this;
                        range
                            .map(|ix| {
                                let entry = items[ix].clone();
                                let is_selected = match (&entry, &selected) {
                                    (None, None) => true,
                                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                                    _ => false,
                                };
                                let label = entry.clone().unwrap_or_else(|| default_label.clone());
                                let preview_family = entry.clone();
                                h_flex()
                                    .id(("font-opt", ix))
                                    .h(px(28.0))
                                    .px_2()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .rounded(radius)
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .text_color(if entry.is_none() { muted } else { fg })
                                            .when_some(preview_family, |d, fam| d.font_family(fam))
                                            .child(label),
                                    )
                                    .when(is_selected, |d| {
                                        d.child(
                                            Icon::new(IconName::Check)
                                                .size_3p5()
                                                .text_color(accent),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        target.apply(entry.as_ref().map(|s| s.to_string()), cx);
                                        this.font_picker = None;
                                        cx.notify();
                                    }))
                            })
                            .collect()
                    }),
                )
                .h(px(200.0))
                .track_scroll(&self.font_scroll)
                .into_any_element()
            })
    }

    fn body_font_section_row(
        &self,
        active_font: EditorFont,
        font_control: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let border = t.border;
        let bg = t.muted.opacity(0.28);
        let radius = t.radius;
        let muted = t.muted_foreground;
        let custom = custom_fonts(cx);
        let preview_font = editor_body_font(cx);

        v_flex()
            .py_3()
            .gap_2p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        v_flex()
                            .min_w(px(0.0))
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child(tr("font_family")))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(tr("font_family_hint")),
                            ),
                    )
                    .child(font_control),
            )
            .when(active_font == EditorFont::Custom, |d| {
                d.child(
                    v_flex()
                        .pl_3()
                        .border_l_2()
                        .border_color(border.opacity(0.8))
                        .gap_2()
                        .child(self.font_slot_row(
                            "body-primary",
                            tr("font_primary"),
                            FontPickerTarget::BodyPrimary,
                            custom.body_primary.clone(),
                            cx,
                        ))
                        .child(self.font_slot_row(
                            "body-fallback",
                            tr("font_fallback"),
                            FontPickerTarget::BodyFallback,
                            custom.body_fallback.clone(),
                            cx,
                        ))
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(radius)
                                .bg(bg)
                                .border_1()
                                .border_color(border.opacity(0.6))
                                .text_sm()
                                .when_some(preview_font, |d, f| d.font(f))
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(tr("font_preview_sample"))
                                        .child(div().font_bold().child(tr("font_preview_bold")))
                                        .child(div().italic().child(tr("font_preview_italic"))),
                                ),
                        ),
                )
            })
    }

    fn code_font_section_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let border = t.border;
        let bg = t.muted.opacity(0.28);
        let radius = t.radius;
        let muted = t.muted_foreground;
        let custom = custom_fonts(cx);
        let preview_font = editor_code_font(cx);

        v_flex()
            .py_3()
            .gap_2p5()
            .child(
                v_flex()
                    .min_w(px(0.0))
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("code_font_family")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(tr("code_font_family_hint")),
                    ),
            )
            .child(
                v_flex()
                    .pl_3()
                    .border_l_2()
                    .border_color(border.opacity(0.8))
                    .gap_2()
                    .child(self.font_slot_row(
                        "code-primary",
                        tr("font_primary"),
                        FontPickerTarget::CodePrimary,
                        custom.code_primary.clone(),
                        cx,
                    ))
                    .child(self.font_slot_row(
                        "code-fallback",
                        tr("font_fallback"),
                        FontPickerTarget::CodeFallback,
                        custom.code_fallback.clone(),
                        cx,
                    ))
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded(radius)
                            .bg(bg)
                            .border_1()
                            .border_color(border.opacity(0.6))
                            .text_xs()
                            .font(preview_font)
                            .child(tr("code_font_preview_sample")),
                    ),
            )
    }

    /// Compact pill-shaped segmented container that hugs its options without stretching across the
    /// row or letting selected buttons press flush against the border.
    fn segmented_box(cx: &App) -> gpui::Div {
        let t = cx.theme();
        h_flex()
            .flex_none()
            .items_center()
            .p(px(2.5))
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(t.muted.opacity(0.45))
            .border_1()
            .border_color(t.border.opacity(0.75))
    }

    /// Lightweight frameless section: a subtle uppercase-like label followed by rows separated only
    /// by hairline horizontal dividers (no outer card border).
    fn section(
        title: Option<&'static str>,
        rows: Vec<gpui::AnyElement>,
        cx: &App,
    ) -> impl IntoElement {
        let t = cx.theme();
        let divider = t.border.opacity(0.65);
        let mut list = v_flex().w_full();
        for (idx, row) in rows.into_iter().enumerate() {
            list = list.child(
                div()
                    .w_full()
                    .when(idx > 0, |d| d.border_t_1().border_color(divider))
                    .child(row),
            );
        }
        v_flex()
            .w_full()
            .gap_1()
            .when_some(title, |d, heading| {
                d.child(
                    div()
                        .pb_1()
                        .text_xs()
                        .font_medium()
                        .text_color(t.muted_foreground)
                        .child(heading),
                )
            })
            .child(list)
    }

    fn highlight_row(dark: bool, lh: f32, cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active_style = highlight_style(cx);
        let active_color = highlight_color(cx);

        let color_dots = h_flex().items_center().gap_1().flex_none().children(
            HighlightColor::ALL.iter().copied().map(|color| {
                let label = tr(match color {
                    HighlightColor::Mint => "hl_color_mint",
                    HighlightColor::Teal => "hl_color_teal",
                    HighlightColor::Rose => "hl_color_rose",
                    HighlightColor::Lavender => "hl_color_lavender",
                    HighlightColor::Sky => "hl_color_sky",
                    HighlightColor::Warm => "hl_color_warm",
                    HighlightColor::Peach => "hl_color_peach",
                });
                let swatch = color.swatch();
                let ring = if active_color == color {
                    swatch
                } else {
                    gpui::hsla(0.0, 0.0, 0.0, 0.0)
                };
                Button::new(format!("hl-color-{}", color.id()))
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .w(px(22.0))
                    .h(px(22.0))
                    .p_0()
                    .tooltip(label)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.0))
                            .rounded_full()
                            .border_2()
                            .border_color(ring)
                            .child(div().size(px(12.0)).rounded_full().bg(swatch)),
                    )
                    .on_click(move |_, _, cx| set_highlight_color(color, cx))
            }),
        );

        let preview = div()
            .px_3p5()
            .py_2p5()
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .bg(t.background)
            .text_sm()
            .text_color(t.foreground)
            .child(HighlightPreview::new(
                tr("highlight_preview_sample"),
                active_style,
                active_color,
                dark,
                lh,
            ));

        let style_buttons =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(HighlightStyle::ALL.iter().copied().map(|style| {
                    let label = tr(match style {
                        HighlightStyle::Flat => "hl_style_flat",
                        HighlightStyle::Pill => "hl_style_pill",
                        HighlightStyle::HalfStroke => "hl_style_half_stroke",
                        HighlightStyle::TintUnderline => "hl_style_tint_underline",
                        HighlightStyle::Underline => "hl_style_underline",
                        HighlightStyle::Wavy => "hl_style_wavy",
                        HighlightStyle::Badge => "hl_style_badge",
                        HighlightStyle::DualStroke => "hl_style_dual_stroke",
                        HighlightStyle::SketchBrush => "hl_style_sketch_brush",
                        HighlightStyle::SketchDouble => "hl_style_sketch_double",
                        HighlightStyle::SketchCircle => "hl_style_sketch_circle",
                    });
                    Button::new(format!("hl-style-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active_style == style)
                        .on_click(move |_, _, cx| set_highlight_style(style, cx))
                }));

        v_flex()
            .gap_3()
            .py_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child(tr("highlight")))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(tr("highlight_hint")),
                            ),
                    )
                    .child(color_dots),
            )
            .child(preview)
            .child(style_buttons)
    }

    fn link_card_row(cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active_style = card_style(cx);

        let style_buttons = div().flex().flex_wrap().gap_1().children(
            diana_core::card::CardStyle::ALL
                .iter()
                .copied()
                .map(|style| {
                    let label = tr(match style {
                        diana_core::card::CardStyle::Classic => "card_style_classic",
                        diana_core::card::CardStyle::Compact => "card_style_compact",
                        diana_core::card::CardStyle::Banner => "card_style_banner",
                        diana_core::card::CardStyle::Media => "card_style_media",
                        diana_core::card::CardStyle::Minimal => "card_style_minimal",
                    });
                    Button::new(format!("card-style-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active_style == style)
                        .on_click(move |_, _, cx| set_card_style(style, cx))
                }),
        );

        v_flex()
            .gap_3()
            .py_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("card_style_title")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("card_style_hint")),
                    ),
            )
            .child(style_buttons)
            .child(crate::editor::link_card_preview(
                active_style,
                tr("card_preview_title"),
                tr("card_preview_description"),
                editor_code_font(cx),
                crate::workspace::editor_palette(cx),
            ))
    }

    fn card_data_row(cx: &App) -> impl IntoElement {
        let fetch_on = card_fetch_enabled(cx);
        let controls = h_flex()
            .items_center()
            .gap_2()
            .flex_none()
            .child(
                Button::new("card-fetch-toggle")
                    .outline()
                    .xsmall()
                    .selected(fetch_on)
                    .label(if fetch_on {
                        tr("card_fetch_on")
                    } else {
                        tr("card_fetch_off")
                    })
                    .on_click(move |_, _, cx| set_card_fetch_enabled(!fetch_on, cx)),
            )
            .child(
                Button::new("card-clear-cache")
                    .ghost()
                    .xsmall()
                    .label(tr("card_clear_cache"))
                    .on_click(|_, _, cx| clear_active_card_cache(cx)),
            );
        Self::row(tr("card_fetch_label"), tr("card_fetch_hint"), controls, cx)
    }

    /// The weather rows of the Editor tab: what falls, the wind, and two comfort switches.
    fn weather_rows(cx: &App) -> Vec<gpui::AnyElement> {
        use diana_core::weather::{Precip, Wind};
        let t = cx.theme();
        let cfg = crate::weather::settings(cx);

        let precip_buttons =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(Precip::ALL.into_iter().map(|p| {
                    Button::new(format!("weather-precip-{}", p.id()))
                        .ghost()
                        .xsmall()
                        .label(tr(match p {
                            Precip::None => "weather_none",
                            Precip::Rain => "weather_rain",
                            Precip::Storm => "weather_storm",
                            Precip::Snow => "weather_snow",
                            Precip::Petal => "weather_petal",
                            Precip::Leaf => "weather_leaf",
                        }))
                        .selected(cfg.precip == p)
                        .on_click(move |_, _, cx| set_weather_precip(p, cx))
                }));
        let wind_buttons = Self::segmented_box(cx).children(Wind::ALL.into_iter().map(|w| {
            Button::new(format!("weather-wind-{}", w.id()))
                .ghost()
                .xsmall()
                .label(tr(match w {
                    Wind::None => "weather_wind_none",
                    Wind::Breeze => "weather_wind_breeze",
                    Wind::Gust => "weather_wind_gust",
                }))
                .selected(cfg.wind == w)
                .on_click(move |_, _, cx| set_weather_wind(w, cx))
        }));
        let avoid = Switch::new("weather-avoid-text")
            .checked(cfg.avoid_text)
            .accessibility_label(tr("weather_avoid_text"))
            .on_click(|checked, _, cx| set_weather_avoid_text(*checked, cx));
        let lightning = Switch::new("weather-lightning")
            .checked(cfg.lightning)
            .accessibility_label(tr("weather_lightning"))
            .on_click(|checked, _, cx| set_weather_lightning(*checked, cx));

        let precip_row = v_flex()
            .gap_2p5()
            .py_3p5()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("weather")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("weather_hint")),
                    ),
            )
            .child(precip_buttons)
            .into_any_element();

        let mut rows = vec![
            precip_row,
            Self::row(
                tr("weather_wind"),
                tr("weather_wind_hint"),
                wind_buttons,
                cx,
            )
            .into_any_element(),
        ];
        if cfg.precip != Precip::None {
            rows.push(
                Self::row(
                    tr("weather_avoid_text"),
                    tr("weather_avoid_text_hint"),
                    avoid,
                    cx,
                )
                .into_any_element(),
            );
        }
        if cfg.precip == Precip::Storm {
            rows.push(
                Self::row(
                    tr("weather_lightning"),
                    tr("weather_lightning_hint"),
                    lightning,
                    cx,
                )
                .into_any_element(),
            );
        }
        rows
    }

    fn block_anim_row(cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active = cx
            .try_global::<BlockAnim>()
            .map_or_else(BlockAnimStyle::default, |b| b.0);

        let buttons =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(BlockAnimStyle::ALL.iter().copied().map(|style| {
                    let label = tr(match style {
                        BlockAnimStyle::Off => "block_anim_off",
                        BlockAnimStyle::Clip => "block_anim_clip",
                        BlockAnimStyle::Spring => "block_anim_spring",
                        BlockAnimStyle::Wipe => "block_anim_wipe",
                        BlockAnimStyle::Stagger => "block_anim_stagger",
                        BlockAnimStyle::Pulse => "block_anim_pulse",
                    });
                    Button::new(format!("block-anim-{}", style.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(active == style)
                        .on_click(move |_, _, cx| set_block_anim(style, cx))
                }));

        v_flex()
            .gap_2p5()
            .py_3p5()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(tr("block_anim")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("block_anim_hint")),
                    ),
            )
            .child(buttons)
    }

    fn row(
        title: &'static str,
        hint: &'static str,
        control: impl IntoElement,
        cx: &App,
    ) -> impl IntoElement {
        let t = cx.theme();
        h_flex()
            .items_center()
            .justify_between()
            .gap_6()
            .py_3p5()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child(title))
                    .child(div().text_xs().text_color(t.muted_foreground).child(hint)),
            )
            .child(div().flex_none().child(control))
    }

    fn emoji_preview_row(scale: f32, cx: &App) -> impl IntoElement {
        let active = emoji_packs::active_id(cx);
        let mut preview = h_flex().items_center().gap_2p5();
        for sample in ["😀", "🚀", "📚", "🎉"] {
            preview = preview.child(match emoji_packs::image_for_size(sample, 20.0, scale, cx) {
                Some(image) => img(image)
                    .size(px(20.0))
                    .object_fit(gpui::ObjectFit::Contain)
                    .into_any_element(),
                None => div().text_lg().child(sample).into_any_element(),
            });
        }

        let mut options = div().flex().flex_wrap().items_center().gap_1p5().child(
            Button::new("emoji-source-system")
                .ghost()
                .xsmall()
                .label(tr("system_emoji"))
                .selected(active.is_none())
                .on_click(|_, _, cx| emoji_packs::select(None, cx)),
        );

        for pack in emoji_packs::PACKS {
            if emoji_packs::is_installed(pack.id) {
                let id = pack.id;
                let short = match id {
                    "fluent-3d" => "Fluent 3D",
                    "fluent-color" => "Fluent Color",
                    "fluent-flat" => "Fluent Flat",
                    "noto" => "Noto",
                    "blobmoji" => "Blob",
                    "twemoji" => "Twemoji",
                    _ => pack.name,
                };
                options = options.child(
                    Button::new(format!("emoji-source-{id}"))
                        .ghost()
                        .xsmall()
                        .label(short)
                        .selected(active == Some(id))
                        .on_click(move |_, _, cx| emoji_packs::select(Some(id), cx)),
                );
            }
        }

        v_flex()
            .gap_3()
            .py_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(div().text_sm().font_medium().child(tr("active_style")))
                    .child(preview),
            )
            .child(options)
    }

    /// The version of this build, what the update check found, and the buttons for it.
    fn version_row(cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let version = diana_core::update::Version::current();
        let state = update::state(cx);
        let status = match &state {
            UpdateState::Idle => format!("Diana {version}"),
            UpdateState::Checking => message("checking_updates", &[("version", &version)]),
            UpdateState::UpToDate => message("version_current", &[("version", &version)]),
            UpdateState::Available(release) => message(
                "version_available",
                &[("version", &version), ("available", &release.version)],
            ),
            UpdateState::Downloading {
                release,
                done,
                total,
            } => {
                let done_mb = format!("{:.1}", *done as f64 / (1024.0 * 1024.0));
                let total_mb = format!("{:.1}", (*total).max(*done) as f64 / (1024.0 * 1024.0));
                message(
                    "downloading_update",
                    &[
                        ("available", &release.version),
                        ("done", &done_mb),
                        ("total", &total_mb),
                    ],
                )
            }
            UpdateState::Installing(release) => {
                message("installing_update", &[("available", &release.version)])
            }
            UpdateState::ReadyToRestart(release) => {
                message("update_ready", &[("available", &release.version)])
            }
            UpdateState::Failed(error) => message(
                "check_updates_failed",
                &[("version", &version), ("error", error)],
            ),
        };
        let status_color = match &state {
            UpdateState::Available(_) | UpdateState::ReadyToRestart(_) => t.primary,
            UpdateState::Failed(_) => t.danger,
            _ => t.muted_foreground,
        };
        let progress_bar = match &state {
            UpdateState::Downloading { done, total, .. } => {
                let pct = if *total > 0 {
                    (*done as f32 / *total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some(
                    div()
                        .mt_2()
                        .h(px(4.0))
                        .w_full()
                        .rounded_full()
                        .bg(t.muted)
                        .overflow_hidden()
                        .child(div().h_full().w(relative(pct)).bg(t.primary)),
                )
            }
            _ => None,
        };
        let mut buttons = h_flex().items_center().gap_1().flex_none();
        match &state {
            UpdateState::Available(release) => {
                if update::can_install(release) {
                    let to_install = release.clone();
                    buttons = buttons.child(
                        Button::new("update-install")
                            .primary()
                            .small()
                            .label(tr("install_update"))
                            .on_click(move |_, _, cx| update::install(to_install.clone(), cx)),
                    );
                }
                let (page, skipped) = (release.url.clone(), release.clone());
                buttons = buttons
                    .child(
                        Button::new("update-view")
                            .ghost()
                            .small()
                            .label(tr("view_release"))
                            .on_click(move |_, _, cx| cx.open_url(&page)),
                    )
                    .child(
                        Button::new("update-skip")
                            .ghost()
                            .small()
                            .label(tr("skip_version"))
                            .on_click(move |_, _, cx| update::skip(&skipped, cx)),
                    );
            }
            UpdateState::Downloading { .. } => {
                buttons = buttons.child(
                    Button::new("update-cancel")
                        .ghost()
                        .small()
                        .label(tr("cancel"))
                        .on_click(|_, _, cx| update::cancel_install(cx)),
                );
            }
            UpdateState::ReadyToRestart(_) => {
                buttons = buttons.child(
                    Button::new("update-restart")
                        .primary()
                        .small()
                        .label(tr("restart_now"))
                        .on_click(|_, _, cx| update::restart(cx)),
                );
            }
            _ => {}
        }
        let busy = matches!(
            state,
            UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing(_)
        );
        if !matches!(
            state,
            UpdateState::Downloading { .. }
                | UpdateState::Installing(_)
                | UpdateState::ReadyToRestart(_)
        ) {
            buttons = buttons.child(
                Button::new("update-check")
                    .ghost()
                    .small()
                    .label(tr("check_updates"))
                    .disabled(busy)
                    .on_click(|_, _, cx| update::check_now(cx)),
            );
        }
        v_flex()
            .py_3p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child(tr("version")))
                            .child(div().text_xs().text_color(status_color).child(status)),
                    )
                    .child(buttons),
            )
            .children(progress_bar)
    }

    fn pack_info(id: &str) -> Option<&'static emoji_packs::PackInfo> {
        emoji_packs::PACKS.iter().find(|p| p.id == id)
    }

    fn vendor_pack_row(
        &self,
        vendor: &'static str,
        tabs: &[(&'static str, &'static str)],
        selected_id: &'static str,
        on_tab: impl Fn(&mut Self, &'static str) + 'static + Copy,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let Some(pack) = Self::pack_info(selected_id) else {
            return div().into_any_element();
        };
        let active = emoji_packs::active_id(cx) == Some(selected_id);
        let installed = emoji_packs::is_installed(selected_id);
        let dl = emoji_packs::download_state(selected_id, cx);

        let tab_bar = (!tabs.is_empty()).then(|| {
            let mut bar = Self::segmented_box(cx);
            for &(tab_id, label) in tabs {
                let is_sel = tab_id == selected_id;
                let has_pack = emoji_packs::is_installed(tab_id);
                let text = if has_pack {
                    format!("{label} •")
                } else {
                    label.to_owned()
                };
                bar = bar.child(
                    Button::new(format!("emoji-tab-{tab_id}"))
                        .ghost()
                        .xsmall()
                        .label(text)
                        .selected(is_sel)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            on_tab(this, tab_id);
                            cx.notify();
                        })),
                );
            }
            bar
        });

        let subtitle = match &dl {
            Some(DownloadState::Downloading { done, total }) => {
                let pct = (*done * 100).checked_div(*total).unwrap_or(0);
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(message(
                        "downloading",
                        &[("percent", &pct), ("done", &done), ("total", &total)],
                    ))
            }
            Some(DownloadState::Failed(err)) => div()
                .text_xs()
                .text_color(t.danger)
                .truncate()
                .child(message("download_failed", &[("error", err)])),
            None if active => div()
                .text_xs()
                .text_color(t.primary)
                .truncate()
                .child(format!(
                    "{} · {} · {}",
                    pack.description,
                    pack.license,
                    tr("active")
                )),
            None if installed => div()
                .text_xs()
                .text_color(t.muted_foreground)
                .truncate()
                .child(format!(
                    "{} · {} · {}",
                    pack.description,
                    pack.license,
                    tr("installed")
                )),
            None => div()
                .text_xs()
                .text_color(t.muted_foreground)
                .truncate()
                .child(format!("{} · {}", pack.description, pack.license)),
        };

        let progress_bar = match &dl {
            Some(DownloadState::Downloading { done, total }) => {
                let pct = if *total > 0 {
                    (*done as f32 / *total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some(
                    div()
                        .mt_2()
                        .h(px(4.0))
                        .w_full()
                        .rounded_full()
                        .bg(t.muted)
                        .overflow_hidden()
                        .child(div().h_full().w(relative(pct)).bg(t.primary)),
                )
            }
            _ => None,
        };

        let actions = match dl {
            Some(DownloadState::Downloading { .. }) => {
                Button::new(format!("emoji-cancel-{selected_id}"))
                    .ghost()
                    .small()
                    .label(tr("cancel"))
                    .on_click(move |_, _, cx| emoji_packs::cancel_download(selected_id, cx))
                    .into_any_element()
            }
            _ if installed => h_flex()
                .items_center()
                .gap_1()
                .when(!active, |row| {
                    row.child(
                        Button::new(format!("emoji-use-{selected_id}"))
                            .ghost()
                            .small()
                            .label(tr("use"))
                            .on_click(move |_, _, cx| emoji_packs::select(Some(selected_id), cx)),
                    )
                })
                .child(
                    Button::new(format!("emoji-remove-{selected_id}"))
                        .ghost()
                        .small()
                        .icon(IconName::Trash)
                        .tooltip(tr("remove_pack"))
                        .on_click(move |_, _, cx| emoji_packs::remove(selected_id, cx)),
                )
                .into_any_element(),
            Some(DownloadState::Failed(_)) | None => {
                Button::new(format!("emoji-download-{selected_id}"))
                    .ghost()
                    .small()
                    .label(if dl.is_some() {
                        tr("retry")
                    } else {
                        tr("download")
                    })
                    .on_click(move |_, _, cx| emoji_packs::start_download(selected_id, cx))
                    .into_any_element()
            }
        };

        v_flex()
            .py_3p5()
            .gap_1p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().text_sm().font_medium().child(vendor))
                    .children(tab_bar),
            )
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(div().flex_1().min_w(px(0.0)).child(subtitle))
                    .child(actions),
            )
            .children(progress_bar)
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        let dark = cx.theme().is_dark();
        let blink = cx.try_global::<CaretBlink>().is_none_or(|b| b.0);
        let smooth_caret = cx.try_global::<SmoothCaret>().is_none_or(|s| s.0);
        let auto_space = cx.try_global::<AutoSpace>().is_none_or(|a| a.0);

        let smart_delete = cx.try_global::<SmartDelete>().is_none_or(|a| a.0);
        let typewriter_mode = cx.try_global::<TypewriterMode>().is_some_and(|t| t.0);
        let typewriter_dim = cx
            .try_global::<TypewriterDim>()
            .copied()
            .unwrap_or_default();
        let outline_scroll = cx
            .try_global::<OutlineScroll>()
            .map_or_else(OutlineScrollStyle::default, |s| s.0);
        let t = cx.theme();
        let hover = t.list_hover;
        let selected_bg = t.sidebar_accent;
        let sidebar_fg = t.sidebar_foreground;
        let border = t.border;
        let muted = t.muted_foreground;
        let fg = t.foreground;
        let danger = t.danger;
        let radius = t.radius;

        let language_control =
            Self::segmented_box(cx).children(Language::ALL.into_iter().map(|language| {
                Button::new(format!("language-{}", language.code()))
                    .ghost()
                    .xsmall()
                    .label(language.label())
                    .selected(i18n::selected(cx) == language)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.language_error = i18n::select(language, cx)
                            .err()
                            .map(|error| error.to_string());
                        cx.notify();
                    }))
            }));

        let mode_button = |id: &'static str, label: &'static str, mode: ThemeMode| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected((mode == ThemeMode::Dark) == dark)
                .on_click(move |_, window, cx| {
                    Theme::change(mode, Some(window), cx);
                })
        };

        let theme_control = Self::segmented_box(cx)
            .child(mode_button("theme-light", tr("light"), ThemeMode::Light))
            .child(mode_button("theme-dark", tr("dark"), ThemeMode::Dark));

        let blink_control = Switch::new("caret-blink")
            .checked(blink)
            .accessibility_label(tr("cursor_blink"))
            .on_click(|checked, _, cx| {
                cx.set_global(CaretBlink(*checked));
                cx.refresh_windows();
            });

        let smooth_caret_control = Switch::new("smooth-caret")
            .checked(smooth_caret)
            .accessibility_label(tr("smooth_caret"))
            .on_click(|checked, _, cx| {
                set_smooth_caret(*checked, cx);
            });

        let auto_space_control = Switch::new("auto-space")
            .checked(auto_space)
            .accessibility_label(tr("auto_space"))
            .on_click(|checked, _, cx| {
                set_auto_space(*checked, cx);
            });

        let smart_delete_control = Switch::new("smart-delete")
            .checked(smart_delete)
            .accessibility_label(tr("smart_delete"))
            .on_click(|checked, _, cx| {
                set_smart_delete(*checked, cx);
            });

        let typewriter_mode_control = Switch::new("typewriter-mode")
            .checked(typewriter_mode)
            .accessibility_label(tr("typewriter_mode"))
            .on_click(|checked, _, cx| {
                set_typewriter_mode(*checked, cx);
            });

        let typewriter_dim_control = Switch::new("typewriter-dim")
            .checked(typewriter_dim.enabled)
            .accessibility_label(tr("typewriter_dim"))
            .on_click(|checked, _, cx| {
                set_typewriter_dim(*checked, cx);
            });

        let typewriter_dim_divider_control = Switch::new("typewriter-dim-divider")
            .checked(typewriter_dim.divider)
            .accessibility_label(tr("typewriter_dim_divider"))
            .on_click(|checked, _, cx| {
                set_typewriter_dim_divider(*checked, cx);
            });

        let outline_scroll_control =
            Self::segmented_box(cx).children(OutlineScrollStyle::ALL.into_iter().map(|style| {
                let label = tr(match style {
                    OutlineScrollStyle::Smart => "outline_scroll_smart",
                    OutlineScrollStyle::Full => "outline_scroll_full",
                    OutlineScrollStyle::Instant => "outline_scroll_instant",
                });
                Button::new(format!("outline-scroll-{}", style.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(outline_scroll == style)
                    .on_click(move |_, _, cx| {
                        set_outline_scroll(style, cx);
                    })
            }));

        let typing_sound = sound::settings(cx);
        let typing_sound_switch = Switch::new("typing-sound")
            .checked(typing_sound.enabled)
            .accessibility_label(tr("typing_sound"))
            .on_click(|checked, _, cx| {
                set_typing_sound_enabled(*checked, cx);
            });
        let pet_settings = crate::pet::settings(cx);
        let show_pet_switch = Switch::new("show-pet")
            .checked(pet_settings.enabled)
            .accessibility_label(tr("show_pet"))
            .on_click(|checked, _, cx| {
                set_show_pet(*checked, cx);
            });
        let pet_roam_switch = Switch::new("pet-roam-blocks")
            .checked(pet_settings.roam_blocks)
            .accessibility_label(tr("pet_roam_blocks"))
            .on_click(|checked, _, cx| {
                set_pet_roam_blocks(*checked, cx);
            });
        let pet_roster_control = Self::segmented_box(cx).children(
            diana_core::pet::PetSpecies::ALL.into_iter().map(|species| {
                let label = tr(match species {
                    diana_core::pet::PetSpecies::Gemini => "pet_gemini",
                    diana_core::pet::PetSpecies::Claude => "pet_claude",
                    diana_core::pet::PetSpecies::Whale => "pet_whale",
                    diana_core::pet::PetSpecies::Gpt => "pet_gpt",
                    diana_core::pet::PetSpecies::Roxy => "pet_roxy",
                    diana_core::pet::PetSpecies::Eris => "pet_eris",
                    diana_core::pet::PetSpecies::Sylphy => "pet_sylphy",
                });
                let active = pet_settings.species.contains(&species);
                Button::new(format!("pet-species-{}", species.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(active)
                    .on_click(move |_, _, cx| toggle_pet_species(species, cx))
            }),
        );
        let pet_style_control = Self::segmented_box(cx).children(
            diana_core::pet::PetStyle::ALL.into_iter().map(|style| {
                let label = tr(match style {
                    diana_core::pet::PetStyle::Mascot => "pet_style_mascot",
                    diana_core::pet::PetStyle::Chibi => "pet_style_chibi",
                });
                Button::new(format!("pet-style-{}", style.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(pet_settings.style == style)
                    .on_click(move |_, _, cx| set_pet_style(style, cx))
            }),
        );
        let pet_prop_control = Self::segmented_box(cx).children(
            diana_core::pet::HabitatPropMode::ALL
                .into_iter()
                .map(|mode| {
                    let label = tr(match mode {
                        diana_core::pet::HabitatPropMode::Auto => "pet_prop_auto",
                        diana_core::pet::HabitatPropMode::Off => "pet_prop_off",
                        diana_core::pet::HabitatPropMode::Coffee => "pet_prop_coffee",
                        diana_core::pet::HabitatPropMode::Books => "pet_prop_books",
                        diana_core::pet::HabitatPropMode::Plant => "pet_prop_plant",
                        diana_core::pet::HabitatPropMode::Lamp => "pet_prop_lamp",
                    });
                    Button::new(format!("pet-prop-{}", mode.id()))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .selected(pet_settings.prop_mode == mode)
                        .on_click(move |_, _, cx| set_pet_prop_mode(mode, cx))
                }),
        );
        let typing_sound_profile_control =
            Self::segmented_box(cx).children(SoundProfile::ALL.iter().copied().map(|profile| {
                let label = tr(match profile {
                    SoundProfile::Mechanical => "typing_sound_mechanical",
                });
                Button::new(format!("typing-sound-profile-{}", profile.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(typing_sound.profile == profile)
                    .on_click(move |_, _, cx| set_typing_sound_profile(profile, cx))
            }));

        let speed = scroll_speed(cx);
        let lh = line_height(cx);
        let typo = editor_typography(cx);

        let font_control =
            Self::segmented_box(cx).children(EditorFont::ALL.iter().copied().map(|font| {
                let label = tr(match font {
                    EditorFont::Sans => "font_sans",
                    EditorFont::Serif => "font_serif",
                    EditorFont::Mono => "font_mono",
                    EditorFont::Custom => "font_custom",
                });
                Button::new(format!("editor-font-{}", font.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(typo.font == font)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set_editor_font(font, cx);
                        if font != EditorFont::Custom
                            && matches!(
                                this.font_picker,
                                Some(
                                    FontPickerTarget::BodyPrimary | FontPickerTarget::BodyFallback
                                )
                            )
                        {
                            this.font_picker = None;
                        }
                        cx.notify();
                    }))
            }));

        let width_control =
            Self::segmented_box(cx).children(EditorWidth::ALL.iter().copied().map(|width| {
                let label = tr(match width {
                    EditorWidth::Narrow => "width_narrow",
                    EditorWidth::Normal => "width_normal",
                    EditorWidth::Wide => "width_wide",
                    EditorWidth::Full => "width_full",
                });
                Button::new(format!("editor-width-{}", width.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(typo.width == width)
                    .on_click(move |_, _, cx| set_editor_width(width, cx))
            }));

        let stepper = |minus_id: &'static str,
                       plus_id: &'static str,
                       value_label: String,
                       on_minus: fn(&mut App),
                       on_plus: fn(&mut App),
                       cx: &App| {
            Self::segmented_box(cx)
                .child(
                    Button::new(minus_id)
                        .ghost()
                        .xsmall()
                        .icon(IconName::Minus)
                        .on_click(move |_, _, cx| on_minus(cx)),
                )
                .child(div().w(px(50.0)).text_xs().text_center().child(value_label))
                .child(
                    Button::new(plus_id)
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .on_click(move |_, _, cx| on_plus(cx)),
                )
        };

        let speed_control = stepper(
            "scroll-slower",
            "scroll-faster",
            format!("{}%", (speed * 100.0).round()),
            |cx| set_scroll_speed(scroll_speed(cx) - SCROLL_SPEED_STEP, cx),
            |cx| set_scroll_speed(scroll_speed(cx) + SCROLL_SPEED_STEP, cx),
            cx,
        );
        let typewriter_dim_opacity_control = stepper(
            "typewriter-dim-less",
            "typewriter-dim-more",
            format!("{}%", (typewriter_dim.dim_opacity * 100.0).round()),
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .dim_opacity;
                set_typewriter_dim_opacity(cur - FOCUS_DIM_OPACITY_STEP, cx);
            },
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .dim_opacity;
                set_typewriter_dim_opacity(cur + FOCUS_DIM_OPACITY_STEP, cx);
            },
            cx,
        );
        let typewriter_dim_shade_control = stepper(
            "typewriter-shade-less",
            "typewriter-shade-more",
            format!("{}%", (typewriter_dim.shade_opacity * 100.0).round()),
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .shade_opacity;
                set_typewriter_dim_shade(cur - FOCUS_SHADE_OPACITY_STEP, cx);
            },
            |cx| {
                let cur = cx
                    .try_global::<TypewriterDim>()
                    .copied()
                    .unwrap_or_default()
                    .shade_opacity;
                set_typewriter_dim_shade(cur + FOCUS_SHADE_OPACITY_STEP, cx);
            },
            cx,
        );
        let typing_sound_volume_control = h_flex()
            .gap_2()
            .items_center()
            .child(stepper(
                "typing-sound-quieter",
                "typing-sound-louder",
                format!("{}%", (typing_sound.volume * 100.0).round()),
                |cx| set_typing_sound_volume(sound::settings(cx).volume - VOLUME_STEP, cx),
                |cx| set_typing_sound_volume(sound::settings(cx).volume + VOLUME_STEP, cx),
                cx,
            ))
            .child(
                Button::new("typing-sound-preview")
                    .ghost()
                    .xsmall()
                    .label(tr("typing_sound_preview"))
                    .on_click(|_, _, cx| {
                        let s = sound::settings(cx);
                        sound::play_preview(
                            s.profile,
                            s.volume,
                            crate::editor::TypeSoundKind::Enter,
                        );
                    }),
            );
        let font_size_control = stepper(
            "font-size-smaller",
            "font-size-larger",
            format!("{}px", typo.font_size.round() as i32),
            |cx| set_font_size(font_size(cx) - FONT_SIZE_STEP, cx),
            |cx| set_font_size(font_size(cx) + FONT_SIZE_STEP, cx),
            cx,
        );
        let line_height_control = stepper(
            "line-height-tighter",
            "line-height-looser",
            format!("{lh:.2}"),
            |cx| set_line_height(line_height(cx) - LINE_HEIGHT_STEP, cx),
            |cx| set_line_height(line_height(cx) + LINE_HEIGHT_STEP, cx),
            cx,
        );
        let para_spacing_control = stepper(
            "para-spacing-less",
            "para-spacing-more",
            format!("{}px", typo.rhythm.paragraph_spacing.round() as i32),
            |cx| {
                set_paragraph_spacing(
                    typography(cx).paragraph_spacing - PARAGRAPH_SPACING_STEP,
                    cx,
                )
            },
            |cx| {
                set_paragraph_spacing(
                    typography(cx).paragraph_spacing + PARAGRAPH_SPACING_STEP,
                    cx,
                )
            },
            cx,
        );
        let list_spacing_control = stepper(
            "list-spacing-less",
            "list-spacing-more",
            format!("{}px", typo.rhythm.list_item_spacing.round() as i32),
            |cx| {
                set_list_item_spacing(
                    typography(cx).list_item_spacing - LIST_ITEM_SPACING_STEP,
                    cx,
                )
            },
            |cx| {
                set_list_item_spacing(
                    typography(cx).list_item_spacing + LIST_ITEM_SPACING_STEP,
                    cx,
                )
            },
            cx,
        );
        let block_margin_control = stepper(
            "block-margin-less",
            "block-margin-more",
            format!("{}px", typo.rhythm.block_margin.round() as i32),
            |cx| set_block_margin(typography(cx).block_margin - BLOCK_MARGIN_STEP, cx),
            |cx| set_block_margin(typography(cx).block_margin + BLOCK_MARGIN_STEP, cx),
            cx,
        );
        let heading_spacing_control = stepper(
            "heading-spacing-less",
            "heading-spacing-more",
            format!("{:.2}x", typo.rhythm.heading_spacing),
            |cx| set_heading_spacing(typography(cx).heading_spacing - HEADING_SPACING_STEP, cx),
            |cx| set_heading_spacing(typography(cx).heading_spacing + HEADING_SPACING_STEP, cx),
            cx,
        );

        let auto_control = Switch::new("update-auto")
            .checked(update::auto_enabled(cx))
            .accessibility_label(tr("auto_update_accessibility"))
            .on_click(|checked, _, cx| update::set_auto(*checked, cx));

        let active_tab = self.tab;
        let version_label = format!("Diana {}", diana_core::update::Version::current());
        let nav = v_flex()
            .w(px(164.0))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(border.opacity(0.65))
            .px_3()
            .py_4()
            .justify_between()
            .child(
                v_flex()
                    .gap_1()
                    .children(SettingsTab::ALL.iter().copied().map(|tab| {
                        let selected = tab == active_tab;
                        h_flex()
                            .id(format!("settings-nav-{}", tab.id()))
                            .h(px(28.0))
                            .w_full()
                            .px_2()
                            .gap_2()
                            .items_center()
                            .rounded(radius)
                            .cursor_pointer()
                            .text_sm()
                            .text_color(sidebar_fg)
                            .hover(move |d| d.bg(hover))
                            .when(selected, |d| d.bg(selected_bg))
                            .child(Icon::new(tab.icon()).size_3p5())
                            .child(tr(tab.label_key()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab = tab;
                                this.font_picker = None;
                                if tab == SettingsTab::Attachments && !this.unused_scanned {
                                    this.scan_unused_attachments(cx);
                                }
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .pl_2()
                    .text_xs()
                    .text_color(muted.opacity(0.75))
                    .child(version_label),
            );

        let mut content = v_flex()
            .id("settings-body")
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .gap_6()
            .child(
                div()
                    .text_lg()
                    .font_semibold()
                    .child(tr(active_tab.label_key())),
            );

        match active_tab {
            SettingsTab::General => {
                content = content
                    .child(Self::section(
                        None,
                        vec![
                            Self::row(
                                tr("interface_language"),
                                tr("language_hint"),
                                language_control,
                                cx,
                            )
                            .into_any_element(),
                            Self::row(tr("theme"), tr("theme_hint"), theme_control, cx)
                                .into_any_element(),
                        ],
                        cx,
                    ))
                    .children(self.language_error.as_ref().map(|error| {
                        div()
                            .text_xs()
                            .text_color(danger)
                            .child(message("save_settings_failed", &[("error", error)]))
                    }))
                    .child(Self::section(
                        Some(tr("card_data_title")),
                        vec![Self::card_data_row(cx).into_any_element()],
                        cx,
                    ));
            }
            SettingsTab::Editor => {
                let body_font_row = self
                    .body_font_section_row(typo.font, font_control, cx)
                    .into_any_element();
                let code_font_row = self.code_font_section_row(cx).into_any_element();
                content = content
                    .child(Self::section(
                        Some(tr("settings_typography")),
                        vec![
                            body_font_row,
                            code_font_row,
                            Self::row(tr("font_size"), tr("font_size_hint"), font_size_control, cx)
                                .into_any_element(),
                            Self::row(
                                tr("editor_width"),
                                tr("editor_width_hint"),
                                width_control,
                                cx,
                            )
                            .into_any_element(),
                        ],
                        cx,
                    ))
                    .child(Self::section(
                        Some(tr("settings_spacing")),
                        vec![
                            Self::row(
                                tr("line_height"),
                                tr("line_height_hint"),
                                line_height_control,
                                cx,
                            )
                            .into_any_element(),
                            Self::row(
                                tr("paragraph_spacing"),
                                tr("paragraph_spacing_hint"),
                                para_spacing_control,
                                cx,
                            )
                            .into_any_element(),
                            Self::row(
                                tr("block_margin"),
                                tr("block_margin_hint"),
                                block_margin_control,
                                cx,
                            )
                            .into_any_element(),
                            Self::row(
                                tr("heading_spacing"),
                                tr("heading_spacing_hint"),
                                heading_spacing_control,
                                cx,
                            )
                            .into_any_element(),
                        ],
                        cx,
                    ))
                    .child(Self::section(
                        Some(tr("settings_interaction")),
                        {
                            let mut rows = vec![
                                Self::row(
                                    tr("cursor_blink"),
                                    tr("cursor_blink_hint"),
                                    blink_control,
                                    cx,
                                )
                                .into_any_element(),
                                Self::row(
                                    tr("smooth_caret"),
                                    tr("smooth_caret_hint"),
                                    smooth_caret_control,
                                    cx,
                                )
                                .into_any_element(),
                                Self::row(
                                    tr("auto_space"),
                                    tr("auto_space_hint"),
                                    auto_space_control,
                                    cx,
                                )
                                .into_any_element(),
                                Self::row(
                                    tr("smart_delete"),
                                    tr("smart_delete_hint"),
                                    smart_delete_control,
                                    cx,
                                )
                                .into_any_element(),
                                Self::row(
                                    tr("typewriter_mode"),
                                    tr("typewriter_mode_hint"),
                                    typewriter_mode_control,
                                    cx,
                                )
                                .into_any_element(),
                            ];
                            if typewriter_mode {
                                rows.push(
                                    Self::row(
                                        tr("typewriter_dim"),
                                        tr("typewriter_dim_hint"),
                                        typewriter_dim_control,
                                        cx,
                                    )
                                    .into_any_element(),
                                );
                                if typewriter_dim.enabled {
                                    rows.push(
                                        Self::row(
                                            tr("typewriter_dim_opacity"),
                                            tr("typewriter_dim_opacity_hint"),
                                            typewriter_dim_opacity_control,
                                            cx,
                                        )
                                        .into_any_element(),
                                    );
                                    rows.push(
                                        Self::row(
                                            tr("typewriter_dim_shade"),
                                            tr("typewriter_dim_shade_hint"),
                                            typewriter_dim_shade_control,
                                            cx,
                                        )
                                        .into_any_element(),
                                    );
                                    rows.push(
                                        Self::row(
                                            tr("typewriter_dim_divider"),
                                            tr("typewriter_dim_divider_hint"),
                                            typewriter_dim_divider_control,
                                            cx,
                                        )
                                        .into_any_element(),
                                    );
                                }
                            }
                            rows.extend([
                                Self::row(
                                    tr("outline_scroll"),
                                    tr("outline_scroll_hint"),
                                    outline_scroll_control,
                                    cx,
                                )
                                .into_any_element(),
                                Self::block_anim_row(cx).into_any_element(),
                            ]);
                            rows.extend(Self::weather_rows(cx));
                            rows.extend([
                                Self::row(
                                    tr("scroll_speed"),
                                    tr("scroll_speed_hint"),
                                    speed_control,
                                    cx,
                                )
                                .into_any_element(),
                                Self::row(
                                    tr("typing_sound"),
                                    tr("typing_sound_hint"),
                                    typing_sound_switch,
                                    cx,
                                )
                                .into_any_element(),
                            ]);
                            if typing_sound.enabled {
                                rows.push(
                                    Self::row(
                                        tr("typing_sound_profile"),
                                        tr("typing_sound_profile_hint"),
                                        typing_sound_profile_control,
                                        cx,
                                    )
                                    .into_any_element(),
                                );
                                rows.push(
                                    Self::row(
                                        tr("typing_sound_volume"),
                                        tr("typing_sound_volume_hint"),
                                        typing_sound_volume_control,
                                        cx,
                                    )
                                    .into_any_element(),
                                );
                            }
                            rows
                        },
                        cx,
                    ));
            }
            SettingsTab::Rendering => {
                content = content
                    .child(Self::section(
                        Some(tr("list_style")),
                        vec![
                            list_style_previews(typo.rhythm, cx).into_any_element(),
                            Self::row(
                                tr("list_item_spacing"),
                                tr("list_item_spacing_hint"),
                                list_spacing_control,
                                cx,
                            )
                            .into_any_element(),
                        ],
                        cx,
                    ))
                    .child(Self::section(
                        None,
                        vec![Self::highlight_row(dark, lh, cx).into_any_element()],
                        cx,
                    ))
                    .child(Self::section(
                        None,
                        vec![Self::link_card_row(cx).into_any_element()],
                        cx,
                    ));
            }
            SettingsTab::Emoji => {
                let fluent = self
                    .vendor_pack_row(
                        "Microsoft Fluent",
                        &[
                            ("fluent-3d", "3D"),
                            ("fluent-color", tr("color")),
                            ("fluent-flat", tr("flat")),
                        ],
                        self.fluent_tab,
                        |this, id| this.fluent_tab = id,
                        cx,
                    )
                    .into_any_element();
                let google = self
                    .vendor_pack_row(
                        "Google",
                        &[("noto", "Noto"), ("blobmoji", "Blob")],
                        self.google_tab,
                        |this, id| this.google_tab = id,
                        cx,
                    )
                    .into_any_element();
                let twemoji = self
                    .vendor_pack_row("Twitter Twemoji", &[], "twemoji", |_, _| {}, cx)
                    .into_any_element();
                content = content
                    .child(Self::section(
                        None,
                        vec![Self::emoji_preview_row(scale, cx).into_any_element()],
                        cx,
                    ))
                    .child(Self::section(
                        Some(tr("emoji_packs")),
                        vec![fluent, google, twemoji],
                        cx,
                    ));
            }
            SettingsTab::Pets => {
                let t = cx.theme();
                let preview_style = pet_settings.style;
                let preview_scale = 3.0_f32;
                let sprite_w = diana_core::pet::PET_GRID_W as f32 * preview_scale;
                let sprite_h = preview_style.grid_height() as f32 * preview_scale;
                let preview_cards = h_flex().flex_wrap().gap_2().children(
                    diana_core::pet::PetSpecies::ALL.into_iter().map(|species| {
                        let active =
                            pet_settings.enabled && pet_settings.species.contains(&species);
                        let label = tr(match species {
                            diana_core::pet::PetSpecies::Gemini => "pet_gemini",
                            diana_core::pet::PetSpecies::Claude => "pet_claude",
                            diana_core::pet::PetSpecies::Whale => "pet_whale",
                            diana_core::pet::PetSpecies::Gpt => "pet_gpt",
                            diana_core::pet::PetSpecies::Roxy => "pet_roxy",
                            diana_core::pet::PetSpecies::Eris => "pet_eris",
                            diana_core::pet::PetSpecies::Sylphy => "pet_sylphy",
                        });
                        v_flex()
                            .id(format!("pet-preview-card-{}", species.id()))
                            .flex_1()
                            .min_w(px(86.0))
                            .items_center()
                            .gap_1p5()
                            .py_3()
                            .px_2()
                            .rounded(t.radius)
                            .border_1()
                            .border_color(if active { t.primary } else { t.border })
                            .bg(if active { t.secondary } else { t.background })
                            .when(!active, |d| d.opacity(0.45))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| toggle_pet_species(species, cx))
                            .child(
                                div()
                                    .w(px(sprite_w))
                                    .h(px(48.0))
                                    .flex()
                                    .items_end()
                                    .justify_center()
                                    .child(
                                        gpui::canvas(
                                            |bounds, _, _| bounds,
                                            move |bounds, _, window, _| {
                                                crate::pet::paint_preview(
                                                    species,
                                                    preview_style,
                                                    dark,
                                                    preview_scale,
                                                    bounds.origin,
                                                    window,
                                                );
                                            },
                                        )
                                        .w(px(sprite_w))
                                        .h(px(sprite_h)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if active {
                                        t.foreground
                                    } else {
                                        t.muted_foreground
                                    })
                                    .child(label),
                            )
                    }),
                );

                let preview_row = v_flex()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .child(preview_cards)
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("pet_preview_hint")),
                    )
                    .into_any_element();

                let mut main_rows = vec![
                    preview_row,
                    Self::row(tr("show_pet"), tr("show_pet_hint"), show_pet_switch, cx)
                        .into_any_element(),
                ];
                if pet_settings.enabled {
                    main_rows.push(
                        Self::row(tr("pet_style"), tr("pet_style_hint"), pet_style_control, cx)
                            .into_any_element(),
                    );
                    main_rows.push(
                        Self::row(
                            tr("pet_roam_blocks"),
                            tr("pet_roam_blocks_hint"),
                            pet_roam_switch,
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                content = content.child(Self::section(None, main_rows, cx));
                if pet_settings.enabled {
                    content = content.child(Self::section(
                        Some(tr("pet_section_companions")),
                        vec![
                            Self::row(
                                tr("pet_roster"),
                                tr("pet_roster_hint"),
                                pet_roster_control,
                                cx,
                            )
                            .into_any_element(),
                            Self::row(tr("pet_prop"), tr("pet_prop_hint"), pet_prop_control, cx)
                                .into_any_element(),
                        ],
                        cx,
                    ));
                }
            }
            SettingsTab::Attachments => {
                content = content.child(Self::section(
                    None,
                    vec![self.render_attachments_section(cx).into_any_element()],
                    cx,
                ));
            }
            SettingsTab::About => {
                content = content.child(Self::section(
                    None,
                    vec![
                        Self::version_row(cx).into_any_element(),
                        Self::row(tr("auto_update"), tr("auto_update_hint"), auto_control, cx)
                            .into_any_element(),
                    ],
                    cx,
                ));
            }
        }

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(fg)
            .child(TitleBar::new().child(div().text_sm().font_medium().child(tr("settings"))))
            .child(h_flex().flex_1().min_h(px(0.0)).child(nav).child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn dark_theme_uses_layered_charcoal_surfaces(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install_themes(cx);

            // Light mode keeps softened near-black text.
            Theme::change(ThemeMode::Light, None, cx);
            assert!(cx.theme().foreground.l > 0.15 && cx.theme().foreground.l < 0.25);

            // Dark mode lifts surfaces off pitch black with sidebar < background < popover.
            Theme::change(ThemeMode::Dark, None, cx);
            let t = cx.theme();
            assert!(t.background.l > 0.11 && t.background.l < 0.18);
            assert!(t.sidebar.l < t.background.l);
            assert!(t.popover.l > t.background.l);
            assert!(t.border.l > t.background.l);
            assert!(t.foreground.l > 0.80 && t.foreground.l < 0.90);
        });
    }

    #[test]
    fn resolved_fonts_dedupes_sorts_and_skips_hidden_platform_entries() {
        let resolved = ResolvedFonts::from_names(vec![
            ".AppleSystemUIFont".into(),
            "@SimSun".into(),
            "  ".into(),
            "Inter".into(),
            "inter".into(),
            "LXGW WenKai Lite".into(),
            "Cascadia Mono".into(),
        ]);
        let names: Vec<&str> = resolved.installed.iter().map(|s| s.as_ref()).collect();
        assert_eq!(names, ["Cascadia Mono", "Inter", "LXGW WenKai Lite"]);
        assert_eq!(resolved.resolve_name("INTER").as_deref(), Some("Inter"));
        assert_eq!(resolved.resolve_name("MissingFont"), None);
    }

    #[gpui::test]
    fn custom_body_and_code_fonts_apply_primary_fallback_and_graceful_degradation(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            cx.set_global(ResolvedFonts::from_names(vec![
                "Inter".into(),
                "LXGW WenKai Lite".into(),
                "JetBrains Mono".into(),
                "Cascadia Mono".into(),
                "Microsoft YaHei".into(),
            ]));
            cx.set_global(EditorTypography {
                font: EditorFont::Custom,
                ..EditorTypography::default()
            });
            cx.set_global(CustomFonts {
                body_primary: Some("inter".into()),
                body_fallback: Some("LXGW WenKai Lite".into()),
                code_primary: Some("cascadia mono".into()),
                code_fallback: Some("Microsoft YaHei".into()),
            });

            let body = editor_body_font(cx).expect("custom body font should resolve");
            assert_eq!(body.family.as_ref(), "Inter");
            assert_eq!(
                body.fallbacks.as_ref().map(|f| f.fallback_list()),
                Some(&["LXGW WenKai Lite".to_owned()][..])
            );

            let code = editor_code_font(cx);
            assert_eq!(code.family.as_ref(), "Cascadia Mono");
            assert_eq!(
                code.fallbacks.as_ref().map(|f| f.fallback_list()),
                Some(&["Microsoft YaHei".to_owned()][..])
            );

            // Missing primary falls back cleanly: body to fallback font, code to bundled JetBrains Mono.
            cx.set_global(CustomFonts {
                body_primary: Some("NoSuchFont".into()),
                body_fallback: Some("LXGW WenKai Lite".into()),
                code_primary: Some("NoSuchMono".into()),
                code_fallback: Some("Microsoft YaHei".into()),
            });
            let degraded_body = editor_body_font(cx).expect("should fall back to body_fallback");
            assert_eq!(degraded_body.family.as_ref(), "LXGW WenKai Lite");
            assert!(degraded_body.fallbacks.is_none());

            let degraded_code = editor_code_font(cx);
            assert_eq!(degraded_code.family.as_ref(), default_mono_font_family());
            assert_eq!(
                degraded_code.fallbacks.as_ref().map(|f| f.fallback_list()),
                Some(&["Microsoft YaHei".to_owned()][..])
            );
        });
    }
}
