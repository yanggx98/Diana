use super::*;

impl Workspace {
    /// A tag was clicked in the open note: the sidebar shows its notes (on the next frame).
    pub(in crate::workspace) fn on_tag_click(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        if let Some(name) = editor.update(cx, |e, _| e.take_tag()) {
            self.sidebar.pending_tag = Some(name);
            cx.notify();
        }
    }

    /// What the Tags tab lists: the tags (filtered by the sidebar's search box), or, once one is
    /// chosen, a way back and the notes that carry it.
    #[cfg(test)]
    pub(in crate::workspace) fn side_rows(&self) -> Vec<SideRow> {
        if let Some(tag) = &self.sidebar.selected_tag {
            return self.tag_detail_rows(tag);
        }
        self.tag_overview_rows()
    }

    fn tag_overview_rows(&self) -> Vec<SideRow> {
        let query = self.sidebar.query.trim().to_lowercase();
        self.indexes
            .tag_index()
            .tags()
            .into_iter()
            .filter(|t| query.is_empty() || t.name.to_lowercase().contains(&query))
            .map(SideRow::Tag)
            .collect()
    }

    fn tag_detail_rows(&self, tag: &str) -> Vec<SideRow> {
        let notes = self.indexes.tag_index().notes_with(tag);
        let mut rows = vec![SideRow::Back(tag.to_owned(), notes.len())];
        for path in notes {
            let note = self
                .tree
                .as_ref()
                .and_then(|t| t.find_note(&path))
                .cloned()
                .unwrap_or_else(|| Note {
                    title: path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    path: path.clone(),
                });
            let folder = self
                .vault
                .as_ref()
                .and_then(|v| path.strip_prefix(v.root()).ok())
                .and_then(Path::parent)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            rows.push(SideRow::Note(note, folder));
        }
        rows
    }

    pub(in crate::workspace) fn render_tag_list(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let want_detail = self.sidebar.selected_tag.is_some();
        if let Some(tag) = self.sidebar.selected_tag.as_ref() {
            self.sidebar.last_selected_tag = Some(tag.clone());
        }
        if self.sidebar.tag_drill_anim.target_on() != want_detail {
            self.sidebar.tag_drill_anim.set_target(want_detail);
            self.schedule_animation(window, cx);
        }
        let drill_t = self.sidebar.tag_drill_anim.eased();
        let detail_tag = self
            .sidebar
            .selected_tag
            .as_deref()
            .or(self.sidebar.last_selected_tag.as_deref());
        let moving = drill_t > 0.0 && drill_t < 1.0 && detail_tag.is_some();
        let t = cx.theme();
        let muted = t.muted_foreground;

        let build_overview = |this: &Self, cx: &mut Context<Self>| {
            let rows = Rc::new(this.tag_overview_rows());
            let count = rows.len();
            let empty = (count == 0).then(|| {
                div()
                    .px_2()
                    .py_2()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("no_tags"))
            });
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    uniform_list(
                        "tag-list",
                        count,
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| rows.get(i).cloned())
                                .map(|row| this.side_row(row, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&this.sidebar.tag_scroll)
                    .flex_1()
                    .min_h(px(0.0)),
                )
                .children(empty)
                .into_any_element()
        };

        let build_detail = |this: &Self, tag: &str, cx: &mut Context<Self>| {
            let rows = Rc::new(this.tag_detail_rows(tag));
            let count = rows.len();
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    uniform_list(
                        "tag-notes-list",
                        count,
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| rows.get(i).cloned())
                                .map(|row| this.side_row(row, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&this.sidebar.tag_notes_scroll)
                    .flex_1()
                    .min_h(px(0.0)),
                )
                .into_any_element()
        };

        if moving {
            let overview = build_overview(self, cx);
            let detail = build_detail(self, detail_tag.unwrap_or_default(), cx);
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(-drill_t))
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(overview),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(1.0 - drill_t))
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(detail),
                )
                .into_any_element()
        } else if let Some(tag) = detail_tag.filter(|_| drill_t >= 1.0) {
            build_detail(self, tag, cx)
        } else {
            build_overview(self, cx)
        }
    }

    fn side_row(&self, row: SideRow, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = cx.theme();
        let (hover, selected_bg, muted) = (t.list_hover, t.sidebar_accent, t.muted_foreground);
        let base = |id: SharedString| {
            h_flex()
                .id(id)
                .h(px(28.0))
                .w_full()
                .px_2()
                .gap_2()
                .items_center()
                .rounded(t.radius)
                .cursor_pointer()
                .text_sm()
                .text_color(t.sidebar_foreground)
        };
        let content = match row {
            SideRow::Tag(tag) => {
                let name = tag.name.clone();
                base(SharedString::from(format!("tag-{}", tag.name)))
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.sidebar.selected_tag = Some(name.clone());
                        this.sidebar.last_selected_tag = Some(name.clone());
                        this.sidebar.tag_drill_anim.set_target(true);
                        this.kick_animation(window, cx);
                    }))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex_1()
                            .truncate()
                            .child(format!("#{}", tag.name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(tag.notes.to_string()),
                    )
                    .into_any_element()
            }
            SideRow::Back(tag, count) => base(SharedString::from("tag-back"))
                .hover(move |d| d.bg(hover))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.sidebar.selected_tag = None;
                    this.sidebar.tag_drill_anim.set_target(false);
                    this.kick_animation(window, cx);
                }))
                .child(icon(IconName::ChevronLeft))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .truncate()
                        .font_medium()
                        .child(format!("#{tag}")),
                )
                .child(div().text_xs().text_color(muted).child(count.to_string()))
                .into_any_element(),
            SideRow::Note(note, folder) => {
                let selected = self.session.selected().is_some_and(|n| n.path == note.path);
                let path = note.path.clone();
                let note_icon = self.note_icons.get(&note.path).cloned();
                base(SharedString::from(format!(
                    "tag-note-{}",
                    note.path.to_string_lossy()
                )))
                .when(selected, |d| d.bg(selected_bg))
                .when(!selected, |d| d.hover(move |d| d.bg(hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.restore_note(&path, cx)))
                .child(match note_icon {
                    Some(emoji) => emoji_icon(emoji, self.display_scale, cx),
                    None => icon(IconName::FileText).into_any_element(),
                })
                .child(div().min_w(px(0.0)).truncate().child(note.title))
                .when(!folder.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(folder),
                    )
                })
                .into_any_element()
            }
        };
        div().w_full().py(px(1.5)).child(content).into_any_element()
    }
}
