use super::*;

impl Workspace {
    pub(in crate::workspace) fn on_link_suggest_changed(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            self.overlays.link_menu = None;
            return;
        };
        let trigger = editor.read(cx).link_trigger().cloned();
        let Some(trigger) = trigger else {
            self.overlays.link_menu = None;
            editor.update(cx, |e, _| e.set_link_suggest_active(false));
            cx.notify();
            return;
        };
        let (note_q_raw, anchor_q_raw, _) = trigger.parsed_query();
        let note_q = note_q_raw.trim().to_lowercase();
        let anchor_q = anchor_q_raw.map(|a| a.trim().to_lowercase());
        let current_path = self.editor_note.as_ref().map(|n| n.path.as_path());
        let root = self.vault.as_ref().map(|v| v.root());
        let notes = self
            .tree
            .as_ref()
            .map(diana_core::Folder::all_notes)
            .unwrap_or_default();

        let matches: Vec<LinkCandidate> = if let Some(aq) = anchor_q {
            if note_q.is_empty() {
                // `[[#heading` — complete headings in the currently open note.
                let text = editor.read(cx).doc().text();
                headings(text)
                    .into_iter()
                    .filter(|h| aq.is_empty() || h.text.to_lowercase().contains(&aq))
                    .take(10)
                    .map(|h| LinkCandidate::Heading {
                        note: None,
                        slug: diana_core::link::heading_slug(&h.text),
                        heading: h.text,
                    })
                    .collect()
            } else {
                // `[[note#heading` — find best matching note and complete its headings.
                let matched_note = notes
                    .iter()
                    .filter(|n| current_path.is_none_or(|p| p != n.path))
                    .find(|n| n.title.to_lowercase() == note_q)
                    .or_else(|| {
                        notes
                            .iter()
                            .filter(|n| current_path.is_none_or(|p| p != n.path))
                            .find(|n| n.title.to_lowercase().starts_with(&note_q))
                    })
                    .or_else(|| {
                        notes
                            .iter()
                            .filter(|n| current_path.is_none_or(|p| p != n.path))
                            .find(|n| n.title.to_lowercase().contains(&note_q))
                    })
                    .cloned();
                if let Some(target_note) = matched_note {
                    let text =
                        diana_core::search::read_note_text(&target_note.path).unwrap_or_default();
                    headings(&text)
                        .into_iter()
                        .filter(|h| aq.is_empty() || h.text.to_lowercase().contains(&aq))
                        .take(10)
                        .map(|h| LinkCandidate::Heading {
                            note: Some(target_note.clone()),
                            slug: diana_core::link::heading_slug(&h.text),
                            heading: h.text,
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            }
        } else {
            let mut ranked: Vec<(u8, Note)> = Vec::new();
            let mut exact_title_exists = false;
            for note in notes {
                if current_path.is_some_and(|p| p == note.path) {
                    continue;
                }
                let rel = root
                    .and_then(|r| note.path.strip_prefix(r).ok())
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| note.title.clone());
                let title_lower = note.title.to_lowercase();
                let rel_lower = rel.to_lowercase();
                if !note_q.is_empty() && title_lower == note_q {
                    exact_title_exists = true;
                }
                let rank = if note_q.is_empty() || title_lower.starts_with(&note_q) {
                    0
                } else if title_lower.contains(&note_q) {
                    1
                } else if rel_lower.contains(&note_q) {
                    2
                } else {
                    continue;
                };
                ranked.push((rank, note.clone()));
            }
            ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.title.cmp(&b.1.title)));
            let mut out: Vec<LinkCandidate> = ranked
                .into_iter()
                .take(10)
                .map(|(_, n)| LinkCandidate::Note(n))
                .collect();
            let raw_title = note_q_raw.trim();
            if trigger.kind == diana_core::link::LinkTriggerKind::DoubleBracket
                && !raw_title.is_empty()
                && !exact_title_exists
                && !raw_title.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            {
                out.push(LinkCandidate::CreateNote {
                    title: raw_title.to_owned(),
                });
            }
            out
        };

