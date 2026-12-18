use super::*;

/// One keyboard-selectable row inside the open block menu.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BlockMenuItem {
    EditDrawing(PathBuf),
    EnlargeImage(usize),
    CardOpen(String),
    CardCopy(String),
    CardEdit(usize),
    CardRefresh(usize),
    CardStyleMenu,
    CardToLink(usize),
    CalloutSettings,
    TurnIntoMenu,
    MoveUp(usize),
    MoveDown(usize),
    CopyBlock(usize),
    DeleteBlock(usize),
    Back(BlockMenuPage),
    TurnInto(usize, diana_core::block_edit::TurnInto),
    SetCardStyle(usize, Option<diana_core::card::CardStyle>),
}

const CARD_STYLE_CHOICES: [Option<diana_core::card::CardStyle>; 6] = [
    None,
    Some(diana_core::card::CardStyle::Classic),
    Some(diana_core::card::CardStyle::Compact),
    Some(diana_core::card::CardStyle::Banner),
    Some(diana_core::card::CardStyle::Media),
    Some(diana_core::card::CardStyle::Minimal),
];

const TURN_INTO_TARGETS: [(&str, IconName, &str, diana_core::block_edit::TurnInto); 10] = [
    (
        "turn-p",
        IconName::Pilcrow,
        "turn_paragraph",
        diana_core::block_edit::TurnInto::Paragraph,
    ),
    (
        "turn-h1",
        IconName::Heading1,
        "slash.h1",
        diana_core::block_edit::TurnInto::Heading(1),
    ),
    (
        "turn-h2",
        IconName::Heading2,
        "slash.h2",
        diana_core::block_edit::TurnInto::Heading(2),
    ),
    (
        "turn-h3",
        IconName::Heading3,
        "slash.h3",
        diana_core::block_edit::TurnInto::Heading(3),
    ),
    (
        "turn-ul",
        IconName::List,
        "slash.bullet",
        diana_core::block_edit::TurnInto::Bullet,
    ),
    (
        "turn-ol",
        IconName::ListOrdered,
        "slash.numbered",
        diana_core::block_edit::TurnInto::Numbered,
    ),
    (
        "turn-task",
        IconName::ListChecks,
        "slash.task",
        diana_core::block_edit::TurnInto::Task,
    ),
    (
        "turn-quote",
        IconName::Quote,
        "slash.quote",
        diana_core::block_edit::TurnInto::Quote,
    ),
    (
        "turn-callout",
        IconName::Info,
        "slash.callout",
        diana_core::block_edit::TurnInto::Callout,
    ),
    (
        "turn-code",
        IconName::Code,
        "slash.code",
        diana_core::block_edit::TurnInto::CodeBlock,
    ),
];

impl Workspace {
    fn render_card_style_menu(
        &self,
        start: usize,
        active_style: Option<diana_core::card::CardStyle>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = cx.theme();
        let (muted, hover, fg, border, radius) = (
            t.muted_foreground,
            t.list_hover,
            t.foreground,
            t.border,
            t.radius,
        );
        let head = h_flex()
            .w_full()
            .h(px(26.0))
            .px_1()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .id("card-style-back")
                    .px_1()
                    .py_0p5()
                    .gap_0p5()
                    .items_center()
                    .rounded(radius)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |d| d.bg(hover).text_color(fg))
                    .child(icon(IconName::ChevronLeft).size(px(13.0)))
                    .child(tr("block_menu_back"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.overlays.block_menu_page = BlockMenuPage::Actions;
                        this.overlays.block_menu_selected = 0;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(fg)
                    .truncate()
                    .child(tr("card_menu_style")),
            );
        let selected_row = self.overlays.block_menu_selected;
        v_flex()
            .child(head)
            .child(div().my_1().h(px(1.0)).bg(border))
            .children(
                CARD_STYLE_CHOICES
                    .into_iter()
                    .enumerate()
                    .map(|(idx, choice)| {
                        let selected = active_style == choice;
                        let focused = idx == selected_row;
                        block_menu_row(
                            ("block-card-style", idx),
                            IconName::LayoutDashboard,
                            tr(card_style_label(choice)),
                            cx,
                        )
                        .when(focused, |row| row.bg(hover))
                        .when(selected, |row| {
                            row.child(icon(IconName::Check).size(px(14.0)))
                        })
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.overlays.block_menu = None;
                                if let Some(editor) = this.session.editor().cloned() {
                                    editor.update(cx, |e, cx| e.set_card_style(start, choice, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            },
                        ))
                    }),
            )
            .into_any_element()
    }

