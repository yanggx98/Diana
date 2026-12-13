use super::*;

mod drag;
mod tags;
mod tree;

pub(super) use drag::DraggedTreeItem;
use drag::TreeDragPreview;

impl Workspace {
    pub(super) fn toggle_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        // while searching, folders open and close on their own list so the normal one is kept
        let set = if self.query.trim().is_empty() {
            &mut self.expanded
        } else {
            &mut self.search_collapsed
        };
        if !set.remove(path) {
            set.insert(path.to_path_buf());
        }
        cx.notify();
    }

    pub(super) fn open_menu(&mut self, note: Note, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some((note, at));
        cx.notify();
    }

    /// The line under the note's title: its folder and whether it is saved.
    pub(super) fn subtitle(&self) -> String {
        let folder = self.folder_label();
        if self.editor.is_some() {
            format!("{folder} · {}", tr(self.save.label_key()))
        } else {
            folder
        }
    }

    /// The name of the folder the selected note is in (or the vault's name for a top-level note).
    fn folder_label(&self) -> String {
        let vault_name = self
            .vault
            .as_ref()
            .and_then(|v| v.root().file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (Some(note), Some(vault)) = (&self.selected, &self.vault) else {
            return vault_name;
        };
        vault
            .relative_path(note)
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(vault_name)
    }

    /// Segmented Notes / Tags tab switcher with a sliding pill matching the Source / Live style.
    fn render_sidebar_tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let fg = t.foreground;
        let muted = t.muted_foreground;
        let tab_t = self.sidebar_tab_anim.eased();
        let tab_item = |id: &'static str, label: &'static str, tab: SidebarTab| {
            let active = self.sidebar_tab == tab;
            let weight = if tab == SidebarTab::Tags {
                tab_t
            } else {
                1.0 - tab_t
            };
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(SIDEBAR_TAB_WIDTH))
                .h(px(22.0))
                .rounded(px(4.5))
                .cursor_pointer()
                .text_xs()
                .text_color(muted.blend(fg.opacity(weight)))
                .when(!active, |d| d.hover(move |d| d.text_color(fg)))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.sidebar_tab != tab {
                        this.sidebar_tab = tab;
                        this.sidebar_tab_anim.set_target(tab == SidebarTab::Tags);
                        this.kick_animation(window, cx);
                    }
                }))
        };
        h_flex()
            .relative()
            .p(px(2.0))
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .items_center()
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(px(2.0 + SIDEBAR_TAB_WIDTH * tab_t))
                    .w(px(SIDEBAR_TAB_WIDTH))
                    .h(px(22.0))
                    .rounded(px(4.5))
                    .bg(t.secondary_active),
            )
            .child(tab_item("tab-notes", tr("notes"), SidebarTab::Notes))
            .child(tab_item("tab-tags", tr("tags"), SidebarTab::Tags))
    }

    pub(super) fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let want_tags = self.sidebar_tab == SidebarTab::Tags;
        if self.sidebar_tab_anim.target_on() != want_tags {
            self.sidebar_tab_anim.set_target(want_tags);
            self.schedule_animation(window, cx);
        }
        let tab_t = self.sidebar_tab_anim.eased();
        let show_notes = tab_t < 1.0;
        let show_tags = tab_t > 0.0;
        let tags_pane = show_tags.then(|| self.render_tag_list(window, cx));
        let searching = !self.query.trim().is_empty();
        let tree_rows = match &self.tree {
            Some(tree) if show_notes && searching => {
                filter_rows(tree, &self.query, &self.search_collapsed)
            }
            Some(tree) if show_notes => visible_rows(tree, &self.expanded),
            _ => Vec::new(),
        };
        let mut rows: Vec<SidebarRow> = tree_rows.iter().cloned().map(SidebarRow::Tree).collect();
        if show_notes
            && let Some(rename) = self.rename.as_ref()
            && let RenameTarget::NewFolder(parent) = &rename.target
        {
            let (idx, depth) =
                new_folder_insert_pos(&tree_rows, parent, self.vault.as_ref().map(Vault::root));
            rows.insert(
                idx,
                SidebarRow::NewFolder {
                    depth,
                    input: rename.input.clone(),
                },
            );
        }
        let row_count = rows.len();
        let folder_tint_range = show_notes
            .then(|| {
                let sel = self.selected.as_ref()?;
                let root = self.vault.as_ref()?.root();
                active_folder_range(&rows, &sel.path, root)
            })
            .flatten();
        let selected_idx = show_notes
            .then(|| {
                let sel = self.selected.as_ref()?;
                rows.iter().position(|r| {
                    matches!(
                        r,
                        SidebarRow::Tree(tr)
                            if matches!(tr.kind, TreeRowKind::Note) && tr.path == sel.path
                    )
                })
            })
            .flatten();
        let tree_sel_idx = match selected_idx {
            Some(idx) => {
                let target = idx as f32;
                let row_count_changed = row_count != self.tree_sel_row_count;
                self.tree_sel_row_count = row_count;
                match self.tree_sel_idx {
                    Some(cur) if !row_count_changed && (cur - target).abs() <= 12.0 => {
                        self.tree_sel_target = target;
                        if (cur - target).abs() > 0.01 {
                            self.schedule_animation(window, cx);
                        }
                        Some(cur)
                    }
                    _ => {
                        self.tree_sel_idx = Some(target);
                        self.tree_sel_target = target;
                        Some(target)
                    }
                }
            }
            None => {
                self.tree_sel_row_count = row_count;
                self.tree_sel_idx = None;
                None
            }
        };
        let empty = self.tree.is_some() && rows.is_empty();
        let loading = self.tree.is_none() && self.status.is_none();
        let rows = Rc::new(rows);
        let vault_name = self
            .vault
            .as_ref()
            .and_then(|v| v.root().file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr("open_folder_label").to_owned());
        let empty_text = if searching {
            tr("no_matching_notes")
        } else {
            tr("no_notes")
        };
        let t = cx.theme();
        let hint = |text: &'static str| {
            div()
                .px_2()
                .py_2()
                .text_sm()
                .text_color(t.muted_foreground)
                .child(text)
        };

        let header_pl = top_bar_left_pad(cfg!(target_os = "macos"), window.is_fullscreen(), 0.0);

        v_flex()
            .flex_none()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.sidebar_border)
            // the same height as the title bar beside it
            .child(
                h_flex()
                    .items_center()
                    .h(px(34.0))
                    .flex_none()
                    .pl(px(header_pl))
                    .pr(px(HEADER_PAD_X))
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div().occlude().min_w(px(0.0)).child(
                            Button::new("open-folder")
                                .ghost()
                                .small()
                                .max_w_full()
                                .tooltip(tr("open_folder"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.choose_folder(window, cx)
                                    }),
                                )
                                .child(
                                    h_flex()
                                        .min_w(px(0.0))
                                        .gap_2()
                                        .items_center()
                                        .child(icon(IconName::Folder))
                                        .child(
                                            div()
                                                .min_w(px(0.0))
                                                .text_sm()
                                                .font_medium()
                                                .truncate()
                                                .child(vault_name),
                                        ),
                                ),
                        ),
                    ),
            )
            // the same height as the format toolbar beside it
            .child(
                h_flex()
                    .items_center()
                    .h(px(40.0))
                    .flex_none()
                    .px_2()
                    .child(
                        Input::new(&self.search)
                            .small()
                            .cleanable(true)
                            .prefix(icon(IconName::Search)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .p_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .pl_1()
                            .pt_1()
                            .child(self.render_sidebar_tabs(cx))
                            .child(
                                h_flex()
                                    .gap_0p5()
                                    .child(
                                        icon_button("search-vault", IconName::TextSearch)
                                            .tooltip(tr("vault_search"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_search(window, cx)
                                            })),
                                    )
                                    .child(
                                        icon_button("new-folder", IconName::FolderPlus)
                                            .tooltip(tr("new_folder"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let Some(vault) = this.vault.as_ref() else {
                                                    return;
                                                };
                                                let parent = target_folder(
                                                    this.selected.as_ref(),
                                                    vault.root(),
                                                );
                                                this.start_new_folder(parent, window, cx)
                                            })),
                                    )
                                    .child(
                                        icon_button("new-note", IconName::Plus)
                                            .tooltip(tr("new_note"))
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.new_note(cx)),
                                            ),
                                    ),
                            ),
                    )
                    .child({
                        let notes_pane = show_notes.then(|| {
                            let inline_rename_error =
                                self.rename.as_ref().and_then(|r| r.error.clone());
                            let danger = t.danger;
                            let selected_bg = t.sidebar_accent;
                            let folder_tint_bg = t.sidebar_accent.opacity(0.45);
                            let radius = t.radius;
                            let tree_scroll_paint = self.tree_scroll.clone();
                            let sel_pill = (folder_tint_range.is_some() || tree_sel_idx.is_some())
                                .then(|| {
                                    canvas(
                                        |bounds, _, _| bounds,
                                        move |bounds, _, window, _| {
                                            let state = tree_scroll_paint.0.borrow();
                                            let offset_y = state.base_handle.offset().y;
                                            // `ItemSize.contents.height` is `item_height * row_count`
                                            // (`ItemSize.item` is the viewport size, not a row).
                                            let stride = state
                                                .last_item_size
                                                .filter(|_| row_count > 0)
                                                .map(|s| s.contents.height / row_count as f32)
                                                .filter(|h| *h > Pixels::ZERO)
                                                .unwrap_or(px(TREE_ROW_STRIDE));
                                            drop(state);
                                            window.with_content_mask(
                                                Some(gpui::ContentMask { bounds }),
                                                |window| {
                                                    if let Some((start, end)) = folder_tint_range {
                                                        let top = bounds.origin.y
                                                            + stride * start as f32
                                                            + px(TREE_ROW_PAD_Y)
                                                            + offset_y;
                                                        let h = (stride * (end - start + 1) as f32
                                                            - px(TREE_ROW_PAD_Y * 2.0))
                                                        .max(px(TREE_ROW_HEIGHT));
                                                        let rect = gpui::Bounds::new(
                                                            gpui::point(bounds.origin.x, top),
                                                            gpui::size(bounds.size.width, h),
                                                        );
                                                        if rect.bottom() >= bounds.top()
                                                            && rect.top() <= bounds.bottom()
                                                        {
                                                            let mut q =
                                                                gpui::fill(rect, folder_tint_bg);
                                                            q.corner_radii =
                                                                gpui::Corners::all(radius);
                                                            window.paint_quad(q);
                                                        }
                                                    }
                                                    if let Some(sel_idx) = tree_sel_idx {
                                                        let pill_top = bounds.origin.y
                                                            + stride * sel_idx
                                                            + px(TREE_ROW_PAD_Y)
                                                            + offset_y;
                                                        let pill_h = (stride
                                                            - px(TREE_ROW_PAD_Y * 2.0))
                                                        .max(px(TREE_ROW_HEIGHT));
                                                        let pill = gpui::Bounds::new(
                                                            gpui::point(bounds.origin.x, pill_top),
                                                            gpui::size(bounds.size.width, pill_h),
                                                        );
                                                        if pill.bottom() >= bounds.top()
                                                            && pill.top() <= bounds.bottom()
                                                        {
                                                            let mut q =
                                                                gpui::fill(pill, selected_bg);
                                                            q.corner_radii =
                                                                gpui::Corners::all(radius);
                                                            window.paint_quad(q);
                                                        }
                                                    }
                                                },
                                            );
                                        },
                                    )
                                    .absolute()
                                    .inset_0()
                                });
                            v_flex()
                                .flex_1()
                                .min_h(px(0.0))
                                .when_some(inline_rename_error, |d, err| {
                                    d.child(
                                        div().px_2().py_1().text_xs().text_color(danger).child(err),
                                    )
                                })
                                // only the rows in view are built, however big the vault is
                                .child({
                                    let root_drop =
                                        self.vault.as_ref().map(|v| v.root().to_path_buf());
                                    let root_border = t.primary;
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .rounded(radius)
                                        .when_some(root_drop, |d, root| {
                                            let can_drop_root = root.clone();
                                            let highlight_root = root.clone();
                                            d.can_drop(move |dragged, _, _| {
                                                dragged
                                                    .downcast_ref::<DraggedTreeItem>()
                                                    .is_some_and(|item| {
                                                        item.can_move_to(&can_drop_root)
                                                    })
                                            })
                                            .drag_over::<DraggedTreeItem>(
                                                move |style, item, _, _| {
                                                    if item.can_move_to(&highlight_root) {
                                                        style.border_1().border_color(root_border)
                                                    } else {
                                                        style
                                                    }
                                                },
                                            )
                                            .on_drop(
                                                cx.listener(
                                                    move |this, item: &DraggedTreeItem, _, cx| {
                                                        this.perform_move_tree_item(
                                                            item.clone(),
                                                            root.clone(),
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            )
                                        })
                                        .children(sel_pill)
                                        .child(
                                            uniform_list(
                                                "tree-list",
                                                row_count,
                                                cx.processor(
                                                    move |this, range: Range<usize>, _, cx| {
                                                        range
                                                            .filter_map(|i| rows.get(i).cloned())
                                                            .map(|row| this.sidebar_row(row, cx))
                                                            .collect::<Vec<_>>()
                                                    },
                                                ),
                                            )
                                            .track_scroll(&self.tree_scroll)
                                            .flex_1()
                                            .min_h(px(0.0)),
                                        )
                                })
                                .when(empty, |d| d.child(hint(empty_text)))
                                .when(loading, |d| d.child(hint("Loading…")))
                                .into_any_element()
                        });
                        match (notes_pane, tags_pane) {
                            (Some(notes), Some(tags)) => div()
                                .relative()
                                .flex_1()
                                .min_h(px(0.0))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(-tab_t))
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .child(notes),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(1.0 - tab_t))
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .child(tags),
                                )
                                .into_any_element(),
                            (Some(notes), None) => div()
                                .flex_1()
                                .min_h(px(0.0))
                                .flex()
                                .flex_col()
                                .child(notes)
                                .into_any_element(),
                            (None, Some(tags)) => div()
                                .flex_1()
                                .min_h(px(0.0))
                                .flex()
                                .flex_col()
                                .child(tags)
                                .into_any_element(),
                            (None, None) => div().flex_1().min_h(px(0.0)).into_any_element(),
                        }
                    }),
            )
            // the same height as the status bar beside it, so the two line up
            .child(
                h_flex()
                    .h(px(STATUS_BAR_HEIGHT))
                    .flex_none()
                    .px_3()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("sync-status")
                            .ghost()
                            .small()
                            .child(icon(IconName::RefreshCw))
                            .label(self.git_panel.as_ref().map_or(tr("git_panel"), |panel| {
                                panel.view.read(cx).status_label()
                            }))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.toggle_git_panel(window, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("open-settings")
                            .ghost()
                            .small()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(icon(IconName::Settings))
                                    .child(tr("settings")),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sync_settings_vault(cx);
                                crate::settings::open(cx);
                            })),
                    ),
            )
    }
}
