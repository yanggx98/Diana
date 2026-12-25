use diana_core::quick_insert::{self, CandidateKind};

use super::*;

fn quick_insert_icon(kind: CandidateKind) -> IconName {
    match kind {
        CandidateKind::Date => IconName::Calendar,
        CandidateKind::Time => IconName::Clock,
        CandidateKind::DateTime => IconName::CalendarClock,
        CandidateKind::RelativeDate | CandidateKind::Week => IconName::CalendarDays,
        CandidateKind::Timestamp => IconName::Hash,
        CandidateKind::Note => IconName::FileText,
    }
}

impl Workspace {
    pub(in crate::workspace) fn on_quick_insert_changed(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.session.editor().cloned() else {
            self.overlays.quick_insert_menu = None;
            return;
        };
        let trigger = editor.read(cx).quick_insert_trigger().cloned();
        let Some(trigger) = trigger else {
            self.overlays.quick_insert_menu = None;
            editor.update(cx, |e, _| e.set_quick_insert_active(false));
            cx.notify();
            return;
        };

        let matches = {
            let e = editor.read(cx);
            let qctx = e.quick_insert_context(cx);
            quick_insert::filter(&trigger.query, &qctx)
        };

        if matches.is_empty() {
            self.overlays.quick_insert_menu = None;
            editor.update(cx, |e, _| e.set_quick_insert_active(false));
        } else {
            let selected = self
                .overlays
                .quick_insert_menu
                .as_ref()
                .map_or(0, |m| m.selected.min(matches.len() - 1));
            self.overlays.quick_insert_menu = Some(OpenQuickInsertMenu { matches, selected });
            editor.update(cx, |e, _| e.set_quick_insert_active(true));
        }
        cx.notify();
    }

    pub(in crate::workspace) fn on_quick_insert_key(
        &mut self,
        key: SlashKey,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.overlays.quick_insert_menu else {
            return;
        };
        if menu.matches.is_empty() {
            return;
        }
        let len = menu.matches.len();
        match key {
            SlashKey::Up => {
                menu.selected = if menu.selected == 0 {
                    len - 1
                } else {
                    menu.selected - 1
                };
                cx.notify();
            }
            SlashKey::Down => {
                menu.selected = (menu.selected + 1) % len;
                cx.notify();
            }
            SlashKey::Accept => {
                let idx = menu.selected;
                self.accept_quick_insert(idx, cx);
            }
            SlashKey::Close => {
                self.overlays.quick_insert_menu = None;
                cx.notify();
            }
        }
    }

    fn accept_quick_insert(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(value) = self
            .overlays
            .quick_insert_menu
            .as_ref()
            .and_then(|m| m.matches.get(index))
            .map(|c| c.value.clone())
        else {
            return;
        };
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        self.overlays.quick_insert_menu = None;
        editor.update(cx, |e, cx| {
            e.apply_quick_insert(&value, cx);
        });
        cx.notify();
    }

    pub(in crate::workspace) fn render_quick_insert_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const WIDTH: f32 = 300.0;
        const ROW_H: f32 = 30.0;
        const GAP: f32 = 4.0;
        const MARGIN: f32 = 8.0;

        let menu = self.overlays.quick_insert_menu.as_ref()?;
        if menu.matches.is_empty() || self.overlays.is_covering() {
            return None;
        }
        let editor = self.session.editor()?;
        if !editor.read(cx).focus_handle(cx).is_focused(window) {
            return None;
        }
        let anchor = editor.read(cx).quick_insert_anchor()?;
        let height = (menu.matches.len() as f32 * ROW_H + 12.0).min(260.0);
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let below = f32::from(anchor.bottom()) + GAP;
        let above = f32::from(anchor.top()) - GAP - height;
        let (y, dy) = if below + height + MARGIN <= view_h || above < MARGIN {
            (below.min(view_h - height - MARGIN).max(MARGIN), -5.0)
        } else {
            (above, 5.0)
        };
        let x = f32::from(anchor.left())
            .min(view_w - WIDTH - MARGIN)
            .max(MARGIN);

        let t = cx.theme();
        let (hover, active, radius, fg, muted) = (
            t.list_hover,
            t.sidebar_accent,
            px(crate::popover::ITEM_RADIUS),
            t.foreground,
            t.muted_foreground,
        );
        let selected = menu.selected;

        let rows = menu.matches.iter().enumerate().map(|(ix, candidate)| {
            let is_sel = ix == selected;
            let token_text = format!("{{{}}}", candidate.token);
            let preview_text = candidate.value.clone();
            h_flex()
                .id(("quick-insert-row", ix))
                .h(px(ROW_H))
                .flex_none()
                .px_2()
                .gap_2()
                .items_center()
                .rounded(radius)
                .cursor_pointer()
                .when(is_sel, |d| d.bg(active))
                .hover(move |d| d.bg(hover))
                .child(
                    Icon::new(quick_insert_icon(candidate.kind))
                        .size_3p5()
                        .text_color(muted),
                )
                .child(div().flex_none().text_sm().text_color(fg).child(token_text))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_right()
                        .text_xs()
                        .text_color(muted)
                        .child(preview_text),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.accept_quick_insert(ix, cx);
                }))
        });

        Some(crate::popover::pop_in_at(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(WIDTH))
                .max_h(px(260.0))
                .child(crate::popover::surface(
                    v_flex()
                        .id("quick-insert-rows")
                        .max_h(px(252.0))
                        .overflow_y_scroll()
                        .p_1p5()
                        .children(rows),
                    cx,
                )),
            "quick-insert-menu-pop",
            px(x),
            px(y),
            px(0.0),
            px(dy),
        ))
    }
}
