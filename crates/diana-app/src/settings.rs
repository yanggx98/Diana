//! The settings window: a window of its own, opened from the sidebar.

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Global, IntoElement, Render, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Selectable, Sizable, StyledExt, Theme, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ThemeMode,
    v_flex,
};

use crate::config::{self, Config};
use crate::editor::CaretBlink;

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

/// Loads the saved settings into their globals.
pub fn init(cx: &mut App) {
    let saved = Config::load().scroll_speed.unwrap_or(1.0);
    cx.set_global(ScrollSpeed(saved.clamp(SCROLL_SPEED_MIN, SCROLL_SPEED_MAX)));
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
    let bounds = Bounds::centered(None, size(px(520.0), px(420.0)), cx);
    let opened = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..TitleBar::window_options()
        },
        cx,
        |_, cx| cx.new(|_| SettingsView),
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

struct SettingsView;

impl SettingsView {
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
            .gap_4()
            .py_3()
            .border_b_1()
            .border_color(t.border)
            .child(
                v_flex()
                    .child(div().text_sm().font_medium().child(title))
                    .child(div().text_xs().text_color(t.muted_foreground).child(hint)),
            )
            .child(control)
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        let blink = cx.try_global::<CaretBlink>().is_none_or(|b| b.0);
        let mode_button = |id: &'static str, label: &'static str, mode: ThemeMode| {
            Button::new(id)
                .ghost()
                .small()
                .label(label)
                .selected((mode == ThemeMode::Dark) == dark)
                .on_click(move |_, window, cx| {
                    Theme::change(mode, Some(window), cx);
                    cx.refresh_windows();
                })
        };

        let theme_control = h_flex()
            .p_0p5()
            .gap_0p5()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .child(mode_button("theme-light", "Light", ThemeMode::Light))
            .child(mode_button("theme-dark", "Dark", ThemeMode::Dark));
        let blink_control = Switch::new("caret-blink")
            .checked(blink)
            .accessibility_label("Blinking cursor")
            .on_click(|checked, _, cx| {
                cx.set_global(CaretBlink(*checked));
                cx.refresh_windows();
            });

        let speed = scroll_speed(cx);
        let speed_button = |id: &'static str, icon: IconName, change: f32| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .on_click(move |_, _, cx| set_scroll_speed(scroll_speed(cx) + change, cx))
        };
        let speed_control = h_flex()
            .items_center()
            .gap_1()
            .child(speed_button(
                "scroll-slower",
                IconName::Minus,
                -SCROLL_SPEED_STEP,
            ))
            .child(
                div()
                    .w(px(48.0))
                    .text_sm()
                    .text_center()
                    .child(format!("{}%", (speed * 100.0).round())),
            )
            .child(speed_button(
                "scroll-faster",
                IconName::Plus,
                SCROLL_SPEED_STEP,
            ));

        let t = cx.theme();
        v_flex()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .child(TitleBar::new().child(div().text_sm().font_medium().child("Settings")))
            .child(
                v_flex()
                    .px_6()
                    .pt_4()
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child("Appearance"),
                    )
                    .child(Self::row(
                        "Theme",
                        "Light or dark colors.",
                        theme_control,
                        cx,
                    ))
                    .child(
                        div()
                            .pt_4()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child("Editor"),
                    )
                    .child(Self::row(
                        "Blinking cursor",
                        "Blink the text cursor while editing.",
                        blink_control,
                        cx,
                    ))
                    .child(Self::row(
                        "Scroll speed",
                        "How far one mouse wheel step scrolls a note.",
                        speed_control,
                        cx,
                    )),
            )
    }
}
