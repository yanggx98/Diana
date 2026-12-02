//! The settings window: a window of its own, opened from the sidebar.

use std::borrow::Cow;
use std::rc::Rc;

use crate::i18n::{self, Language, message, tr};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Global, IntoElement, Render, Window,
    WindowBounds, WindowOptions, div, img, prelude::*, px, relative, size,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, Theme, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ThemeMode,
    v_flex,
};

use crate::config::{self, Config};
use crate::editor::{
    CaretBlink, HighlightColor, HighlightPreview, HighlightStyle, Typography,
    default_mono_font_family,
};
use crate::emoji_packs::{self, DownloadState};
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
}

impl EditorFont {
    pub const ALL: &'static [Self] = &[Self::Sans, Self::Serif, Self::Mono];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Sans => "sans",
            Self::Serif => "serif",
            Self::Mono => "mono",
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
            Self::Sans => &[],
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
            Self::Sans => None,
            Self::Serif => Some("LXGW WenKai Lite"),
            Self::Mono => Some(if cfg!(target_os = "windows") {
                "NSimSun"
            } else {
                default_mono_font_family()
            }),
        }
    }
}

/// Cached concrete font families resolved from the host's installed fonts at start-up.
#[derive(Clone, Debug, Default)]
struct ResolvedFonts {
    serif: Option<gpui::SharedString>,
    mono: Option<gpui::SharedString>,
}

impl Global for ResolvedFonts {}

impl ResolvedFonts {
    fn detect(cx: &App) -> Self {
        let installed = cx.text_system().all_font_names();
        let pick = |preset: EditorFont| -> Option<gpui::SharedString> {
            preset
                .candidates()
                .iter()
                .find_map(|candidate| {
                    installed
                        .iter()
                        .find(|name| name.eq_ignore_ascii_case(candidate))
                        .cloned()
                })
                .map(gpui::SharedString::from)
                .or_else(|| preset.fallback_family().map(gpui::SharedString::from))
        };
        Self {
            serif: pick(EditorFont::Serif),
            mono: pick(EditorFont::Mono),
        }
    }
}

/// Concrete font family to apply to the Live editor for the active [`EditorFont`] preset.
pub fn editor_font_family(cx: &App) -> Option<gpui::SharedString> {
    let preset = editor_font(cx);
    if preset == EditorFont::Sans {
        return None;
    }
    if let Some(resolved) = cx.try_global::<ResolvedFonts>() {
        return match preset {
            EditorFont::Sans => None,
            EditorFont::Serif => resolved.serif.clone(),
            EditorFont::Mono => resolved.mono.clone(),
        };
    }
    preset.fallback_family().map(gpui::SharedString::from)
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
            block_margin,
            heading_spacing,
        },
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

        theme.mode
    });
    Theme::change(mode, None, cx);
}

/// Applies a new scroll speed and remembers it.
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
        |_, cx| cx.new(|cx| SettingsView::new(cx)),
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
    Highlight,
    Emoji,
    About,
}

impl SettingsTab {
    const ALL: &'static [Self] = &[
        Self::General,
        Self::Editor,
        Self::Highlight,
        Self::Emoji,
        Self::About,
    ];

    const fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Editor => "editor",
            Self::Highlight => "highlight",
            Self::Emoji => "emoji",
            Self::About => "about",
        }
    }

    const fn label_key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Editor => "editor",
            Self::Highlight => "highlight",
            Self::Emoji => "emoji",
            Self::About => "about",
        }
    }

    const fn icon(self) -> IconName {
        match self {
            Self::General => IconName::Settings,
            Self::Editor => IconName::FileText,
            Self::Highlight => IconName::Highlighter,
            Self::Emoji => IconName::Sticker,
            Self::About => IconName::Info,
        }
    }
}

struct SettingsView {
    tab: SettingsTab,
    language_error: Option<String>,
    fluent_tab: &'static str,
    google_tab: &'static str,
}

impl SettingsView {
    fn new(cx: &App) -> Self {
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
        Self {
            tab: SettingsTab::General,
            language_error: None,
            fluent_tab,
            google_tab,
        }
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

    fn emoji_preview_row(cx: &App) -> impl IntoElement {
        let active = emoji_packs::active_id(cx);
        let mut preview = h_flex().items_center().gap_2p5();
        for sample in ["😀", "🚀", "📚", "🎉"] {
            preview = preview.child(match emoji_packs::image_for(sample, cx) {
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        let blink = cx.try_global::<CaretBlink>().is_none_or(|b| b.0);
        let t = cx.theme();
        let hover = t.list_hover;
        let border = t.border;
        let muted = t.muted_foreground;
        let fg = t.foreground;
        let primary = t.primary;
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

        let speed = scroll_speed(cx);
        let lh = line_height(cx);
        let typo = editor_typography(cx);

        let font_control =
            Self::segmented_box(cx).children(EditorFont::ALL.iter().copied().map(|font| {
                let label = tr(match font {
                    EditorFont::Sans => "font_sans",
                    EditorFont::Serif => "font_serif",
                    EditorFont::Mono => "font_mono",
                });
                Button::new(format!("editor-font-{}", font.id()))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(typo.font == font)
                    .on_click(move |_, _, cx| set_editor_font(font, cx))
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
                            .relative()
                            .h(px(30.0))
                            .pl_3()
                            .pr_2()
                            .gap_2()
                            .items_center()
                            .rounded(radius)
                            .cursor_pointer()
                            .text_sm()
                            .text_color(if selected { fg } else { muted })
                            .when(selected, |d| d.font_medium())
                            .hover(move |d| d.bg(hover).text_color(fg))
                            .when(selected, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top(px(6.0))
                                        .bottom(px(6.0))
                                        .w(px(2.5))
                                        .rounded_full()
                                        .bg(primary),
                                )
                            })
                            .child(Icon::new(tab.icon()).size_3p5())
                            .child(tr(tab.label_key()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab = tab;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .pl_3()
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
                    }));
            }
            SettingsTab::Editor => {
                content = content
                    .child(Self::section(
                        Some(tr("settings_typography")),
                        vec![
                            Self::row(tr("font_family"), tr("font_family_hint"), font_control, cx)
                                .into_any_element(),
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
                                tr("list_item_spacing"),
                                tr("list_item_spacing_hint"),
                                list_spacing_control,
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
                        vec![
                            Self::row(
                                tr("cursor_blink"),
                                tr("cursor_blink_hint"),
                                blink_control,
                                cx,
                            )
                            .into_any_element(),
                            Self::row(
                                tr("scroll_speed"),
                                tr("scroll_speed_hint"),
                                speed_control,
                                cx,
                            )
                            .into_any_element(),
                        ],
                        cx,
                    ));
            }
            SettingsTab::Highlight => {
                content = content.child(Self::section(
                    None,
                    vec![Self::highlight_row(dark, lh, cx).into_any_element()],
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
                        vec![Self::emoji_preview_row(cx).into_any_element()],
                        cx,
                    ))
                    .child(Self::section(
                        Some(tr("emoji_packs")),
                        vec![fluent, google, twemoji],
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
}
