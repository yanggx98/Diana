use super::*;

impl Workspace {
    /// The editor says the menu opened, changed its query or closed.
    pub(in crate::workspace) fn on_slash_changed(&mut self, cx: &mut Context<Self>) {
        let state = self
            .session
            .editor()
            .and_then(|e| e.read(cx).slash().cloned());
        let Some(state) = state else {
            self.overlays.slash_menu = None;
            cx.notify();
            return;
        };
        if self.overlays.slash_menu.is_none()
            && let Some(editor) = self.session.editor()
        {
            let focus = editor.focus_handle(cx);
            let view = cx.new(|cx| SlashMenu::new(focus, cx));
            let sub = cx.subscribe(&view, |this, _, event: &SlashMenuEvent, cx| {
                let SlashMenuEvent::Picked(action) = event;
                this.on_slash_picked(*action, cx)
            });
            self.overlays.slash_menu = Some(OpenSlash { view, _sub: sub });
        }
        if let Some(menu) = &self.overlays.slash_menu {
            menu.view.update(cx, |v, cx| v.set(&state, cx));
        }
        cx.notify();
    }

    /// A key the open menu took from the editor.
    pub(in crate::workspace) fn on_slash_key(&mut self, key: SlashKey, cx: &mut Context<Self>) {
        let Some(menu) = &self.overlays.slash_menu else {
            return;
        };
        match key {
            SlashKey::Up => menu.view.update(cx, |v, cx| v.step(false, cx)),
            SlashKey::Down => menu.view.update(cx, |v, cx| v.step(true, cx)),
            SlashKey::Accept => menu.view.update(cx, |v, cx| v.accept(cx)),
            // the editor has closed it already and told us
            SlashKey::Close => {}
        }
    }

    pub(in crate::workspace) fn on_slash_picked(
        &mut self,
        action: SlashAction,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        let done = editor.update(cx, |e, cx| e.run_slash(action, cx));
        if done {
            match action {
                SlashAction::Emoji => self.overlays.pending_emoji = true,
                SlashAction::Drawing => self.overlays.pending_drawing = true,
                SlashAction::Properties => self.pending_properties = true,
                SlashAction::Attachment => self.pending_attachment = true,
                _ => {}
            }
        }
        cx.notify();
    }

    /// The menu under the `/`, flipped above it near the bottom of the window and kept inside
    /// the window at the sides. Hidden while something covers the note or the note has lost the
    /// focus (it shows again if the focus returns while the `/` is still there).
    pub(in crate::workspace) fn render_slash_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const GAP: f32 = 4.0;
        const MARGIN: f32 = 8.0;
        let open = self.overlays.slash_menu.as_ref()?;
        let editor = self.session.editor()?;
        if self.overlays.is_covering() || !editor.focus_handle(cx).is_focused(window) {
            return None;
        }
        let anchor = editor.read(cx).slash_anchor()?;
        let height = {
            let menu = open.view.read(cx);
            if menu.is_empty() {
                return None;
            }
            menu.height()
        };
        let view = window.viewport_size();
        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let (top, bottom) = (f32::from(anchor.top()), f32::from(anchor.bottom()));
        let below = bottom + GAP;
        let (y, dy) = if below + height + MARGIN > view_h && top - GAP - height >= MARGIN {
            (top - GAP - height, 5.0)
        } else {
            (below, -5.0)
        };
        let x = f32::from(anchor.left())
            .min(view_w - slash_menu::WIDTH - MARGIN)
            .max(MARGIN);
        Some(crate::popover::pop_in_at(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .child(open.view.clone()),
            "slash-menu-pop",
            px(x),
            px(y),
            px(0.0),
            px(dy),
        ))
    }
}
