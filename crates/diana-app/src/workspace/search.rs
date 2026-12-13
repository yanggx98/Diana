use super::*;

impl Workspace {
    /// Opens the search panel, or closes it when it is already open (the shortcut toggles).
    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.search_panel.take().is_some() {
            self.focus_editor_or_root(window, cx);
            cx.notify();
        } else {
            self.open_search(window, cx);
        }
    }

    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        self.overlays.menu = None;
        self.overlays.folder_menu = None;
        self.overlays.emoji_picker = None;
        // an open note with edits that are not on disk yet is searched as it is in the editor
        let mut unsaved = HashMap::new();
        if let Some((note, editor)) = self.session.loaded() {
            let doc = editor.read(cx).doc();
            if doc.is_modified() {
                unsaved.insert(note.path.clone(), doc.text().to_owned());
            }
        }
        let view = cx.new(|cx| SearchPanel::new(vault, unsaved, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, event: &SearchEvent, window, cx| {
            this.on_search_event(event, window, cx)
        });
        self.overlays.search_panel = Some(OpenSearch { view, _sub: sub });
        cx.notify();
    }

    fn on_search_event(
        &mut self,
        event: &SearchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.search_panel = None;
        match event {
            SearchEvent::Open { note, range } => self.jump_to(note.clone(), range.clone(), cx),
            SearchEvent::Closed => self.focus_editor_or_root(window, cx),
        }
        cx.notify();
    }

    pub(super) fn render_search_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let panel = self.overlays.search_panel.as_ref()?;
        Some(crate::popover::backdrop_fade_in(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_center()
                .pt(px(64.0))
                // a click outside the panel closes it
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.overlays.search_panel = None;
                        cx.notify();
                    }),
                )
                .child(crate::popover::pop_in_offset(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(panel.view.clone()),
                    "search-panel-pop",
                    -10.0,
                    crate::popover::DIALOG_DURATION,
                )),
            "search-backdrop-fade",
            0.25,
        ))
    }

    // ---- finding in the open note ------------------------------------------------------

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        if let Some(fb) = &self.find_bar {
            fb.view.update(cx, |v, cx| v.focus_input(window, cx));
            return;
        }
        let initial = editor
            .read(cx)
            .selected_text()
            .filter(|s| !s.contains('\n'))
            .map(str::to_owned);
        let view = cx.new(|cx| FindBar::new(editor, initial.as_deref(), window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &FindBarEvent, window, cx| match event {
                FindBarEvent::Closed => this.close_find(window, cx),
            },
        );
        self.find_bar = Some(OpenFind { view, _sub: sub });
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_bar.take().is_some() {
            if let Some(editor) = self.session.editor() {
                editor.update(cx, |e, cx| e.clear_search_matches(cx));
            }
            self.focus_editor_or_root(window, cx);
            cx.notify();
        }
    }

    // ---- git panel ---------------------------------------------------------------------
}
