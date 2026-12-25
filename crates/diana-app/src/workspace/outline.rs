use super::*;

#[derive(Clone, Copy)]
pub(super) struct OutlineView {
    pub(super) active: usize,
    pub(super) visible: Option<(usize, usize)>,
    pub(super) indicator_y: f32,
    pub(super) expand: f32,
    pub(super) top: f32,
}

impl Workspace {
    /// The headings and the word count of the open note. They are rebuilt only when its text
    /// changed: scrolling and hovering redraw this view many times a second.
    pub(super) fn outline_and_words(&self, cx: &App) -> (Rc<Vec<Heading>>, Option<usize>) {
        let Some(editor) = self.session.editor() else {
            return (Rc::default(), None);
        };
        let (id, version) = (editor.entity_id(), editor.read(cx).version());
        let mut cache = self.outline_cache.borrow_mut();
        let fresh = cache
            .as_ref()
            .is_some_and(|c| c.editor == id && c.version == version);
        if !fresh {
            let text = editor.read(cx).doc().text();
            let outgoing = match (self.vault.as_ref(), self.session.note()) {
                (Some(vault), Some(note)) => {
                    diana_core::link::note_link_entries(vault.root(), &note.path, text)
                }
                _ => Vec::new(),
            };
            *cache = Some(OutlineCache {
                editor: id,
                version,
                headings: Rc::new(headings(text)),
                words: diana_core::word_count(text),
                front: frontmatter::read(text)
                    .filter(|f| !f.is_empty())
                    .map(Rc::new),
                outgoing: Rc::new(outgoing),
            });
        }
        cache.as_ref().map_or((Rc::default(), None), |c| {
            (c.headings.clone(), Some(c.words))
        })
    }

    /// The open note's live outgoing links (as of the last `outline_and_words`).
    pub(super) fn outgoing_links(&self) -> Rc<Vec<diana_core::link::NoteLink>> {
        self.outline_cache
            .borrow()
            .as_ref()
            .map_or_else(Rc::default, |c| c.outgoing.clone())
    }

    #[cfg(test)]
    pub(super) fn outline_and_words_for_test(&self) -> Vec<Heading> {
        self.outline_cache
            .borrow()
            .as_ref()
            .map(|c| c.headings.to_vec())
            .unwrap_or_default()
    }

    // ---- minimal mode ------------------------------------------------------------------

