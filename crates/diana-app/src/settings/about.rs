use super::*;

impl SettingsView {
    pub(super) fn render_about(
        &mut self,
        mut content: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let auto_control = Switch::new("update-auto")
            .checked(update::auto_enabled(cx))
            .accessibility_label(tr("auto_update_accessibility"))
            .on_click(|checked, _, cx| update::set_auto(*checked, cx));
        content = content.child(Self::section(
            None,
            vec![
                Self::version_row(cx).into_any_element(),
                Self::row(tr("auto_update"), tr("auto_update_hint"), auto_control, cx)
                    .into_any_element(),
            ],
            cx,
        ));
        content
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
}
