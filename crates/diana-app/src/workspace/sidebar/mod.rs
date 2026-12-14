use super::*;

mod drag;
mod tags;
mod tree;

pub(super) use drag::DraggedTreeItem;
use drag::TreeDragPreview;

const SIDEBAR_TAB_SECONDS: f32 = 0.20;

/// What the sidebar lists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarTab {
    Notes,
    Tags,
}

pub(super) struct SidebarState {
    /// Folders the user has opened.
    pub(super) expanded: HashSet<PathBuf>,
    /// The search box and what is typed in it.
    pub(super) search: Entity<InputState>,
    pub(super) query: String,
    /// Folders closed by hand while a search is showing.
    pub(super) search_collapsed: HashSet<PathBuf>,
    _search_sub: Subscription,
    /// What the sidebar lists: the notes of the vault, or its tags.
    pub(super) tab: SidebarTab,
    /// Sliding indicator for the Notes / Tags segmented tab control (0 = Notes, 1 = Tags).
    tab_anim: Anim,
    /// Scroll handle for the sidebar note tree, used to lock the sliding selection pill on scroll.
    pub(super) tree_scroll: UniformListScrollHandle,
    /// Scroll handle for the Tags overview list so switching tabs preserves scroll position.
    tag_scroll: UniformListScrollHandle,
    /// Scroll handle for the selected tag's notes list.
    tag_notes_scroll: UniformListScrollHandle,
    /// Smoothed row index of the selected note highlight pill (multiplied by `uniform_list`'s
    /// actual measured row height at paint time so DPI rounding never causes vertical drift).
    tree_sel_idx: Option<f32>,
    tree_sel_target: f32,
    tree_sel_row_count: usize,
    /// The tag whose notes the Tags tab lists.
    pub(super) selected_tag: Option<String>,
    /// Retained during the Pop transition back to the tag list so the outgoing detail view stays visible.
    last_selected_tag: Option<String>,
    /// Push/Pop slide inside the Tags tab (0 = tag list, 1 = selected tag's notes).
    tag_drill_anim: Anim,
    /// A tag was clicked in the text; the sidebar shows it on the next frame (it needs the window).
    pending_tag: Option<String>,
}

impl SidebarState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let search = i18n::input("search_notes", window, cx);
        let search_sub = cx.subscribe(&search, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.sidebar.query = state.read(cx).value().to_string();
                this.sidebar.search_collapsed.clear();
                cx.notify();
            }
        });
        Self {
            expanded: HashSet::new(),
            search,
            query: String::new(),
            search_collapsed: HashSet::new(),
            _search_sub: search_sub,
            tab: SidebarTab::Notes,
            tab_anim: Anim::new(SIDEBAR_TAB_SECONDS),
            tree_scroll: UniformListScrollHandle::new(),
            tag_scroll: UniformListScrollHandle::new(),
            tag_notes_scroll: UniformListScrollHandle::new(),
            tree_sel_idx: None,
            tree_sel_target: 0.0,
            tree_sel_row_count: 0,
            selected_tag: None,
            last_selected_tag: None,
            tag_drill_anim: Anim::new(SIDEBAR_TAB_SECONDS),
            pending_tag: None,
        }
    }

    pub(super) fn reset_for_vault(&mut self) {
        self.tab = SidebarTab::Notes;
        self.tab_anim.reset();
        self.selected_tag = None;
        self.last_selected_tag = None;
        self.tag_drill_anim.reset();
        self.expanded.clear();
        self.search_collapsed.clear();
    }

    pub(super) fn apply_pending_tag(&mut self) -> bool {
        let Some(tag) = self.pending_tag.take() else {
            return false;
        };
        self.tab = SidebarTab::Tags;
        self.last_selected_tag = Some(tag.clone());
        self.selected_tag = Some(tag);
        // Jump straight to the tag's notes so only the primary Notes -> Tags slide plays.
        self.tag_drill_anim.snap(true);
        true
    }

    pub(super) fn advance_animations(&mut self, dt: f32) -> bool {
        let moving_tab = self.tab_anim.step(dt);
        let moving_tag_drill = self.tag_drill_anim.step(dt);
        if !moving_tag_drill && self.selected_tag.is_none() {
            self.last_selected_tag = None;
        }
        let moving_tree_sel = if let Some(cur) = self.tree_sel_idx.as_mut() {
            let diff = self.tree_sel_target - *cur;
            if diff.abs() < 0.01 {
                *cur = self.tree_sel_target;
                false
            } else {
                let factor = 1.0 - (-22.0 * dt).exp();
                *cur += diff * factor;
                true
            }
        } else {
            false
        };
        moving_tab || moving_tag_drill || moving_tree_sel
    }
}

