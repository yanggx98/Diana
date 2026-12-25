use super::*;

mod drag;
mod tags;
mod tree;

pub(crate) use drag::DraggedTreeItem;
use drag::TreeDragPreview;

const SIDEBAR_TAB_SECONDS: f32 = 0.20;
const TREE_FOLDER_SECONDS: f32 = 0.18;

/// Visual layout tree used while one or more folders are smoothly expanding or collapsing.
enum AnimatedNode {
    Row(SidebarRow),
    Subtree {
        progress: f32,
        full_height: f32,
        height: f32,
        children: Vec<AnimatedNode>,
    },
}

impl AnimatedNode {
    fn height(&self) -> f32 {
        match self {
            Self::Row(_) => TREE_ROW_STRIDE,
            Self::Subtree { height, .. } => *height,
        }
    }
}

fn build_animated_nodes(
    rows: &[SidebarRow],
    anim_progress: &HashMap<PathBuf, f32>,
) -> Vec<AnimatedNode> {
    let mut nodes = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let row = &rows[i];
        nodes.push(AnimatedNode::Row(row.clone()));
        if let SidebarRow::Tree(tr) = row
            && matches!(tr.kind, TreeRowKind::Folder { .. })
            && let Some(&progress) = anim_progress.get(&tr.path)
        {
            let depth = tr.depth;
            let mut end = i + 1;
            while end < rows.len() && rows[end].depth() > depth {
                end += 1;
            }
            if end > i + 1 {
                let children = build_animated_nodes(&rows[i + 1..end], anim_progress);
                let full_height: f32 = children.iter().map(AnimatedNode::height).sum();
                let height = (full_height * progress).max(0.0);
                nodes.push(AnimatedNode::Subtree {
                    progress,
                    full_height,
                    height,
                    children,
                });
                i = end;
                continue;
            }
        }
        i += 1;
    }
    nodes
}

/// Visual position of a row in the animated tree: `(top_y, clip_bounds, opacity)`.
#[derive(Clone, Copy)]
struct AnimatedRowPos {
    y: f32,
    clip: Option<(f32, f32)>,
    opacity: f32,
}

fn collect_animated_row_positions(
    nodes: &[AnimatedNode],
    y: &mut f32,
    clip: Option<(f32, f32)>,
    opacity: f32,
    out: &mut Vec<AnimatedRowPos>,
) {
    for node in nodes {
        match node {
            AnimatedNode::Row(_) => {
                out.push(AnimatedRowPos {
                    y: *y,
                    clip,
                    opacity,
                });
                *y += TREE_ROW_STRIDE;
            }
            AnimatedNode::Subtree {
                progress,
                full_height,
                height,
                children,
            } => {
                let box_top = *y;
                let box_bottom = box_top + *height;
                let inner_clip = match clip {
                    Some((ct, cb)) => Some((ct.max(box_top), cb.min(box_bottom))),
                    None => Some((box_top, box_bottom)),
                };
                let shift_y = -(1.0 - *progress) * full_height.min(TREE_ROW_STRIDE * 0.5);
                let mut child_y = box_top + shift_y;
                collect_animated_row_positions(
                    children,
                    &mut child_y,
                    inner_clip,
                    opacity * *progress,
                    out,
                );
                *y = box_bottom;
            }
        }
    }
}

/// Painted backdrop geometry for the active note pill and active folder tint.
#[derive(Clone, Copy)]
struct TreePillGeometry {
    top: f32,
    height: f32,
    clip: Option<(f32, f32)>,
    opacity: f32,
}

fn collect_all_folders(folder: &Folder, out: &mut Vec<PathBuf>) {
    for sub in &folder.folders {
        out.push(sub.path.clone());
        collect_all_folders(sub, out);
    }
}

/// What the sidebar lists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarTab {
    Notes,
    Tags,
}