        if matches.is_empty() {
            self.overlays.link_menu = None;
            editor.update(cx, |e, _| e.set_link_suggest_active(false));
        } else {
            let selected = self
                .overlays
                .link_menu
                .as_ref()
                .map_or(0, |m| m.selected.min(matches.len() - 1));
            self.overlays.link_menu = Some(OpenLinkMenu { matches, selected });
            editor.update(cx, |e, _| e.set_link_suggest_active(true));
        }
        cx.notify();
    }

    pub(in crate::workspace) fn on_link_suggest_key(
        &mut self,
        key: SlashKey,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.overlays.link_menu else {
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
                self.accept_link_completion(idx, cx);
            }
            SlashKey::Close => {
                self.overlays.link_menu = None;
                cx.notify();
            }
        }
    }

    fn accept_link_completion(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(candidate) = self
            .overlays
            .link_menu
            .as_ref()
            .and_then(|m| m.matches.get(index))
            .cloned()
        else {
            return;
        };
        let (Some(editor), Some(current)) = (self.editor.clone(), self.editor_note.clone()) else {
            return;
        };
        let Some(from_dir) = current.path.parent() else {
            return;
        };
        self.overlays.link_menu = None;
        match candidate {
            LinkCandidate::Note(target) => {
                let Some(rel_path) = diana_core::link::relative_note_link(from_dir, &target.path)
                else {
                    return;
                };
                editor.update(cx, |e, cx| {
                    e.apply_link_completion(&target.title, &rel_path, cx);
                });
            }
            LinkCandidate::Heading {
                note,
                heading,
                slug,
            } => {
                let rel_path = match note {
                    Some(target) => {
                        let Some(rel) =
                            diana_core::link::relative_note_link(from_dir, &target.path)
                        else {
                            return;
                        };
                        rel
                    }
                    None => String::new(),
                };
                editor.update(cx, |e, cx| {
                    e.apply_link_completion_with_anchor(&heading, &rel_path, Some(&slug), cx);
                });
            }
            LinkCandidate::CreateNote { title } => {
                let Some(vault) = self.vault.clone() else {
                    return;
                };
                let new_path = from_dir.join(format!("{title}.md"));
                let content = format!("# {title}\n\n");
                let new_note = Note {
                    path: new_path.clone(),
                    title: title.clone(),
                };
                if vault.write(&new_note, &content).is_ok()
                    && let Some(rel_path) =
                        diana_core::link::relative_note_link(from_dir, &new_path)
                {
                    editor.update(cx, |e, cx| {
                        e.apply_link_completion(&title, &rel_path, cx);
                    });
                    self.reload(cx);
                }
            }
        }
        cx.notify();
    }

    pub(in crate::workspace) fn render_link_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        const WIDTH: f32 = 280.0;
        const ROW_H: f32 = 34.0;
        const GAP: f32 = 4.0;
        const MARGIN: f32 = 8.0;

        let menu = self.overlays.link_menu.as_ref()?;
        if menu.matches.is_empty() || self.overlays.is_covering() {
            return None;
        }
        let editor = self.editor.as_ref()?;
        if !editor.read(cx).focus_handle(cx).is_focused(window) {
            return None;
        }
        let anchor = editor.read(cx).link_anchor()?;
        let height = (menu.matches.len() as f32 * ROW_H + 12.0).min(280.0);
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
        let (hover, radius, fg, muted) = (t.list_hover, t.radius, t.foreground, t.muted_foreground);
        let root = self.vault.as_ref().map(|v| v.root().to_path_buf());
        let selected = menu.selected;

        let rows = menu.matches.iter().enumerate().map(|(ix, candidate)| {
            let is_sel = ix == selected;
            let (row_icon, primary_text, subtitle): (gpui::AnyElement, String, Option<String>) =
                match candidate {
                    LinkCandidate::Note(note) => {
                        let folder_hint = root
                            .as_ref()
                            .and_then(|r| note.path.parent()?.strip_prefix(r).ok())
                            .map(|p| p.to_string_lossy().replace('\\', "/"))
                            .filter(|s| !s.is_empty());
                        let row_icon = match self.note_icons.get(&note.path).cloned() {
                            Some(emoji) => emoji_icon_sized(emoji, 14.0, window.scale_factor(), cx),
                            None => Icon::new(IconName::FileText)
                                .size_3p5()
                                .text_color(muted)
                                .into_any_element(),
                        };
                        (row_icon, note.title.clone(), folder_hint)
                    }
                    LinkCandidate::Heading { note, heading, .. } => {
                        let sub = note.as_ref().map(|n| n.title.clone());
                        let row_icon = Icon::new(IconName::Heading)
                            .size_3p5()
                            .text_color(muted)
                            .into_any_element();
                        (row_icon, heading.clone(), sub)
                    }
                    LinkCandidate::CreateNote { title } => {
                        let row_icon = Icon::new(IconName::Plus)
                            .size_3p5()
                            .text_color(t.primary)
                            .into_any_element();
                        (
                            row_icon,
                            message("link_create_note", &[("title", title)]),
                            None,
                        )
                    }
                };
            h_flex()
                .id(("link-suggest-row", ix))
                .h(px(ROW_H))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(radius)
                .cursor_pointer()
                .when(is_sel, |d| d.bg(hover))
                .hover(move |d| d.bg(hover))
                .child(row_icon)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(fg)
                                .child(primary_text),
                        )
                        .when_some(subtitle, |d, sub| {
                            d.child(div().truncate().text_xs().text_color(muted).child(sub))
                        }),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.accept_link_completion(ix, cx);
                }))
        });

        Some(crate::popover::pop_in_at(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(WIDTH))
                .max_h(px(280.0))
                .child(crate::popover::surface(v_flex().p_1p5().children(rows), cx)),
            "link-menu-pop",
            px(x),
            px(y),
            px(0.0),
            px(dy),
        ))
    }
}