impl Workspace {
    pub(super) fn toggle_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        // while searching, folders open and close on their own list so the normal one is kept
        let set = if self.sidebar.query.trim().is_empty() {
            &mut self.sidebar.expanded
        } else {
            &mut self.sidebar.search_collapsed
        };
        if !set.remove(path) {
            set.insert(path.to_path_buf());
        }
        cx.notify();
    }

    pub(super) fn open_menu(&mut self, note: Note, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.overlays.menu = Some((note, at));
        cx.notify();
    }

    /// The line under the note's title: its folder and whether it is saved.
    pub(super) fn subtitle(&self) -> String {
        let folder = self.folder_label();
        if self.session.editor().is_some() {
            format!("{folder} · {}", tr(self.session.save.label_key()))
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
        let (Some(note), Some(vault)) = (self.session.selected(), &self.vault) else {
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
        let tab_t = self.sidebar.tab_anim.eased();
        let tab_item = |id: &'static str, label: &'static str, tab: SidebarTab| {
            let active = self.sidebar.tab == tab;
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
                    if this.sidebar.tab != tab {
                        this.sidebar.tab = tab;
                        this.sidebar.tab_anim.set_target(tab == SidebarTab::Tags);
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
        let want_tags = self.sidebar.tab == SidebarTab::Tags;
        if self.sidebar.tab_anim.target_on() != want_tags {
            self.sidebar.tab_anim.set_target(want_tags);
            self.schedule_animation(window, cx);
        }
        let tab_t = self.sidebar.tab_anim.eased();
        let show_notes = tab_t < 1.0;
        let show_tags = tab_t > 0.0;
        let tags_pane = show_tags.then(|| self.render_tag_list(window, cx));
        let searching = !self.sidebar.query.trim().is_empty();
        let tree_rows = match &self.tree {
            Some(tree) if show_notes && searching => {
                filter_rows(tree, &self.sidebar.query, &self.sidebar.search_collapsed)
            }
            Some(tree) if show_notes => visible_rows(tree, &self.sidebar.expanded),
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
                let sel = self.session.selected()?;
                let root = self.vault.as_ref()?.root();
                active_folder_range(&rows, &sel.path, root)
            })
            .flatten();
        let selected_idx = show_notes
            .then(|| {
                let sel = self.session.selected()?;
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
                let row_count_changed = row_count != self.sidebar.tree_sel_row_count;
                self.sidebar.tree_sel_row_count = row_count;
                match self.sidebar.tree_sel_idx {
                    Some(cur) if !row_count_changed && (cur - target).abs() <= 12.0 => {
                        self.sidebar.tree_sel_target = target;
                        if (cur - target).abs() > 0.01 {
                            self.schedule_animation(window, cx);
                        }
                        Some(cur)
                    }
                    _ => {
                        self.sidebar.tree_sel_idx = Some(target);
                        self.sidebar.tree_sel_target = target;
                        Some(target)
                    }
                }
            }
            None => {
                self.sidebar.tree_sel_row_count = row_count;
                self.sidebar.tree_sel_idx = None;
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
                        Input::new(&self.sidebar.search)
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
                                                    this.session.selected(),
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
                            let tree_scroll_paint = self.sidebar.tree_scroll.clone();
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
                                            .track_scroll(&self.sidebar.tree_scroll)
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
