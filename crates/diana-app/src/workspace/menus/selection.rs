use super::*;

impl Workspace {
    /// Notion-style horizontal formatting menu anchored above (or below near the top edge) a
    /// non-empty Live-mode selection. Never steals focus from the editor.
    pub(in crate::workspace) fn render_selection_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const MENU_HEIGHT: f32 = 36.0;
        const MENU_EST_WIDTH: f32 = 312.0;
        const GAP: f32 = 8.0;
        const MARGIN: f32 = 8.0;
        let editor = self.session.editor()?;
        if self.view != ViewMode::Live
            || self.overlays.is_covering()
            || self.overlays.slash_menu.is_some()
            || !editor.focus_handle(cx).is_focused(window)
        {
            return None;
        }
        let anchor = editor.read(cx).selection_anchor()?;
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let top_min = HEADER_HEIGHT + MARGIN;
        let above = f32::from(anchor.top()) - GAP - MENU_HEIGHT;
        let below = f32::from(anchor.bottom()) + GAP;
        let (y, dy) = if above >= top_min {
            (above, 5.0)
        } else if below + MENU_HEIGHT + MARGIN <= view_h {
            (below, -5.0)
        } else {
            (top_min, -5.0)
        };
        let center_x = f32::from(anchor.left()) + f32::from(anchor.size.width) * 0.5;
        let x = (center_x - MENU_EST_WIDTH * 0.5)
            .min(view_w - MENU_EST_WIDTH - MARGIN)
            .max(MARGIN);

        let t = cx.theme();
        let hover_bg = t.list_hover;
        let sep_color = t.border;
        let fmt_item = |id: &'static str, icon_name: IconName, format: Format| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.0))
                .h(px(26.0))
                .rounded(px(crate::popover::ITEM_RADIUS))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(icon(icon_name))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.apply_format(format, window, cx);
                    }),
                )
        };
        let divider = || div().w(px(1.0)).h(px(16.0)).mx_1().bg(sep_color);

        let bar = crate::popover::surface(
            h_flex()
                .id("selection-menu")
                .h(px(MENU_HEIGHT))
                .px_1()
                .gap_0p5()
                .items_center()
                .occlude(),
            cx,
        )
        .child(fmt_item("sel-bold", IconName::Bold, Format::Bold))
        .child(fmt_item("sel-italic", IconName::Italic, Format::Italic))
        .child(fmt_item(
            "sel-strike",
            IconName::Strikethrough,
            Format::Strike,
        ))
        .child(fmt_item(
            "sel-highlight",
            IconName::Highlighter,
            Format::Highlight,
        ))
        .child(fmt_item("sel-code", IconName::Code, Format::Code))
        .child(fmt_item("sel-link", IconName::Link, Format::Link))
        .child(divider())
        .child(fmt_item("sel-heading", IconName::Heading, Format::Heading))
        .child(fmt_item("sel-list", IconName::List, Format::List))
        .child(fmt_item("sel-task", IconName::ListChecks, Format::Task));

        Some(crate::popover::pop_in_at(
            div().absolute().left(px(x)).top(px(y)).child(bar),
            "selection-menu-pop",
            px(x),
            px(y),
            px(0.0),
            px(dy),
        ))
    }

    // ---- saving ------------------------------------------------------------------------
}
