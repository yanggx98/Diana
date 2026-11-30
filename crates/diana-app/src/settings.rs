//! The settings window: a window of its own, opened from the sidebar.

use crate::i18n::{self, Language, message, tr};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Global, IntoElement, Render, Window,
    WindowBounds, WindowOptions, div, img, prelude::*, px, relative, size,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, Sizable, StyledExt, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    v_flex,
};

use crate::config::{self, Config};
use crate::editor::CaretBlink;
use crate::emoji_packs::{self, DownloadState};
use crate::theme::{self, AccentColor, AppearanceMode, ColorStyle, ColorTheme};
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
    let bounds = Bounds::centered(None, size(px(560.0), px(580.0)), cx);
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

struct SettingsView {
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
            language_error: None,
            fluent_tab,
            google_tab,
        }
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

    fn emoji_preview_row(cx: &App) -> impl IntoElement {
        let t = cx.theme();
        let active = emoji_packs::active_id(cx);
        let mut preview = h_flex().items_center().gap_1p5();
        for sample in ["😀", "🚀", "📚", "🎉"] {
            preview = preview.child(match emoji_packs::image_for(sample, cx) {
                Some(image) => img(image).size(px(16.0)).into_any_element(),
                None => div().text_sm().child(sample).into_any_element(),
            });
        }

        let mut control = h_flex()
            .flex_wrap()
            .p_0p5()
            .gap_0p5()
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .child(
                Button::new("emoji-source-system")
                    .ghost()
                    .small()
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
                control = control.child(
                    Button::new(format!("emoji-source-{id}"))
                        .ghost()
                        .small()
                        .label(short)
                        .selected(active == Some(id))
                        .on_click(move |_, _, cx| emoji_packs::select(Some(id), cx)),
                );
            }
        }

        h_flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py_3()
            .border_b_1()
            .border_color(t.border)
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().font_medium().child(tr("active_style")))
                    .child(preview),
            )
            .child(control)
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
            .py_3()
            .border_b_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        v_flex()
                            .min_w(px(0.0))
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
            let mut bar = h_flex()
                .p_0p5()
                .gap_0p5()
                .rounded(t.radius)
                .border_1()
                .border_color(t.border);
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
                        .small()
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
            .py_3()
            .border_b_1()
            .border_color(t.border)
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
        let appearance = theme::current(cx);
        let dark = appearance.mode.is_dark();
        let blink = cx.try_global::<CaretBlink>().is_none_or(|b| b.0);
        let language_control =
            h_flex()
                .gap_1()
                .flex_none()
                .children(Language::ALL.into_iter().map(|language| {
                    Button::new(format!("language-{}", language.code()))
                        .ghost()
                        .small()
                        .label(language.label())
                        .selected(i18n::selected(cx) == language)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.language_error = i18n::select(language, cx)
                                .err()
                                .map(|error| error.to_string());
                            cx.notify();
                        }))
                }));
        let mode_button = |id: &'static str, label: &'static str, mode: AppearanceMode| {
            Button::new(id)
                .ghost()
                .small()
                .label(label)
                .selected(appearance.mode == mode)
                .on_click(move |_, _, cx| theme::set_mode(mode, cx))
        };

        let theme_control = h_flex()
            .p_0p5()
            .gap_0p5()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .child(mode_button(
                "theme-light",
                tr("light"),
                AppearanceMode::Light,
            ))
            .child(mode_button("theme-dark", tr("dark"), AppearanceMode::Dark));

        let style_button = |id: &'static str, label: &'static str, style: ColorStyle| {
            Button::new(id)
                .ghost()
                .small()
                .label(label)
                .selected(appearance.style == style)
                .on_click(move |_, _, cx| theme::set_style(style, cx))
        };
        let color_style_control = h_flex()
            .p_0p5()
            .gap_0p5()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .child(style_button(
                "color-style-plain",
                tr("color_style_plain"),
                ColorStyle::Plain,
            ))
            .child(style_button(
                "color-style-colorful",
                tr("color_style_colorful"),
                ColorStyle::Colorful,
            ));

        let colorful_rows = appearance.is_colorful().then(|| {
            let t = cx.theme();
            let border = t.border;
            let primary = t.primary;
            let radius = t.radius;
            let muted = t.muted;
            let muted_fg = t.muted_foreground;

            let theme_picker = h_flex().flex_wrap().gap_1p5().pt_2().children(
                ColorTheme::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(idx, preset)| {
                        let selected = appearance.theme == preset;
                        let [sw_bg, sw_side, sw_acc] = preset.preview_swatches(dark);
                        h_flex()
                            .id(("color-theme", idx))
                            .items_center()
                            .gap_1p5()
                            .px_2p5()
                            .py_1()
                            .rounded(radius)
                            .border_1()
                            .border_color(if selected { primary } else { border })
                            .when(selected, |el| el.bg(muted))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| theme::set_theme(preset, cx))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .size(px(10.0))
                                            .rounded_full()
                                            .bg(sw_bg)
                                            .border_1()
                                            .border_color(border),
                                    )
                                    .child(
                                        div()
                                            .size(px(10.0))
                                            .rounded_full()
                                            .bg(sw_side)
                                            .border_1()
                                            .border_color(border),
                                    )
                                    .child(div().size(px(10.0)).rounded_full().bg(sw_acc)),
                            )
                            .child(div().text_xs().child(tr(preset.i18n_key())))
                    }),
            );

            let theme_row = v_flex()
                .py_3()
                .border_b_1()
                .border_color(border)
                .child(div().text_sm().font_medium().child(tr("color_theme")))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(tr("color_theme_hint")),
                )
                .child(theme_picker);

            let accent_picker = h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(tr(appearance.accent.i18n_key())),
                )
                .children(
                    AccentColor::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(idx, accent)| {
                            let selected = appearance.accent == accent;
                            let swatch = accent.color(dark);
                            div()
                                .id(("accent-color", idx))
                                .size(px(22.0))
                                .rounded_full()
                                .p(px(2.0))
                                .border_2()
                                .border_color(if selected {
                                    primary
                                } else {
                                    gpui::transparent_black()
                                })
                                .cursor_pointer()
                                .on_click(move |_, _, cx| theme::set_accent(accent, cx))
                                .child(div().size_full().rounded_full().bg(swatch))
                        }),
                );

            let tags_switch = Switch::new("colorful-tags")
                .checked(appearance.colorful_tags)
                .accessibility_label(tr("colorful_tags"))
                .on_click(|checked, _, cx| theme::set_colorful_tags(*checked, cx));

            let headings_switch = Switch::new("colorful-headings")
                .checked(appearance.colorful_headings)
                .accessibility_label(tr("colorful_headings"))
                .on_click(|checked, _, cx| theme::set_colorful_headings(*checked, cx));

            v_flex()
                .child(theme_row)
                .child(Self::row(
                    tr("accent_color"),
                    tr("accent_color_hint"),
                    accent_picker,
                    cx,
                ))
                .child(Self::row(
                    tr("colorful_tags"),
                    tr("colorful_tags_hint"),
                    tags_switch,
                    cx,
                ))
                .child(Self::row(
                    tr("colorful_headings"),
                    tr("colorful_headings_hint"),
                    headings_switch,
                    cx,
                ))
        });
        let blink_control = Switch::new("caret-blink")
            .checked(blink)
            .accessibility_label(tr("cursor_blink"))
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

        let auto_control = Switch::new("update-auto")
            .checked(update::auto_enabled(cx))
            .accessibility_label(tr("auto_update_accessibility"))
            .on_click(|checked, _, cx| update::set_auto(*checked, cx));

        let muted = cx.theme().muted_foreground;
        let t = cx.theme();
        v_flex()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .child(TitleBar::new().child(div().text_sm().font_medium().child(tr("settings"))))
            .child(
                v_flex()
                    .id("settings-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_6()
                    .pt_4()
                    .pb_6()
                    .child(div().text_xs().text_color(muted).child(tr("general")))
                    .child(Self::row(
                        tr("interface_language"),
                        tr("language_hint"),
                        language_control,
                        cx,
                    ))
                    .children(self.language_error.as_ref().map(|error| {
                        div()
                            .text_xs()
                            .text_color(t.danger)
                            .child(message("save_settings_failed", &[("error", error)]))
                    }))
                    .child(
                        div()
                            .pt_4()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("appearance")),
                    )
                    .child(Self::row(tr("theme"), tr("theme_hint"), theme_control, cx))
                    .child(Self::row(
                        tr("color_style"),
                        tr("color_style_hint"),
                        color_style_control,
                        cx,
                    ))
                    .children(colorful_rows)
                    .child(
                        div()
                            .pt_4()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("editor")),
                    )
                    .child(Self::row(
                        tr("cursor_blink"),
                        tr("cursor_blink_hint"),
                        blink_control,
                        cx,
                    ))
                    .child(Self::row(
                        tr("scroll_speed"),
                        tr("scroll_speed_hint"),
                        speed_control,
                        cx,
                    ))
                    .child(
                        div()
                            .pt_4()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(tr("emoji")),
                    )
                    .child(Self::emoji_preview_row(cx))
                    .child(self.vendor_pack_row(
                        "Microsoft Fluent",
                        &[
                            ("fluent-3d", "3D"),
                            ("fluent-color", tr("color")),
                            ("fluent-flat", tr("flat")),
                        ],
                        self.fluent_tab,
                        |this, id| this.fluent_tab = id,
                        cx,
                    ))
                    .child(self.vendor_pack_row(
                        "Google",
                        &[("noto", "Noto"), ("blobmoji", "Blob")],
                        self.google_tab,
                        |this, id| this.google_tab = id,
                        cx,
                    ))
                    .child(self.vendor_pack_row("Twitter Twemoji", &[], "twemoji", |_, _| {}, cx))
                    .child(div().pt_4().text_xs().text_color(muted).child(tr("about")))
                    .child(Self::version_row(cx))
                    .child(Self::row(
                        tr("auto_update"),
                        tr("auto_update_hint"),
                        auto_control,
                        cx,
                    )),
            )
    }
}