pub(super) struct SidebarState {
    /// Folders the user has opened.
    pub(super) expanded: HashSet<PathBuf>,
    /// Active expand/collapse animations keyed by folder path (0 = collapsed, 1 = expanded).
    pub(super) folder_anims: HashMap<PathBuf, Anim>,
    /// Multi-selected note/board paths in the sidebar file tree.
    pub(super) selected_notes: HashSet<PathBuf>,
    /// Anchor path for Shift+click range selection in the file tree.
    pub(super) selection_anchor: Option<PathBuf>,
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
                this.sidebar.folder_anims.clear();
                cx.notify();
            }
        });
        Self {
            expanded: HashSet::new(),
            folder_anims: HashMap::new(),
            selected_notes: HashSet::new(),
            selection_anchor: None,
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
        self.folder_anims.clear();
        self.selected_notes.clear();
        self.selection_anchor = None;
        self.search_collapsed.clear();
    }

    pub(super) fn prune_selected_notes(&mut self, tree: &Folder) {
        self.selected_notes.retain(|p| tree.find_entry(p).is_some());
        if self
            .selection_anchor
            .as_ref()
            .is_some_and(|p| tree.find_entry(p).is_none())
        {
            self.selection_anchor = None;
        }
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
        let mut moving_folders = false;
        self.folder_anims.retain(|_, anim| {
            let still = anim.step(dt);
            if still {
                moving_folders = true;
            }
            still
        });
        moving_tab || moving_tag_drill || moving_tree_sel || moving_folders
    }
}