    /// The outline column on the right of the note: short ticks when narrow, titles when wide.
    /// `expand` is the eased transition from 0.0 (collapsed) to 1.0 (expanded).
    pub(super) fn render_outline(
        &self,
        heads: &[Heading],
        view: OutlineView,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let OutlineView {
            active: active_heading,
            visible: visible_headings,
            indicator_y,
            expand,
            top,
        } = view;
        let t = cx.theme();
        let (primary, fg, line, muted) = (t.primary, t.foreground, t.border, t.muted_foreground);
        let width = OUTLINE_COLLAPSED + (OUTLINE_EXPANDED - OUTLINE_COLLAPSED) * expand;
        let show_expanded = expand > 0.01;
        let show_ticks = expand < 0.99;

        let make_row = |id_prefix: &'static str, i: usize, heading_line: usize| {
            div()
                .id((id_prefix, i))
                .flex()
                .items_center()
                .h(px(OUTLINE_ROW_HEIGHT))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.scroll_velocity = 0.0;
                    this.scroll_animating = false;
                    this.animation
                        .lock_outline_heading(i, this.session.scroll.offset().y);
                    if let Some(editor) = this.session.editor() {
                        editor.update(cx, |e, cx| e.go_to_line_smooth(heading_line, cx));
                        editor.read(cx).focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                }))
        };

        let backlink_entries = self.indexes.backlinks();
        let outgoing_entries = self.outgoing_links();
        let has_any_links = !backlink_entries.is_empty() || !outgoing_entries.is_empty();

        let expanded_view = show_expanded.then(|| {
            let hover = t.list_hover;
            let radius = t.radius;
            let danger = t.danger;
            let headings_section = (!heads.is_empty()).then(|| {
                let rows = heads.iter().enumerate().map(|(i, h)| {
                    let active = i == active_heading;
                    let in_view = visible_headings.is_some_and(|(a, b)| i >= a && i <= b);
                    let level = usize::from(h.level);
                    make_row("outline", i, h.line)
                        .pl(px(8.0 + (level - 1) as f32 * 10.0))
                        .border_l(px(1.5))
                        .border_color(line)
                        .text_xs()
                        .when(active, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .text_color(if active {
                            primary
                        } else if in_view {
                            muted.blend(fg.opacity(0.45))
                        } else {
                            muted
                        })
                        .child(div().min_w(px(0.0)).truncate().child(h.text.clone()))
                });
                let range_bar = visible_headings.map(|(first, last)| {
                    let top_y = first as f32 * OUTLINE_ROW_HEIGHT + 2.0;
                    let height = (last - first + 1) as f32 * OUTLINE_ROW_HEIGHT - 4.0;
                    div()
                        .absolute()
                        .left_0()
                        .top(px(top_y))
                        .w(px(2.0))
                        .h(px(height.max(4.0)))
                        .rounded_full()
                        .bg(primary.opacity(0.22))
                });
                v_flex()
                    .relative()
                    .children(rows)
                    .children(range_bar)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(indicator_y + 4.0))
                            .w(px(2.0))
                            .h(px(OUTLINE_ROW_HEIGHT - 8.0))
                            .rounded_full()
                            .bg(primary),
                    )
            });
            let backlinks_section = (|| {
                if backlink_entries.is_empty() {
                    return None;
                }
                let tree = self.tree.as_ref()?;
                let entries: Vec<_> = backlink_entries
                    .iter()
                    .filter_map(|entry| {
                        let note = tree.find_note(&entry.source)?.clone();
                        Some((note, entry.clone()))
                    })
                    .collect();
                if entries.is_empty() {
                    return None;
                }
                let with_sep = !heads.is_empty();
                Some(
                    v_flex()
                        .when(with_sep, |d| {
                            d.mt_4().pt_3().border_t_1().border_color(line)
                        })
                        .gap_1()
                        .child(div().px_1().text_xs().text_color(muted).child(format!(
                            "{} ({})",
                            tr("backlinks"),
                            entries.len()
                        )))
                        .children(entries.into_iter().enumerate().map(|(i, (note, entry))| {
                            let jump_note = note.clone();
                            let title = match &entry.anchor {
                                Some(anchor) => format!("{} #{anchor}", note.title),
                                None => note.title.clone(),
                            };
                            let snippet = entry.snippet.clone();
                            v_flex()
                                .id(("backlink", i))
                                .px_1p5()
                                .py_1()
                                .gap_0p5()
                                .rounded(radius)
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .text_xs()
                                        .text_color(primary)
                                        .child(icon(IconName::Link).xsmall().text_color(muted))
                                        .child(div().min_w(px(0.0)).truncate().child(title)),
                                )
                                .when(!snippet.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .pl(px(18.0))
                                            .text_size(px(11.0))
                                            .text_color(muted)
                                            .truncate()
                                            .child(snippet),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.jump_to_backlink(jump_note.clone(), entry.clone(), cx);
                                }))
                        })),
                )
            })();
            let outgoing_section = (|| {
                if outgoing_entries.is_empty() {
                    return None;
                }
                let tree = self.tree.as_ref()?;
                let with_sep = !heads.is_empty() || backlinks_section.is_some();
                let count = outgoing_entries.len();
                Some(
                    v_flex()
                        .when(with_sep, |d| {
                            d.mt_4().pt_3().border_t_1().border_color(line)
                        })
                        .gap_1()
                        .child(div().px_1().text_xs().text_color(muted).child(format!(
                            "{} ({})",
                            tr("outgoing_links"),
                            count
                        )))
                        .children(outgoing_entries.iter().enumerate().map(|(i, entry)| {
                            let found = tree.find_note(&entry.target).cloned();
                            let exists = found.is_some();
                            let base_title = found.as_ref().map_or_else(
                                || {
                                    entry
                                        .target
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| {
                                            entry.target.to_string_lossy().into_owned()
                                        })
                                },
                                |n| n.title.clone(),
                            );
                            let label = match &entry.anchor {
                                Some(anchor) => format!("{base_title} #{anchor}"),
                                None => base_title,
                            };
                            let target_path = found.map(|n| n.path);
                            let anchor = entry.anchor.clone();
                            let line_no = entry.line;
                            h_flex()
                                .id(("outgoing-link", i))
                                .h(px(OUTLINE_ROW_HEIGHT))
                                .px_1p5()
                                .gap_1p5()
                                .items_center()
                                .rounded(radius)
                                .cursor_pointer()
                                .text_xs()
                                .text_color(if exists { muted } else { danger })
                                .hover(move |d| d.bg(hover))
                                .child(
                                    icon(if exists {
                                        IconName::ExternalLink
                                    } else {
                                        IconName::Link
                                    })
                                    .xsmall()
                                    .text_color(if exists { muted } else { danger }),
                                )
                                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                                .when(!exists, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(10.0))
                                            .text_color(danger)
                                            .child(tr("link_broken_badge")),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(path) = &target_path {
                                        this.pending_anchor =
                                            anchor.clone().map(|a| (path.clone(), a));
                                        this.restore_note(path, cx);
                                    } else if let Some(editor) = this.session.editor() {
                                        this.scroll_velocity = 0.0;
                                        this.scroll_animating = false;
                                        editor.update(cx, |e, cx| e.go_to_line_smooth(line_no, cx));
                                        editor.read(cx).focus_handle(cx).focus(window, cx);
                                        cx.notify();
                                    }
                                }))
                        })),
                )
            })();
            v_flex()
                .w(px(OUTLINE_EXPANDED))
                .opacity(expand)
                .children(headings_section)
                .children(backlinks_section)
                .children(outgoing_section)
        });

        let ticks_view = show_ticks.then(|| {
            let rows = heads.iter().enumerate().map(|(i, h)| {
                let active = i == active_heading;
                let in_view = visible_headings.is_some_and(|(a, b)| i >= a && i <= b);
                let level = usize::from(h.level);
                let tick = match level {
                    1 => 18.0,
                    2 => 12.0,
                    _ => 8.0,
                };
                make_row("outline-tick", i, h.line).justify_end().child(
                    div().w(px(tick)).h(px(2.5)).rounded_full().bg(if active {
                        primary
                    } else if in_view {
                        muted.opacity(0.6)
                    } else {
                        line
                    }),
                )
            });
            v_flex()
                .when(show_expanded, |d| d.absolute().top_0().right_0())
                .w(px(OUTLINE_COLLAPSED))
                .opacity(1.0 - expand)
                .children(rows)
                .when(has_any_links, |d| {
                    d.child(
                        div()
                            .id("outline-links-tick")
                            .flex()
                            .items_center()
                            .justify_end()
                            .h(px(OUTLINE_ROW_HEIGHT))
                            .when(!heads.is_empty(), |d| d.mt_2())
                            .cursor_pointer()
                            .text_color(muted)
                            .child(icon(IconName::Link).xsmall())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.animation.outline.set_target(true);
                                this.kick_animation(window, cx);
                            })),
                    )
                })
        });

        div()
            .id("outline")
            .track_scroll(&self.animation.outline_scroll)
            .flex_none()
            .w(px(width))
            .mr_3()
            .pt(px(top))
            .overflow_y_scroll()
            .overflow_x_hidden()
            .child(
                div()
                    .relative()
                    .w_full()
                    .children(expanded_view)
                    .children(ticks_view),
            )
    }
}