    /// Returns the ordered keyboard-selectable items for the currently open block menu page.
    fn block_menu_items(&self, cx: &App) -> Vec<BlockMenuItem> {
        let Some((index, _)) = self.overlays.block_menu else {
            return Vec::new();
        };
        let Some(editor) = self.session.editor().map(|e| e.read(cx)) else {
            return Vec::new();
        };
        let (up, down) = editor.block_moves(index);
        let convertible = editor.block_can_turn_into(index);
        let callout = editor.callout_for_block(index);
        let card = editor.card_for_block(index);
        let drawing = editor.editable_canvas_for_block(index);
        match self.overlays.block_menu_page {
            BlockMenuPage::Convert if convertible => {
                let mut items = vec![BlockMenuItem::Back(BlockMenuPage::Actions)];
                items.extend(
                    TURN_INTO_TARGETS
                        .iter()
                        .map(|(_, _, _, target)| BlockMenuItem::TurnInto(index, *target)),
                );
                items
            }
            BlockMenuPage::CardStyle => {
                if let Some(card) = card {
                    CARD_STYLE_CHOICES
                        .iter()
                        .map(|choice| BlockMenuItem::SetCardStyle(card.range.start, *choice))
                        .collect()
                } else {
                    Vec::new()
                }
            }
            BlockMenuPage::Callout | BlockMenuPage::CalloutType | BlockMenuPage::CalloutFold
                if callout.is_some() =>
            {
                Vec::new()
            }
            _ => {
                let mut items = Vec::new();
                if let Some(path) = drawing {
                    items.push(BlockMenuItem::EditDrawing(path));
                    items.push(BlockMenuItem::EnlargeImage(index));
                }
                if let Some(card) = card {
                    items.push(BlockMenuItem::CardOpen(card.data.url.clone()));
                    items.push(BlockMenuItem::CardCopy(card.data.url));
                    items.push(BlockMenuItem::CardEdit(card.range.start));
                    items.push(BlockMenuItem::CardRefresh(card.range.start));
                    items.push(BlockMenuItem::CardStyleMenu);
                    items.push(BlockMenuItem::CardToLink(card.range.start));
                }
                if callout.is_some() {
                    items.push(BlockMenuItem::CalloutSettings);
                }
                if convertible {
                    items.push(BlockMenuItem::TurnIntoMenu);
                }
                if up {
                    items.push(BlockMenuItem::MoveUp(index));
                }
                if down {
                    items.push(BlockMenuItem::MoveDown(index));
                }
                items.push(BlockMenuItem::CopyBlock(index));
                items.push(BlockMenuItem::DeleteBlock(index));
                items
            }
        }
    }