impl Workspace {
    pub(super) fn toggle_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        // while searching, folders open and close on their own list so the normal one is kept
        let searching = !self.sidebar.query.trim().is_empty();
        let now_open = if searching {
            let was_closed = self.sidebar.search_collapsed.remove(path);
            if !was_closed {
                self.sidebar.search_collapsed.insert(path.to_path_buf());
            }
            was_closed
        } else {
            let was_open = self.sidebar.expanded.remove(path);
            if !was_open {
                self.sidebar.expanded.insert(path.to_path_buf());
            }
            !was_open
        };
        let anim = self
            .sidebar
            .folder_anims
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                let mut a = Anim::new(TREE_FOLDER_SECONDS);
                a.snap(!now_open);
                a
            });
        anim.set_target(now_open);
        cx.notify();
    }

    /// Expands every folder in the current vault (or search results) with a smooth animation.
    pub(super) fn expand_all_folders(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = &self.tree else {
            return;
        };
        let mut all_folders = Vec::new();
        collect_all_folders(tree, &mut all_folders);
        let searching = !self.sidebar.query.trim().is_empty();
        if searching {
            for path in self.sidebar.search_collapsed.drain() {
                let anim = self
                    .sidebar
                    .folder_anims
                    .entry(path)
                    .or_insert_with(|| Anim::new(TREE_FOLDER_SECONDS));
                anim.set_target(true);
            }
            for anim in self.sidebar.folder_anims.values_mut() {
                anim.set_target(true);
            }
        } else {
            for path in all_folders {
                if self.sidebar.expanded.insert(path.clone()) {
                    let anim = self
                        .sidebar
                        .folder_anims
                        .entry(path)
                        .or_insert_with(|| Anim::new(TREE_FOLDER_SECONDS));
                    anim.set_target(true);
                } else if let Some(anim) = self.sidebar.folder_anims.get_mut(&path) {
                    anim.set_target(true);
                }
            }
        }
        cx.notify();
    }

    /// Collapses every folder in the current vault (or search results) with a smooth animation.
    pub(super) fn collapse_all_folders(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = &self.tree else {
            return;
        };
        let mut all_folders = Vec::new();
        collect_all_folders(tree, &mut all_folders);
        let searching = !self.sidebar.query.trim().is_empty();
        if searching {
            for path in all_folders {
                if self.sidebar.search_collapsed.insert(path.clone()) {
                    let anim = self.sidebar.folder_anims.entry(path).or_insert_with(|| {
                        let mut a = Anim::new(TREE_FOLDER_SECONDS);
                        a.snap(true);
                        a
                    });
                    anim.set_target(false);
                } else if let Some(anim) = self.sidebar.folder_anims.get_mut(&path) {
                    anim.set_target(false);
                }
            }
        } else {
            let prev: Vec<PathBuf> = self.sidebar.expanded.drain().collect();
            for path in prev {
                let anim = self.sidebar.folder_anims.entry(path).or_insert_with(|| {
                    let mut a = Anim::new(TREE_FOLDER_SECONDS);
                    a.snap(true);
                    a
                });
                anim.set_target(false);
            }
            for anim in self.sidebar.folder_anims.values_mut() {
                anim.set_target(false);
            }
        }
        cx.notify();
    }

    /// Visible note and board rows in the sidebar tree, in display order.
    fn visible_tree_notes(&self) -> Vec<Note> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let searching = !self.sidebar.query.trim().is_empty();
        let rows = if searching {
            filter_rows(tree, &self.sidebar.query, &self.sidebar.search_collapsed)
        } else {
            visible_rows(tree, &self.sidebar.expanded)
        };
        rows.into_iter()
            .filter(|r| matches!(r.kind, TreeRowKind::Note | TreeRowKind::Board))
            .map(|r| Note {
                path: r.path,
                title: r.label,
            })
            .collect()
    }

    /// All currently multi-selected notes/boards in deterministic tree display order.
    pub(super) fn selected_tree_notes(&self) -> Vec<Note> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for note in self.visible_tree_notes() {
            if self.sidebar.selected_notes.contains(&note.path) && seen.insert(note.path.clone()) {
                out.push(note);
            }
        }
        if let Some(tree) = &self.tree {
            let mut extra: Vec<Note> = self
                .sidebar
                .selected_notes
                .iter()
                .filter(|p| !seen.contains(*p))
                .filter_map(|p| tree.find_entry(p).cloned())
                .collect();
            extra.sort_by(|a, b| a.path.cmp(&b.path));
            out.extend(extra);
        }
        out
    }

    /// Handles a left-click on a note/board row in the sidebar tree, supporting plain selection,
    /// Ctrl/Cmd toggle multi-select, and Shift range multi-select.
    pub(super) fn click_tree_note(
        &mut self,
        note: Note,
        modifiers: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) {
        let ctrl = modifiers.control || modifiers.secondary(cx);
        let shift = modifiers.shift;
        if shift {
            let visible = self.visible_tree_notes();
            let anchor = self
                .sidebar
                .selection_anchor
                .clone()
                .or_else(|| self.session.selected().map(|n| n.path.clone()));
            let range = anchor.as_ref().and_then(|a| {
                let ia = visible.iter().position(|n| &n.path == a)?;
                let ip = visible.iter().position(|n| n.path == note.path)?;
                Some((ia.min(ip), ia.max(ip)))
            });
            if !ctrl {
                self.sidebar.selected_notes.clear();
            }
            if let Some((lo, hi)) = range {
                for item in &visible[lo..=hi] {
                    self.sidebar.selected_notes.insert(item.path.clone());
                }
                if self.sidebar.selection_anchor.is_none() {
                    self.sidebar.selection_anchor = anchor;
                }
            } else {
                self.sidebar.selected_notes.insert(note.path.clone());
                self.sidebar.selection_anchor = Some(note.path);
            }
            cx.notify();
        } else if ctrl {
            if self.sidebar.selected_notes.is_empty() {
                if let Some(active) = self.session.selected() {
                    if active.path != note.path {
                        self.sidebar.selected_notes.insert(active.path.clone());
                        self.sidebar.selected_notes.insert(note.path.clone());
                    }
                } else {
                    self.sidebar.selected_notes.insert(note.path.clone());
                }
            } else if !self.sidebar.selected_notes.remove(&note.path) {
                self.sidebar.selected_notes.insert(note.path.clone());
            }
            self.sidebar.selection_anchor = Some(note.path);
            cx.notify();
        } else {
            self.sidebar.selected_notes.clear();
            self.sidebar.selection_anchor = Some(note.path.clone());
            self.select_note(note, cx);
        }
    }

    pub(super) fn open_menu(&mut self, note: Note, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.overlays.menu = Some((note, at));
        cx.notify();
    }

    /// Subtitle for an open folder page: relative path from the vault root (empty at root).
    pub(super) fn folder_page_subtitle(&self) -> String {
        let (Some(folder), Some(vault)) = (self.session.folder_path(), &self.vault) else {
            return String::new();
        };
        if folder == vault.root() {
            return tr("folder_vault_root").to_owned();
        }
        folder
            .parent()
            .and_then(|p| p.strip_prefix(vault.root()).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                vault
                    .root()
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
    }

    /// The line under the note's title: its folder and whether it is saved.
    pub(super) fn subtitle(&self) -> String {
        let folder = self.folder_label();
        if self.session.is_loaded() {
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
        let folder_animating = show_notes && !self.sidebar.folder_anims.is_empty();
        if folder_animating {
            self.schedule_animation(window, cx);
        }
        let mut tree_rows = match &self.tree {
            Some(tree) if show_notes && searching => {
                if folder_animating {
                    let mut effective_collapsed = self.sidebar.search_collapsed.clone();
                    for path in self.sidebar.folder_anims.keys() {
                        effective_collapsed.remove(path);
                    }
                    filter_rows(tree, &self.sidebar.query, &effective_collapsed)
                } else {
                    filter_rows(tree, &self.sidebar.query, &self.sidebar.search_collapsed)
                }
            }
            Some(tree) if show_notes => {
                if folder_animating {
                    let mut effective_expanded = self.sidebar.expanded.clone();
                    effective_expanded.extend(self.sidebar.folder_anims.keys().cloned());
                    visible_rows(tree, &effective_expanded)
                } else {
                    visible_rows(tree, &self.sidebar.expanded)
                }
            }
            _ => Vec::new(),
        };
        if folder_animating {
            for row in &mut tree_rows {
                if let TreeRowKind::Folder { expanded } = &mut row.kind {
                    *expanded = if searching {
                        !self.sidebar.search_collapsed.contains(&row.path)
                    } else {
                        self.sidebar.expanded.contains(&row.path)
                    };
                }
            }
        }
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
        let anim_nodes = folder_animating.then(|| {
            let progress: HashMap<PathBuf, f32> = self
                .sidebar
                .folder_anims
                .iter()
                .map(|(p, a)| (p.clone(), a.eased()))
                .collect();
            build_animated_nodes(&rows, &progress)
        });
        let anim_positions = anim_nodes.as_ref().map(|nodes| {
            let mut pos = Vec::with_capacity(row_count);
            let mut y = 0.0;
            collect_animated_row_positions(nodes, &mut y, None, 1.0, &mut pos);
            (pos, y)
        });
        let folder_tint_range = show_notes
            .then(|| {
                let sel = self.session.selected()?;
                let root = self.vault.as_ref()?.root();
                active_folder_range(&rows, &sel.path, root)
            })
            .flatten();
        let selected_idx = show_notes
            .then(|| {
                if let Some(sel) = self.session.selected() {
                    rows.iter().position(|r| {
                        matches!(
                            r,
                            SidebarRow::Tree(tr)
                                if matches!(tr.kind, TreeRowKind::Note | TreeRowKind::Board)
                                    && tr.path == sel.path
                        )
                    })
                } else if let Some(folder_path) = self.session.folder_path() {
                    rows.iter().position(|r| {
                        matches!(
                            r,
                            SidebarRow::Tree(tr)
                                if matches!(tr.kind, TreeRowKind::Folder { .. })
                                    && tr.path == folder_path
                        )
                    })
                } else {
                    None
                }
            })
            .flatten();
        let tree_sel_idx = match selected_idx {
            Some(idx) => {
                let target = idx as f32;
                let row_count_changed = row_count != self.sidebar.tree_sel_row_count;
                self.sidebar.tree_sel_row_count = row_count;
                match self.sidebar.tree_sel_idx {
                    Some(cur)
                        if !folder_animating
                            && !row_count_changed
                            && (cur - target).abs() <= 12.0 =>
                    {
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
        let anim_sel_pill = anim_positions.as_ref().and_then(|(positions, _)| {
            let idx = selected_idx?;
            let p = positions.get(idx)?;
            (p.opacity > 0.01).then_some(TreePillGeometry {
                top: p.y + TREE_ROW_PAD_Y,
                height: TREE_ROW_HEIGHT,
                clip: p.clip,
                opacity: p.opacity,
            })
        });
        let anim_folder_tint = anim_positions.as_ref().and_then(|(positions, _)| {
            let (start, end) = folder_tint_range?;
            let first = positions.get(start)?;
            let last = positions.get(end)?;
            let top = first.y + TREE_ROW_PAD_Y;
            let mut bottom = last.y + TREE_ROW_STRIDE - TREE_ROW_PAD_Y;
            if let Some((_, cb)) = last.clip {
                bottom = bottom.min(cb);
            }
            let h = (bottom - top).max(TREE_ROW_HEIGHT);
            Some(TreePillGeometry {
                top,
                height: h,
                clip: first.clip,
                opacity: first.opacity,
            })
        });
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
        let sidebar_bg = t.sidebar;
        let sidebar_border = t.sidebar_border;
        let muted_fg = t.muted_foreground;
        let danger = t.danger;
        let selected_bg = t.sidebar_accent;
        let folder_tint_bg = t.sidebar_accent.opacity(0.45);
        let radius = t.radius;
        let root_border = t.primary;
        let hint = |text: &'static str| {
            div()
                .px_2()
                .py_2()
                .text_sm()
                .text_color(muted_fg)
                .child(text)
        };

        let header_pl = top_bar_left_pad(cfg!(target_os = "macos"), window.is_fullscreen(), 0.0);

        v_flex()
            .flex_none()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .bg(sidebar_bg)
            .border_r_1()
            .border_color(sidebar_border)
            // the same height as the title bar beside it
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .h(px(34.0))
                    .flex_none()
                    .pl(px(header_pl))
                    .pr(px(HEADER_PAD_X))
                    .gap_1()
                    .window_control_area(WindowControlArea::Drag)
                    .child({
                        let vault_root = self.vault.as_ref().map(|v| v.root().to_path_buf());
                        let is_root_open = vault_root
                            .as_ref()
                            .is_some_and(|r| self.session.folder_path() == Some(r.as_path()));
                        div().occlude().flex_1().min_w(px(0.0)).child(
                            Button::new("open-vault-root")
                                .ghost()
                                .small()
                                .max_w_full()
                                .selected(is_root_open)
                                .tooltip(if vault_root.is_some() {
                                    tr("open_vault_home")
                                } else {
                                    tr("open_folder")
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(root) = vault_root.clone() {
                                        this.select_folder(root, cx);
                                    } else {
                                        this.choose_folder(window, cx);
                                    }
                                }))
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
                        )
                    })
                    .when(self.vault.is_some(), |d| {
                        d.child(
                            div().occlude().flex_none().child(
                                icon_button("open-folder", IconName::FolderOpen)
                                    .tooltip(tr("open_folder"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_folder(window, cx)
                                    })),
                            ),
                        )
                    }),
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
                            .when(self.sidebar.tab == SidebarTab::Notes, |d| {
                                d.child(
                                    h_flex()
                                        .gap_0p5()
                                        .child(
                                            icon_button(
                                                "expand-all-folders",
                                                IconName::ChevronsUpDown,
                                            )
                                            .tooltip(tr("expand_all_folders"))
                                            .on_click(
                                                cx.listener(|this, _, window, cx| {
                                                    this.expand_all_folders(cx);
                                                    this.kick_animation(window, cx);
                                                }),
                                            ),
                                        )
                                        .child(
                                            icon_button(
                                                "collapse-all-folders",
                                                IconName::ChevronsDownUp,
                                            )
                                            .tooltip(tr("collapse_all_folders"))
                                            .on_click(
                                                cx.listener(|this, _, window, cx| {
                                                    this.collapse_all_folders(cx);
                                                    this.kick_animation(window, cx);
                                                }),
                                            ),
                                        ),
                                )
                            }),
                    )
                    .child({
                        let notes_pane = show_notes.then(|| {
                            let inline_rename_error =
                                self.rename.as_ref().and_then(|r| r.error.clone());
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
                                            let paint_pill =
                                                |window: &mut Window,
                                                 geom: TreePillGeometry,
                                                 color: gpui::Hsla| {
                                                    let mask = match geom.clip {
                                                        Some((ct, cb)) => {
                                                            let top = (bounds.origin.y
                                                                + px(ct)
                                                                + offset_y)
                                                                .max(bounds.top());
                                                            let bottom = (bounds.origin.y
                                                                + px(cb)
                                                                + offset_y)
                                                                .min(bounds.bottom());
                                                            if bottom <= top {
                                                                return;
                                                            }
                                                            gpui::Bounds::new(
                                                                gpui::point(bounds.origin.x, top),
                                                                gpui::size(
                                                                    bounds.size.width,
                                                                    bottom - top,
                                                                ),
                                                            )
                                                        }
                                                        None => bounds,
                                                    };
                                                    let rect = gpui::Bounds::new(
                                                        gpui::point(
                                                            bounds.origin.x,
                                                            bounds.origin.y
                                                                + px(geom.top)
                                                                + offset_y,
                                                        ),
                                                        gpui::size(
                                                            bounds.size.width,
                                                            px(geom.height),
                                                        ),
                                                    );
                                                    if rect.bottom() >= mask.top()
                                                        && rect.top() <= mask.bottom()
                                                    {
                                                        window.with_content_mask(
                                                            Some(gpui::ContentMask {
                                                                bounds: mask,
                                                            }),
                                                            |window| {
                                                                let mut q = gpui::fill(
                                                                    rect,
                                                                    color.opacity(geom.opacity),
                                                                );
                                                                q.corner_radii =
                                                                    gpui::Corners::all(radius);
                                                                window.paint_quad(q);
                                                            },
                                                        );
                                                    }
                                                };
                                            if folder_animating {
                                                if let Some(geom) = anim_folder_tint {
                                                    paint_pill(window, geom, folder_tint_bg);
                                                }
                                                if let Some(geom) = anim_sel_pill {
                                                    paint_pill(window, geom, selected_bg);
                                                }
                                                return;
                                            }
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
                                            let menu_root = root.clone();
                                            d.on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(
                                                    move |this, e: &MouseDownEvent, _, cx| {
                                                        this.overlays.menu = None;
                                                        this.overlays.multi_menu = None;
                                                        this.overlays.folder_menu =
                                                            Some((menu_root.clone(), e.position));
                                                        cx.notify();
                                                    },
                                                ),
                                            )
                                            .can_drop(move |dragged, _, _| {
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
                                            if let (Some(nodes), Some((_, total_h))) =
                                                (anim_nodes, anim_positions)
                                            {
                                                let state = self.sidebar.tree_scroll.0.borrow();
                                                let raw_scroll_y = state.base_handle.offset().y;
                                                let view_h = f32::from(
                                                    state.base_handle.bounds().size.height,
                                                );
                                                drop(state);
                                                let view_h =
                                                    if view_h > 0.0 { view_h } else { 1000.0 };
                                                let max_scroll = (total_h - view_h).max(0.0);
                                                let scroll_y =
                                                    f32::from(raw_scroll_y).clamp(-max_scroll, 0.0);
                                                let vis_top = (-scroll_y - 60.0).max(0.0);
                                                let vis_bottom = -scroll_y + view_h + 60.0;
                                                let mut top_skip = 0.0f32;
                                                let mut cursor_y = 0.0f32;
                                                let mut visible_els = Vec::new();
                                                for node in &nodes {
                                                    let h = node.height();
                                                    if cursor_y + h < vis_top {
                                                        top_skip += h;
                                                    } else if cursor_y <= vis_bottom {
                                                        visible_els.push(
                                                            self.render_animated_node(node, cx),
                                                        );
                                                    }
                                                    cursor_y += h;
                                                }
                                                div()
                                                    .id("tree-list-anim")
                                                    .flex_1()
                                                    .min_h(px(0.0))
                                                    .overflow_hidden()
                                                    .on_scroll(cx.listener(
                                                        move |this, e: &ScrollEvent, _, cx| {
                                                            let delta = f32::from(
                                                                e.delta
                                                                    .pixel_delta(px(
                                                                        TREE_ROW_STRIDE,
                                                                    ))
                                                                    .y,
                                                            );
                                                            let state =
                                                                this.sidebar.tree_scroll.0.borrow();
                                                            let cur = state.base_handle.offset();
                                                            let next_y = (f32::from(cur.y) + delta)
                                                                .clamp(-max_scroll, 0.0);
                                                            state.base_handle.set_offset(
                                                                gpui::point(cur.x, px(next_y)),
                                                            );
                                                            drop(state);
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(
                                                        v_flex()
                                                            .w_full()
                                                            .mt(px(scroll_y))
                                                            .when(top_skip > 0.0, |d| {
                                                                d.child(div().h(px(top_skip)))
                                                            })
                                                            .children(visible_els),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                uniform_list(
                                                    "tree-list",
                                                    row_count,
                                                    cx.processor(
                                                        move |this, range: Range<usize>, _, cx| {
                                                            range
                                                                .filter_map(|i| {
                                                                    rows.get(i).cloned()
                                                                })
                                                                .map(|row| {
                                                                    this.sidebar_row(row, cx)
                                                                })
                                                                .collect::<Vec<_>>()
                                                        },
                                                    ),
                                                )
                                                .track_scroll(&self.sidebar.tree_scroll)
                                                .flex_1()
                                                .min_h(px(0.0))
                                                .into_any_element()
                                            },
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
                    .justify_start()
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
