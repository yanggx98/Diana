use super::*;

impl Workspace {
    /// The open note's front matter (as of the last `outline_and_words`), when it has keys.
    pub(super) fn front_matter(&self) -> Option<Rc<FrontMatter>> {
        self.outline_cache
            .borrow()
            .as_ref()
            .and_then(|c| c.front.clone())
    }

    /// The properties block to show above the text: the front matter in Live mode (or an empty
    /// properties block while adding the first property). Source mode has the front matter itself
    /// in front of it, to edit, and shows no second copy.
    pub(super) fn visible_properties(&self) -> Option<Rc<FrontMatter>> {
        if self.view != ViewMode::Live {
            return None;
        }
        self.front_matter().or_else(|| {
            self.prop_edit
                .is_some()
                .then(|| Rc::new(FrontMatter::default()))
        })
    }

    /// Opens the quick properties editor (from the `/` menu): in Live mode expands the properties
    /// block at the top and focuses a new property input; in Source mode inserts or jumps to the
    /// YAML front matter.
    pub(super) fn open_quick_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        if self.view == ViewMode::Live {
            self.props_open = true;
            self.scroll_velocity = 0.0;
            self.session
                .scroll
                .set_offset(gpui::point(Pixels::ZERO, Pixels::ZERO));
            self.start_add_property(window, cx);
            return;
        }
        let has_front = frontmatter::read(editor.read(cx).doc.text()).is_some();
        editor.update(cx, |e, cx| {
            if has_front {
                e.go_to_line(1, cx);
            } else {
                e.replace_raw_range(0..0, "---\n\n---\n\n", cx);
                e.select_range(4..4, cx);
            }
        });
        self.pending_focus = true;
        cx.notify();
    }

    /// Applies a round-trip front matter edit to the open editor as one undo step.
    pub(super) fn apply_frontmatter_edit(
        &mut self,
        edit: Option<(std::ops::Range<usize>, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some((range, replacement)) = edit else {
            return;
        };
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        editor.update(cx, |e, cx| e.replace_raw_range(range, &replacement, cx));
        cx.notify();
    }

    fn start_edit_property_value(
        &mut self,
        key: String,
        initial: String,
        is_list: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("property_value")));
        input.update(cx, |input, cx| {
            input.set_value(initial, window, cx);
            input.focus(window, cx);
        });
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        self.prop_edit = Some(PropEdit {
            kind: PropEditKind::Value { key, is_list },
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn start_add_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("add_tag")));
        input.update(cx, |input, cx| input.focus(window, cx));
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        self.prop_edit = Some(PropEdit {
            kind: PropEditKind::AddTag,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn start_add_property(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("property_name")));
        let value_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("property_value")));
        key_input.update(cx, |input, cx| input.focus(window, cx));
        let sub = cx.subscribe(&key_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        let value_sub = cx.subscribe(&value_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_prop_edit(cx);
            }
        });
        self.prop_edit = Some(PropEdit {
            kind: PropEditKind::AddProperty {
                value_input,
                _value_sub: value_sub,
            },
            input: key_input,
            _sub: sub,
        });
        cx.notify();
    }

    fn cancel_prop_edit(&mut self, cx: &mut Context<Self>) {
        if self.prop_edit.take().is_some() {
            cx.notify();
        }
    }

    fn commit_prop_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.prop_edit.take() else {
            return;
        };
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        let text = editor.read(cx).doc.text().to_owned();
        let primary = edit.input.read(cx).value().to_string();
        let change = match edit.kind {
            PropEditKind::Value { key, is_list } => {
                let value = if is_list {
                    let items: Vec<String> = primary
                        .split(',')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    Value::List(items)
                } else {
                    Value::Text(primary)
                };
                frontmatter::set_property(&text, &key, &value)
            }
            PropEditKind::AddTag => frontmatter::add_tag(&text, &primary),
            PropEditKind::AddProperty { value_input, .. } => {
                let val = value_input.read(cx).value().to_string();
                let key = primary.trim();
                if key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag") {
                    let items: Vec<String> = val
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .map(|s| s.trim().trim_start_matches('#').to_owned())
                        .filter(|s| !s.is_empty())
                        .collect();
                    frontmatter::set_property(&text, key, &Value::List(items))
                } else {
                    frontmatter::set_property(&text, key, &Value::Text(val))
                }
            }
        };
        self.apply_frontmatter_edit(change, cx);
    }

    pub(super) fn remove_frontmatter_property(&mut self, key: &str, cx: &mut Context<Self>) {
        self.prop_edit = None;
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        let text = editor.read(cx).doc.text().to_owned();
        let change = frontmatter::remove_property(&text, key);
        self.apply_frontmatter_edit(change, cx);
    }

    pub(super) fn remove_frontmatter_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let Some(editor) = self.session.editor().cloned() else {
            return;
        };
        let text = editor.read(cx).doc.text().to_owned();
        let change = frontmatter::remove_tag(&text, tag);
        self.apply_frontmatter_edit(change, cx);
    }

    /// The note's front matter above its text in Live mode: closed it is one line (the tags),
    /// open every key with its value and inline editing controls.
    pub(super) fn render_properties(
        &self,
        front: &FrontMatter,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let t = cx.theme();
        let (muted, chip_bg, border, hover_bg) =
            (t.muted_foreground, t.muted, t.border, t.list_hover);
        let chip = move |text: String| {
            div()
                .px_2()
                .py_0p5()
                .rounded_full()
                .bg(chip_bg)
                .text_xs()
                .text_color(muted)
                .child(text)
        };
        let open = self.props_open;
        let tags = front.tags();
        let header = h_flex()
            .id("properties-toggle")
            .h(px(28.0))
            .gap_2()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.props_open = !this.props_open;
                if !this.props_open {
                    this.prop_edit = None;
                }
                cx.notify();
            }))
            .child(icon(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            }))
            .child(div().text_xs().text_color(muted).child(tr("properties")))
            .when(!open, |d| {
                d.children(tags.iter().take(8).map(|tag| chip(format!("#{tag}"))))
            });
        let rows = open.then(|| {
            let mut tag_id = 0usize;
            let entries = front
                .entries
                .iter()
                .enumerate()
                .map(|(row_idx, (key, value))| {
                    let is_tags =
                        key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag");
                    let editing_this = matches!(
                        self.prop_edit.as_ref().map(|e| &e.kind),
                        Some(PropEditKind::Value { key: k, .. }) if k.eq_ignore_ascii_case(key)
                    );
                    let shown = if editing_this {
                        let input = self.prop_edit.as_ref().unwrap().input.clone();
                        div()
                            .max_w(px(320.0))
                            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                                if e.keystroke.key == "escape" {
                                    this.cancel_prop_edit(cx);
                                }
                            }))
                            .child(Input::new(&input).small())
                            .into_any_element()
                    } else if is_tags {
                        let adding_tag = matches!(
                            self.prop_edit.as_ref().map(|e| &e.kind),
                            Some(PropEditKind::AddTag)
                        );
                        let tag_chips = front.tags().into_iter().map(|tag| {
                            let id = tag_id;
                            tag_id += 1;
                            let tag_for_remove = tag.clone();
                            h_flex()
                                .px_2()
                                .py_0p5()
                                .gap_1()
                                .items_center()
                                .rounded_full()
                                .bg(chip_bg)
                                .text_xs()
                                .text_color(muted)
                                .child(format!("#{tag}"))
                                .child(
                                    div()
                                        .id(("prop-tag-del", id))
                                        .cursor_pointer()
                                        .rounded_sm()
                                        .hover(|s| s.bg(hover_bg))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove_frontmatter_tag(&tag_for_remove, cx);
                                        }))
                                        .child(icon(IconName::X).xsmall()),
                                )
                        });
                        let add_control = if adding_tag {
                            let input = self.prop_edit.as_ref().unwrap().input.clone();
                            div()
                                .w(px(140.0))
                                .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                                    if e.keystroke.key == "escape" {
                                        this.cancel_prop_edit(cx);
                                    }
                                }))
                                .child(Input::new(&input).small())
                                .into_any_element()
                        } else {
                            div()
                                .id("prop-tag-add")
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(muted)
                                .hover(|s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_add_tag(window, cx);
                                }))
                                .child("+")
                                .into_any_element()
                        };
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .children(tag_chips)
                            .child(add_control)
                            .into_any_element()
                    } else {
                        let (initial, is_list) = match value {
                            Value::Text(text) => (text.clone(), false),
                            Value::List(items) => (items.join(", "), true),
                        };
                        let key_for_edit = key.clone();
                        let display = match value {
                            Value::Text(text) if text.is_empty() => div()
                                .text_xs()
                                .text_color(muted)
                                .child("—")
                                .into_any_element(),
                            Value::Text(text) => {
                                h_flex().child(chip(text.clone())).into_any_element()
                            }
                            Value::List(items) => h_flex()
                                .flex_wrap()
                                .gap_1()
                                .children(items.iter().cloned().map(chip))
                                .into_any_element(),
                        };
                        div()
                            .id(("prop-val", row_idx))
                            .cursor_pointer()
                            .rounded_sm()
                            .hover(|s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_edit_property_value(
                                    key_for_edit.clone(),
                                    initial.clone(),
                                    is_list,
                                    window,
                                    cx,
                                );
                            }))
                            .child(display)
                            .into_any_element()
                    };
                    let key_for_del = key.clone();
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .w(px(96.0))
                                .flex_none()
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .child(key.clone()),
                        )
                        .child(div().flex_1().min_w(px(0.0)).child(shown))
                        .child(
                            div()
                                .id(("prop-del", row_idx))
                                .p_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_color(muted)
                                .hover(|s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_frontmatter_property(&key_for_del, cx);
                                }))
                                .child(icon(IconName::X).xsmall()),
                        )
                });
            let footer = match self.prop_edit.as_ref() {
                Some(PropEdit {
                    kind: PropEditKind::AddProperty { value_input, .. },
                    input,
                    ..
                }) => h_flex()
                    .gap_2()
                    .pt_1()
                    .items_center()
                    .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                        if e.keystroke.key == "escape" {
                            this.cancel_prop_edit(cx);
                        }
                    }))
                    .child(div().w(px(96.0)).child(Input::new(input).small()))
                    .child(div().w(px(200.0)).child(Input::new(value_input).small()))
                    .into_any_element(),
                _ => h_flex()
                    .id("prop-add")
                    .pt_0p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(|s| s.text_color(t.foreground))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_add_property(window, cx);
                    }))
                    .child(icon(IconName::Plus).xsmall())
                    .child(tr("add_property"))
                    .into_any_element(),
            };
            crate::popover::pop_in_offset(
                v_flex()
                    .pl_6()
                    .pb_1()
                    .gap_1()
                    .children(entries)
                    .child(footer),
                "props-expand",
                -5.0,
                crate::popover::POP_DURATION,
            )
        });
        v_flex()
            .mt_3()
            .pb_1()
            .border_b_1()
            .border_color(border)
            .child(header)
            .children(rows)
            .into_any_element()
    }
}