    fn run_block_menu_item(
        &mut self,
        item: BlockMenuItem,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let mut closed = false;
        match item {
            BlockMenuItem::EditDrawing(path) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(window) = window {
                    self.open_existing_canvas(path, window, cx);
                } else {
                    self.overlays.pending_edit_drawing = Some(path);
                }
            }
            BlockMenuItem::EnlargeImage(idx) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| {
                        e.enlarge_block(idx, cx);
                    });
                }
            }
            BlockMenuItem::CardOpen(url) => {
                self.overlays.block_menu = None;
                closed = true;
                cx.open_url(&url);
            }
            BlockMenuItem::CardCopy(url) => {
                self.overlays.block_menu = None;
                closed = true;
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(url));
            }
            BlockMenuItem::CardEdit(start) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.edit_card_source(start, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::CardRefresh(start) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.refresh_card(start, cx));
                }
            }
            BlockMenuItem::CardStyleMenu => {
                self.overlays.block_menu_page = BlockMenuPage::CardStyle;
                self.overlays.block_menu_selected = 0;
            }
            BlockMenuItem::CardToLink(start) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.convert_card_to_link(start, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::CalloutSettings => {
                self.overlays.block_menu_page = BlockMenuPage::Callout;
                self.overlays.block_menu_selected = 0;
            }
            BlockMenuItem::TurnIntoMenu => {
                self.overlays.block_menu_page = BlockMenuPage::Convert;
                self.overlays.block_menu_selected = 1;
            }
            BlockMenuItem::MoveUp(index) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.move_block(index, index.saturating_sub(1), cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::MoveDown(index) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.move_block(index, index + 2, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::CopyBlock(index) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| {
                        e.copy_block(index, cx);
                    });
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::DeleteBlock(index) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.delete_block(index, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::Back(page) => {
                self.overlays.block_menu_page = page;
                self.overlays.block_menu_selected = 0;
            }
            BlockMenuItem::TurnInto(index, target) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.turn_block_into(index, target, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
            BlockMenuItem::SetCardStyle(start, choice) => {
                self.overlays.block_menu = None;
                closed = true;
                if let Some(editor) = self.session.editor().cloned() {
                    editor.update(cx, |e, cx| e.set_card_style(start, choice, cx));
                }
                if let Some(window) = window {
                    self.focus_editor_or_root(window, cx);
                }
            }
        }
        if closed && let Some(editor) = self.session.editor() {
            editor.update(cx, |e, cx| e.set_highlighted_block(None, cx));
        }
        cx.notify();
    }

    pub(in crate::workspace) fn handle_block_menu_key(
        &mut self,
        key: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.overlays.block_menu.is_none() {
            return false;
        }
        match key {
            "up" | "down" => {
                let items = self.block_menu_items(cx);
                if items.is_empty() {
                    return false;
                }
                let len = items.len();
                let cur = self.overlays.block_menu_selected.min(len - 1);
                self.overlays.block_menu_selected = if key == "up" {
                    (cur + len - 1) % len
                } else {
                    (cur + 1) % len
                };
                cx.notify();
                true
            }
            "enter" => {
                let items = self.block_menu_items(cx);
                if let Some(item) = items
                    .get(
                        self.overlays
                            .block_menu_selected
                            .min(items.len().saturating_sub(1)),
                    )
                    .cloned()
                {
                    self.run_block_menu_item(item, window, cx);
                    return true;
                }
                false
            }
            "right" => {
                let items = self.block_menu_items(cx);
                if let Some(
                    item @ (BlockMenuItem::TurnIntoMenu
                    | BlockMenuItem::CardStyleMenu
                    | BlockMenuItem::CalloutSettings),
                ) = items
                    .get(
                        self.overlays
                            .block_menu_selected
                            .min(items.len().saturating_sub(1)),
                    )
                    .cloned()
                {
                    self.run_block_menu_item(item, window, cx);
                    return true;
                }
                false
            }
            "left" => {
                let back = match self.overlays.block_menu_page {
                    BlockMenuPage::Actions => return false,
                    BlockMenuPage::Convert | BlockMenuPage::CardStyle | BlockMenuPage::Callout => {
                        BlockMenuPage::Actions
                    }
                    BlockMenuPage::CalloutType | BlockMenuPage::CalloutFold => {
                        BlockMenuPage::Callout
                    }
                };
                self.overlays.block_menu_page = back;
                self.overlays.block_menu_selected = 0;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(in crate::workspace) fn render_block_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let (index, at) = self.overlays.block_menu?;
        let editor = self.session.editor()?.read(cx);
        let (up, down) = editor.block_moves(index);
        let convertible = editor.block_can_turn_into(index);
        let callout = editor.callout_for_block(index);
        let card = editor.card_for_block(index);
        let drawing = editor.editable_canvas_for_block(index);
        let t = cx.theme();
        let (border, muted, hover) = (t.border, t.muted_foreground, t.list_hover);
        let selected_row = self.overlays.block_menu_selected;
        let action_row = |id, icon_name, label, focused: bool, cx: &mut Context<Self>| {
            block_menu_row(id, icon_name, label, cx)
                .when(focused, |row| row.bg(hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.overlays.block_menu = None;
                    if let Some(editor) = this.session.editor().cloned() {
                        editor.update(cx, |editor, cx| match id {
                            "block-clip" => {
                                editor.copy_block(index, cx);
                            }
                            "block-up" => editor.move_block(index, index.saturating_sub(1), cx),
                            "block-down" => editor.move_block(index, index + 2, cx),
                            _ => editor.delete_block(index, cx),
                        });
                    }
                    this.focus_editor_or_root(window, cx);
                    cx.notify();
                }))
        };
        let actions = |cx: &mut Context<Self>| {
            let mut row_idx = 0usize;
            let mut next_focused = || {
                let is_sel = row_idx == selected_row;
                row_idx += 1;
                is_sel
            };
            v_flex()
                .when_some(drawing.clone(), |menu, path| {
                    let f_edit = next_focused();
                    let f_enlarge = next_focused();
                    menu.child(
                        block_menu_row(
                            "block-edit-drawing",
                            IconName::PenTool,
                            tr("canvas_edit_drawing"),
                            cx,
                        )
                        .when(f_edit, |row| row.bg(hover))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.overlays.block_menu = None;
                                if let Some(editor) = this.session.editor() {
                                    editor.update(cx, |e, cx| e.set_highlighted_block(None, cx));
                                }
                                this.open_existing_canvas(path.clone(), window, cx);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        block_menu_row(
                            "block-enlarge-drawing",
                            IconName::Maximize2,
                            tr("canvas_view_lightbox"),
                            cx,
                        )
                        .when(f_enlarge, |row| row.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.block_menu = None;
                            if let Some(editor) = this.session.editor().cloned() {
                                editor.update(cx, |e, cx| {
                                    e.set_highlighted_block(None, cx);
                                    e.enlarge_block(index, cx);
                                });
                            }
                            cx.notify();
                        })),
                    )
                })
                .when_some(card.clone(), |menu, card| {
                    let start = card.range.start;
                    let url_open = card.data.url.clone();
                    let url_copy = card.data.url.clone();
                    let style_label = tr(card_style_label(card.data.style));
                    let f_open = next_focused();
                    let f_copy = next_focused();
                    let f_edit = next_focused();
                    let f_refresh = next_focused();
                    let f_style = next_focused();
                    let f_link = next_focused();
                    menu.child(
                        block_menu_row(
                            "block-card-open",
                            IconName::ExternalLink,
                            tr("card_menu_open"),
                            cx,
                        )
                        .when(f_open, |row| row.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.block_menu = None;
                            cx.open_url(&url_open);
                            cx.notify();
                        })),
                    )
                    .child(
                        block_menu_row("block-card-copy", IconName::Copy, tr("card_menu_copy"), cx)
                            .when(f_copy, |row| row.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.overlays.block_menu = None;
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    url_copy.clone(),
                                ));
                                cx.notify();
                            })),
                    )
                    .child(
                        block_menu_row("block-card-edit", IconName::Code, tr("card_menu_edit"), cx)
                            .when(f_edit, |row| row.bg(hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.overlays.block_menu = None;
                                if let Some(editor) = this.session.editor().cloned() {
                                    editor.update(cx, |e, cx| e.edit_card_source(start, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        block_menu_row(
                            "block-card-refresh",
                            IconName::RefreshCw,
                            tr("card_menu_refresh"),
                            cx,
                        )
                        .when(f_refresh, |row| row.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.block_menu = None;
                            if let Some(editor) = this.session.editor().cloned() {
                                editor.update(cx, |e, cx| e.refresh_card(start, cx));
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        block_menu_row(
                            "block-card-style-menu",
                            IconName::LayoutDashboard,
                            tr("card_menu_style"),
                            cx,
                        )
                        .when(f_style, |row| row.bg(hover))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .truncate()
                                .max_w(px(96.0))
                                .child(style_label),
                        )
                        .child(
                            icon(IconName::ChevronRight)
                                .size(px(14.0))
                                .text_color(muted),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlays.block_menu_page = BlockMenuPage::CardStyle;
                            this.overlays.block_menu_selected = 0;
                            cx.notify();
                        })),
                    )
                    .child(
                        block_menu_row(
                            "block-card-to-link",
                            IconName::Link,
                            tr("card_menu_to_link"),
                            cx,
                        )
                        .when(f_link, |row| row.bg(hover))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.overlays.block_menu = None;
                                if let Some(editor) = this.session.editor().cloned() {
                                    editor.update(cx, |e, cx| e.convert_card_to_link(start, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            },
                        )),
                    )
                })
                .when(callout.is_some(), |menu| {
                    let focused = next_focused();
                    menu.child(
                        block_menu_row(
                            "block-callout-settings",
                            IconName::Settings,
                            tr("block_callout_style"),
                            cx,
                        )
                        .when(focused, |row| row.bg(hover))
                        .child(icon(IconName::ChevronRight))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlays.block_menu_page = BlockMenuPage::Callout;
                            this.overlays.block_menu_selected = 0;
                            cx.notify();
                        })),
                    )
                })
                .when(convertible, |menu| {
                    let focused = next_focused();
                    menu.child(
                        block_menu_row("block-convert", IconName::RefreshCw, tr("turn_into"), cx)
                            .when(focused, |row| row.bg(hover))
                            .child(icon(IconName::ChevronRight))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlays.block_menu_page = BlockMenuPage::Convert;
                                this.overlays.block_menu_selected = 1;
                                cx.notify();
                            })),
                    )
                })
                .when(
                    convertible || callout.is_some() || card.is_some() || drawing.is_some(),
                    |menu| menu.child(div().my_1().h(px(1.0)).bg(border)),
                )
                .when(up, |menu| {
                    let focused = next_focused();
                    menu.child(action_row(
                        "block-up",
                        IconName::ArrowUp,
                        tr("move_up"),
                        focused,
                        cx,
                    ))
                })
                .when(down, |menu| {
                    let focused = next_focused();
                    menu.child(action_row(
                        "block-down",
                        IconName::ArrowDown,
                        tr("move_down"),
                        focused,
                        cx,
                    ))
                })
                .child({
                    let focused = next_focused();
                    action_row("block-clip", IconName::Copy, tr("copy_block"), focused, cx)
                })
                .child(div().my_1().h(px(1.0)).bg(border))
                .child({
                    let focused = next_focused();
                    action_row(
                        "block-delete",
                        IconName::Trash,
                        tr("delete_block"),
                        focused,
                        cx,
                    )
                })
                .into_any_element()
        };
        let page = self.overlays.block_menu_page;
        let content = if page == BlockMenuPage::Convert && convertible {
            v_flex()
                .child(
                    block_menu_row(
                        "turn-back",
                        IconName::ChevronLeft,
                        tr("block_menu_back"),
                        cx,
                    )
                    .when(selected_row == 0, |row| row.bg(hover))
                    .child(div().text_sm().child(tr("turn_into")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.overlays.block_menu_page = BlockMenuPage::Actions;
                        this.overlays.block_menu_selected = 0;
                        cx.notify();
                    })),
                )
                .children(TURN_INTO_TARGETS.into_iter().enumerate().map(
                    |(idx, (id, icon_name, label_key, target))| {
                        block_menu_row(id, icon_name, tr(label_key), cx)
                            .when(selected_row == idx + 1, |row| row.bg(hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.overlays.block_menu = None;
                                if let Some(editor) = this.session.editor().cloned() {
                                    editor.update(cx, |e, cx| e.turn_block_into(index, target, cx));
                                }
                                this.focus_editor_or_root(window, cx);
                                cx.notify();
                            }))
                    },
                ))
                .into_any_element()
        } else if matches!(
            page,
            BlockMenuPage::Callout | BlockMenuPage::CalloutType | BlockMenuPage::CalloutFold
        ) && let Some((start, header)) = callout.clone()
        {
            self.render_callout_settings(start, header, at, page, cx)
        } else if page == BlockMenuPage::CardStyle
            && let Some(card) = card.clone()
        {
            self.render_card_style_menu(card.range.start, card.data.style, cx)
        } else {
            actions(cx)
        };
        let view = window.viewport_size();
        let width = px(252.0).min((view.width - px(16.0)).max(px(0.0)));
        let block_bounds = self
            .session
            .editor()
            .and_then(|e| e.read(cx).block_vertical_bounds(index));
        let placement = place_block_menu(at, block_bounds, view, width);
        let menu = crate::popover::surface(
            v_flex()
                .id("block-menu-scroll")
                .absolute()
                .left(placement.x)
                .map(|el| match placement.y {
                    BlockMenuY::Top(top) => el.top(top),
                    BlockMenuY::Bottom(bottom) => el.bottom(bottom),
                })
                .w(width)
                .max_h(placement.max_height)
                .overflow_y_scroll()
                .p_1p5(),
            cx,
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(content)
        .with_animation(
            ("block-menu-pop", self.overlays.block_menu_seq),
            Animation::new(crate::popover::POP_DURATION)
                .with_easing(crate::popover::ease_out_cubic),
            move |menu, delta| {
                let menu = menu.left(placement.x + placement.slide_x * (1.0 - delta));
                let menu = match placement.y {
                    BlockMenuY::Top(top) => menu.top(top + placement.slide_y * (1.0 - delta)),
                    BlockMenuY::Bottom(bottom) => {
                        menu.bottom(bottom - placement.slide_y * (1.0 - delta))
                    }
                };
                menu.opacity(delta)
            },
        );
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.overlays.block_menu = None;
                cx.notify();
            };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close))
                .on_mouse_down(MouseButton::Right, cx.listener(close))
                .child(menu),
        )
    }
}
