use super::*;

impl Workspace {
    pub(super) fn render_animated_node(
        &self,
        node: &AnimatedNode,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match node {
            AnimatedNode::Row(row) => self.sidebar_row(row.clone(), cx).into_any_element(),
            AnimatedNode::Subtree {
                progress,
                full_height,
                height,
                children,
            } => {
                let shift_y = -(1.0 - *progress) * full_height.min(TREE_ROW_STRIDE * 0.5);
                let rendered: Vec<_> = children
                    .iter()
                    .map(|child| self.render_animated_node(child, cx))
                    .collect();
                div()
                    .w_full()
                    .h(px(*height))
                    .overflow_hidden()
                    .opacity(*progress)
                    .child(v_flex().w_full().mt(px(shift_y)).children(rendered))
                    .into_any_element()
            }
        }
    }

    pub(in crate::workspace) fn sidebar_row(
        &self,
        row: SidebarRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        match row {
            SidebarRow::Tree(row) => self.tree_row(row, cx).into_any_element(),
            SidebarRow::NewFolder { depth, input } => {
                self.new_folder_row(depth, input, cx).into_any_element()
            }
        }
    }

    fn new_folder_row(
        &self,
        depth: usize,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = cx.theme();
        let row = h_flex()
            .id("sidebar-new-folder")
            .h(px(TREE_ROW_HEIGHT))
            .w_full()
            .pl(px(8.0 + depth as f32 * 14.0))
            .pr_2()
            .gap_2()
            .items_center()
            .rounded(t.radius)
            .text_sm()
            .text_color(t.sidebar_foreground)
            .child(div().w(px(14.0)).flex_shrink_0())
            .child(icon(IconName::Folder))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&input).xsmall()),
            );
        div().w_full().py(px(1.5)).child(row).into_any_element()
    }

    fn tree_row(&self, row: TreeRow, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let hover = t.list_hover;
        let id = SharedString::from(row.path.to_string_lossy().into_owned());
        let base = h_flex()
            .id(id)
            .h(px(TREE_ROW_HEIGHT))
            .w_full()
            .pl(px(8.0 + row.depth as f32 * 14.0))
            .pr_2()
            .gap_2()
            .items_center()
            .rounded(t.radius)
            .cursor_pointer()
            .text_sm()
            .text_color(t.sidebar_foreground);
        let drop_bg = t.primary.opacity(0.14);
        let drop_border = t.primary;
        let content = match row.kind {
            TreeRowKind::Folder { expanded } => {
                let editing = self
                    .rename
                    .as_ref()
                    .filter(|r| r.target.is_folder_path(&row.path))
                    .map(|r| r.input.clone());
                let folder_icon = self.note_icons.get(&row.path).cloned();
                let chevron_t = self
                    .sidebar
                    .folder_anims
                    .get(&row.path)
                    .map_or(if expanded { 1.0 } else { 0.0 }, Anim::eased);
                let is_open_folder = self.session.folder_path() == Some(row.path.as_path());
                let (toggle_path, open_path, menu_path) =
                    (row.path.clone(), row.path.clone(), row.path.clone());
                let chevron_id =
                    SharedString::from(format!("folder-chevron-{}", row.path.to_string_lossy()));
                let drag_item = DraggedTreeItem::Folder {
                    path: row.path.clone(),
                    name: row.label.clone(),
                };
                let can_drop_path = row.path.clone();
                let highlight_path = row.path.clone();
                let drop_path = row.path;
                let row_el =
                    base.when(is_open_folder, |d| d.font_medium())
                        .when(!is_open_folder, |d| d.hover(move |d| d.bg(hover)))
                        .when(editing.is_none(), |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.select_folder(open_path.clone(), cx);
                            }))
                            .on_drag(drag_item, |item, _, _, cx| {
                                cx.new(|_| TreeDragPreview {
                                    label: item.label().to_owned(),
                                    is_folder: item.is_folder(),
                                    count: item.count(),
                                })
                            })
                        })
                        .can_drop(move |dragged, _, _| {
                            dragged
                                .downcast_ref::<DraggedTreeItem>()
                                .is_some_and(|item| item.can_move_to(&can_drop_path))
                        })
                        .drag_over::<DraggedTreeItem>(move |style, item, _, _| {
                            if item.can_move_to(&highlight_path) {
                                style.bg(drop_bg).border_1().border_color(drop_border)
                            } else {
                                style
                            }
                        })
                        .on_drop(cx.listener(move |this, item: &DraggedTreeItem, _, cx| {
                            this.perform_move_tree_item(item.clone(), drop_path.clone(), cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.overlays.multi_menu = None;
                                this.overlays.folder_menu = Some((menu_path.clone(), e.position));
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id(chevron_id)
                                .w(px(20.0))
                                .h(px(24.0))
                                .ml(px(-4.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .hover(move |d| d.bg(hover))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.toggle_folder(&toggle_path, cx);
                                    this.kick_animation(window, cx);
                                }))
                                .child(icon(IconName::ChevronRight).rotate(gpui::radians(
                                    chevron_t * std::f32::consts::FRAC_PI_2,
                                ))),
                        )
                        .child(match folder_icon {
                            Some(emoji) => emoji_icon(emoji, self.display_scale, cx),
                            None => icon(if expanded {
                                IconName::FolderOpen
                            } else {
                                IconName::Folder
                            })
                            .into_any_element(),
                        });
                match editing {
                    Some(input) => row_el.child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Input::new(&input).xsmall()),
                    ),
                    None => row_el.child(div().min_w(px(0.0)).truncate().child(row.label)),
                }
            }
            TreeRowKind::Note | TreeRowKind::Board => {
                let is_board = matches!(row.kind, TreeRowKind::Board);
                let selected = self.session.selected().is_some_and(|n| n.path == row.path);
                let multi_selected = self.sidebar.selected_notes.contains(&row.path);
                let multi_bg = t.primary.opacity(0.15);
                let multi_hover = t.primary.opacity(0.22);
                let multi_border = t.primary.opacity(0.35);
                let editing = self
                    .rename
                    .as_ref()
                    .filter(|r| r.target.is_note_path(&row.path))
                    .map(|r| r.input.clone());
                let note_parent = row.path.parent().map(Path::to_path_buf);
                let note = Note {
                    path: row.path,
                    title: row.label.clone(),
                };
                let menu_note = note.clone();
                let drag_item = if multi_selected && self.sidebar.selected_notes.len() > 1 {
                    DraggedTreeItem::Notes(self.selected_tree_notes())
                } else {
                    DraggedTreeItem::Note(note.clone())
                };
                let drag_label = note.title.clone();
                let note_icon = self.note_icons.get(&note.path).cloned();
                let label = row.label;
                let row_el = base
                    .when(multi_selected, |d| {
                        d.bg(multi_bg)
                            .border_1()
                            .border_color(multi_border)
                            .hover(move |d| d.bg(multi_hover))
                    })
                    // Selected rows are highlighted by the sliding pill behind the list; keep
                    // their background steady on hover.
                    .when(!selected && !multi_selected, |d| {
                        d.hover(move |d| d.bg(hover))
                    })
                    .when(editing.is_none(), |d| {
                        d.on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                            this.click_tree_note(note.clone(), e.modifiers(), cx);
                        }))
                        .on_drag(drag_item, move |item, _, _, cx| {
                            cx.new(|_| TreeDragPreview {
                                label: drag_label.clone(),
                                is_folder: item.is_folder(),
                                count: item.count(),
                            })
                        })
                    })
                    .when_some(note_parent, |d, parent| {
                        let can_drop_parent = parent.clone();
                        let highlight_parent = parent.clone();
                        d.can_drop(move |dragged, _, _| {
                            dragged
                                .downcast_ref::<DraggedTreeItem>()
                                .is_some_and(|item| item.can_move_to(&can_drop_parent))
                        })
                        .drag_over::<DraggedTreeItem>(move |style, item, _, _| {
                            if item.can_move_to(&highlight_parent) {
                                style.border_b_2().border_color(drop_border)
                            } else {
                                style
                            }
                        })
                        .on_drop(cx.listener(
                            move |this, item: &DraggedTreeItem, _, cx| {
                                this.perform_move_tree_item(item.clone(), parent.clone(), cx);
                            },
                        ))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if this.sidebar.selected_notes.len() > 1
                                && this.sidebar.selected_notes.contains(&menu_note.path)
                            {
                                let notes = this.selected_tree_notes();
                                this.overlays.menu = None;
                                this.overlays.multi_menu = Some((notes, e.position));
                                cx.notify();
                            } else {
                                this.sidebar.selected_notes.clear();
                                this.overlays.multi_menu = None;
                                this.open_menu(menu_note.clone(), e.position, cx);
                            }
                        }),
                    )
                    .child(div().w(px(14.0)).flex_shrink_0())
                    .child(match note_icon {
                        Some(emoji) => emoji_icon(emoji, self.display_scale, cx),
                        None => icon(if is_board {
                            IconName::LayoutDashboard
                        } else {
                            IconName::FileText
                        })
                        .into_any_element(),
                    });
                match editing {
                    Some(input) => row_el.child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Input::new(&input).xsmall()),
                    ),
                    None => row_el.child(div().min_w(px(0.0)).truncate().child(label)),
                }
            }
        };
        div()
            .w_full()
            .h(px(TREE_ROW_STRIDE))
            .py(px(TREE_ROW_PAD_Y))
            .child(content)
    }
}
