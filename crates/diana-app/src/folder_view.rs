//! Dedicated directory overview page (`FolderView`) for any folder in a vault, including the
//! vault root. Emits [`FolderViewEvent`] to `Workspace` without directly performing file IO.

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use diana_core::{
    Note,
    folder_view::{
        self, FolderBoardItem, FolderLayout, FolderNoteItem, FolderScope, FolderSnapshot,
        FolderSort, SubfolderItem,
    },
};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, IntoElement, MouseButton, MouseDownEvent,
    Pixels, Point, Render, ScrollHandle, SharedString, Subscription, Window, div, img, prelude::*,
    px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

use crate::i18n::{self, message, tr};
use crate::workspace::DraggedTreeItem;

/// Events emitted by [`FolderView`] for `Workspace` to execute navigation, creation, menus, and
/// persistence.
pub enum FolderViewEvent {
    OpenNote(Note),
    OpenFolder(PathBuf),
    CreateNote(PathBuf),
    CreateBoard(PathBuf),
    CreateFolder(PathBuf),
    PickFolderIcon(PathBuf, Point<Pixels>),
    NoteMenu(Note, Point<Pixels>),
    FolderMenu(PathBuf, Point<Pixels>),
    LayoutChanged(FolderLayout),
    SortChanged(FolderSort),
    ScopeChanged(FolderScope),
    DropItems {
        target_folder: PathBuf,
        items: DraggedTreeItem,
    },
}

pub struct FolderView {
    snapshot: FolderSnapshot,
    icons: HashMap<PathBuf, String>,
    layout: FolderLayout,
    sort: FolderSort,
    active_tag: Option<String>,
    query: String,
    filter_input: Option<Entity<InputState>>,
    _filter_sub: Option<Subscription>,
    readme_collapsed: bool,
    scroll: ScrollHandle,
    top_pad: f32,
}

impl EventEmitter<FolderViewEvent> for FolderView {}

fn emoji_view(emoji: String, size: f32, scale: f32, cx: &App) -> AnyElement {
    match crate::emoji_packs::image_for_size(&emoji, size, scale, cx) {
        Some(image) => img(image)
            .size(px(size))
            .object_fit(gpui::ObjectFit::Contain)
            .flex_none()
            .into_any_element(),
        None => div()
            .w(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((size - 2.0).max(12.0)))
            .child(emoji)
            .into_any_element(),
    }
}

fn responsive_cols(viewport_width: f32) -> usize {
    // Account for sidebar and page padding conservatively.
    let usable = (viewport_width - 260.0).max(320.0);
    if usable >= 1120.0 {
        4
    } else if usable >= 800.0 {
        3
    } else if usable >= 520.0 {
        2
    } else {
        1
    }
}

impl FolderView {
    pub fn new(
        snapshot: FolderSnapshot,
        icons: HashMap<PathBuf, String>,
        layout: FolderLayout,
        sort: FolderSort,
    ) -> Self {
        Self {
            snapshot,
            icons,
            layout,
            sort,
            active_tag: None,
            query: String::new(),
            filter_input: None,
            _filter_sub: None,
            readme_collapsed: false,
            scroll: ScrollHandle::new(),
            top_pad: 20.0,
        }
    }

    pub fn name(&self) -> &str {
        &self.snapshot.name
    }

    pub fn scope(&self) -> FolderScope {
        self.snapshot.scope
    }

    #[cfg(test)]
    pub fn is_root(&self) -> bool {
        self.snapshot.is_root
    }

    #[cfg(test)]
    pub fn layout(&self) -> FolderLayout {
        self.layout
    }

    #[cfg(test)]
    pub fn sort(&self) -> FolderSort {
        self.sort
    }

    #[cfg(test)]
    pub fn snapshot(&self) -> &FolderSnapshot {
        &self.snapshot
    }

    pub fn set_top_pad(&mut self, pad: f32) {
        self.top_pad = pad;
    }

    pub fn set_layout(&mut self, layout: FolderLayout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            cx.emit(FolderViewEvent::LayoutChanged(layout));
            cx.notify();
        }
    }

    pub fn set_sort(&mut self, sort: FolderSort, cx: &mut Context<Self>) {
        if self.sort != sort {
            self.sort = sort;
            cx.emit(FolderViewEvent::SortChanged(sort));
            cx.notify();
        }
    }

    pub fn toggle_scope(&mut self, cx: &mut Context<Self>) {
        let next = match self.snapshot.scope {
            FolderScope::Direct => FolderScope::Recursive,
            FolderScope::Recursive => FolderScope::Direct,
        };
        self.snapshot.scope = next;
        cx.emit(FolderViewEvent::ScopeChanged(next));
        cx.notify();
    }

    pub fn set_snapshot(
        &mut self,
        snapshot: FolderSnapshot,
        icons: HashMap<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        let path_changed = self.snapshot.path != snapshot.path;
        self.snapshot = snapshot;
        self.icons = icons;
        if path_changed {
            self.active_tag = None;
            self.readme_collapsed = false;
            self.query.clear();
        } else if let Some(tag) = &self.active_tag {
            let lower = tag.to_lowercase();
            let exists = self
                .snapshot
                .tags
                .iter()
                .any(|t| t.tag.to_lowercase() == lower);
            if !exists {
                self.active_tag = None;
            }
        }
        cx.notify();
    }

    pub fn set_icons(&mut self, icons: HashMap<PathBuf, String>, cx: &mut Context<Self>) {
        self.icons = icons;
        cx.notify();
    }

    fn ensure_filter_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_input.is_some() {
            return;
        }
        let input = i18n::input("folder_filter_placeholder", window, cx);
        if !self.query.is_empty() {
            let initial = self.query.clone();
            input.update(cx, |state, cx| state.set_value(initial, window, cx));
        }
        let sub = cx.subscribe(&input, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let next = state.read(cx).value().to_string();
                if next != this.query {
                    this.query = next;
                    cx.notify();
                }
            }
        });
        self.filter_input = Some(input);
        self._filter_sub = Some(sub);
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tag = None;
        self.query.clear();
        if let Some(input) = &self.filter_input {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }

    fn render_breadcrumbs(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let (fg, muted, hover) = (t.foreground, t.muted_foreground, t.list_hover);
        let len = self.snapshot.breadcrumbs.len();
        let mut row = h_flex().flex_wrap().items_center().gap_1().text_xs();
        for (idx, (label, path)) in self.snapshot.breadcrumbs.iter().enumerate() {
            let is_last = idx + 1 == len;
            if idx > 0 {
                row = row.child(
                    Icon::new(IconName::ChevronRight)
                        .size_3()
                        .text_color(muted.opacity(0.65)),
                );
            }
            if is_last {
                row = row.child(
                    div()
                        .px_1()
                        .py_0p5()
                        .text_color(fg)
                        .font_medium()
                        .child(label.clone()),
                );
            } else {
                let target = path.clone();
                row = row.child(
                    div()
                        .id(("folder-crumb", idx))
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .text_color(muted)
                        .hover(move |d| d.bg(hover).text_color(fg))
                        .child(label.clone())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(FolderViewEvent::OpenFolder(target.clone()));
                        })),
                );
            }
        }
        row.into_any_element()
    }

    fn render_hero(&self, scale: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let (fg, muted, card_bg, hover, border) = (
            t.foreground,
            t.muted_foreground,
            t.muted.opacity(0.55),
            t.list_hover,
            t.border,
        );
        let folder_path = self.snapshot.path.clone();
        let is_root = self.snapshot.is_root;
        let folder_emoji = self.icons.get(&folder_path).cloned();

        let icon_inner = match folder_emoji {
            Some(emoji) => emoji_view(emoji, 24.0, scale, cx),
            None => Icon::new(if is_root {
                IconName::FolderOpen
            } else {
                IconName::Folder
            })
            .size_5()
            .text_color(muted)
            .into_any_element(),
        };

        let pick_path = folder_path.clone();
        let icon_badge = div()
            .id("folder-hero-icon")
            .size(px(44.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.0))
            .bg(card_bg)
            .border_1()
            .border_color(border.opacity(0.75))
            .when(!is_root, |d| {
                d.cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            cx.emit(FolderViewEvent::PickFolderIcon(
                                pick_path.clone(),
                                e.position,
                            ));
                        }),
                    )
            })
            .child(icon_inner);

        let sub_n = self.snapshot.subfolders.len();
        let note_n = self.snapshot.notes.len();
        let board_n = self.snapshot.boards.len();
        let mut stats = Vec::new();
        if sub_n > 0 {
            stats.push(message("folder_stat_folders", &[("count", &sub_n)]));
        }
        stats.push(message("folder_stat_notes", &[("count", &note_n)]));
        if board_n > 0 {
            stats.push(message("folder_stat_boards", &[("count", &board_n)]));
        }
        let stats_line = stats.join(" · ");

        let note_dir = folder_path.clone();
        let board_dir = folder_path.clone();
        let sub_dir = folder_path;

        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_4()
            .flex_wrap()
            .child(
                h_flex()
                    .items_center()
                    .gap_3p5()
                    .min_w(px(0.0))
                    .child(icon_badge)
                    .child(
                        v_flex()
                            .min_w(px(0.0))
                            .gap_0p5()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_semibold()
                                    .text_color(fg)
                                    .truncate()
                                    .child(self.snapshot.name.clone()),
                            )
                            .child(div().text_xs().text_color(muted).child(stats_line)),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_wrap()
                    .child(
                        Button::new("folder-new-note")
                            .primary()
                            .small()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(Icon::new(IconName::Plus).size_3p5())
                                    .child(tr("new_note")),
                            )
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(FolderViewEvent::CreateNote(note_dir.clone()));
                            })),
                    )
                    .child(
                        Button::new("folder-new-board")
                            .outline()
                            .small()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(Icon::new(IconName::LayoutDashboard).size_3p5())
                                    .child(tr("new_board")),
                            )
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(FolderViewEvent::CreateBoard(board_dir.clone()));
                            })),
                    )
                    .child(
                        Button::new("folder-new-subfolder")
                            .outline()
                            .small()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(Icon::new(IconName::FolderPlus).size_3p5())
                                    .child(tr("new_folder")),
                            )
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(FolderViewEvent::CreateFolder(sub_dir.clone()));
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let (border, fg, muted, active_bg, hover_bg, radius) = (
            t.border,
            t.foreground,
            t.muted_foreground,
            t.secondary_active,
            t.list_hover,
            t.radius,
        );
        let is_recursive = self.snapshot.scope == FolderScope::Recursive;
        let is_name_sort = matches!(self.sort, FolderSort::NameAsc | FolderSort::NameDesc);
        let is_mod_sort = matches!(
            self.sort,
            FolderSort::ModifiedDesc | FolderSort::ModifiedAsc
        );
        let name_label = match self.sort {
            FolderSort::NameAsc => format!("{} ↑", tr("folder_sort_name")),
            FolderSort::NameDesc => format!("{} ↓", tr("folder_sort_name")),
            _ => tr("folder_sort_name").to_owned(),
        };
        let mod_label = match self.sort {
            FolderSort::ModifiedDesc => format!("{} ↓", tr("folder_sort_modified")),
            FolderSort::ModifiedAsc => format!("{} ↑", tr("folder_sort_modified")),
            _ => tr("folder_sort_modified").to_owned(),
        };

        let seg_btn = |id: &'static str, active: bool| {
            h_flex()
                .id(id)
                .h(px(24.0))
                .px_2()
                .gap_1()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .cursor_pointer()
                .text_xs()
                .when(active, move |d| {
                    d.bg(active_bg).text_color(fg).font_medium()
                })
                .when(!active, move |d| {
                    d.text_color(muted)
                        .hover(move |d| d.bg(hover_bg).text_color(fg))
                })
        };

        h_flex()
            .w_full()
            .pb_3()
            .border_b_1()
            .border_color(border.opacity(0.7))
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                div()
                    .w(px(220.0))
                    .when_some(self.filter_input.as_ref(), |d, input| {
                        d.child(
                            Input::new(input)
                                .xsmall()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).size_3p5().text_color(muted)),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .id("folder-scope-toggle")
                            .h(px(28.0))
                            .px_2p5()
                            .gap_1p5()
                            .items_center()
                            .rounded(radius)
                            .border_1()
                            .cursor_pointer()
                            .text_xs()
                            .when(is_recursive, |d| {
                                d.border_color(t.primary.opacity(0.45))
                                    .bg(t.primary.opacity(0.10))
                                    .text_color(t.primary)
                                    .font_medium()
                            })
                            .when(!is_recursive, move |d| {
                                d.border_color(border)
                                    .text_color(muted)
                                    .hover(move |d| d.bg(hover_bg).text_color(fg))
                            })
                            .child(Icon::new(IconName::Layers).size_3p5())
                            .child(tr("folder_include_subfolders"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_scope(cx))),
                    )
                    .child(
                        h_flex()
                            .p(px(2.0))
                            .gap(px(2.0))
                            .rounded(radius)
                            .border_1()
                            .border_color(border)
                            .items_center()
                            .child(
                                seg_btn("folder-sort-name", is_name_sort)
                                    .child(name_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = match this.sort {
                                            FolderSort::NameAsc => FolderSort::NameDesc,
                                            _ => FolderSort::NameAsc,
                                        };
                                        this.set_sort(next, cx);
                                    })),
                            )
                            .child(
                                seg_btn("folder-sort-mod", is_mod_sort)
                                    .child(mod_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next = match this.sort {
                                            FolderSort::ModifiedDesc => FolderSort::ModifiedAsc,
                                            _ => FolderSort::ModifiedDesc,
                                        };
                                        this.set_sort(next, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .p(px(2.0))
                            .gap(px(2.0))
                            .rounded(radius)
                            .border_1()
                            .border_color(border)
                            .items_center()
                            .child(
                                seg_btn("folder-layout-grid", self.layout == FolderLayout::Grid)
                                    .child(Icon::new(IconName::LayoutGrid).size_3p5())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_layout(FolderLayout::Grid, cx);
                                    })),
                            )
                            .child(
                                seg_btn("folder-layout-list", self.layout == FolderLayout::List)
                                    .child(Icon::new(IconName::List).size_3p5())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_layout(FolderLayout::List, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_readme(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let readme = self.snapshot.readme.as_ref()?;
        let t = cx.theme();
        let (fg, muted, border, surface) = (
            t.foreground,
            t.muted_foreground,
            t.border,
            t.muted.opacity(0.32),
        );
        let note = readme.note.clone();
        let preview = readme.preview.clone();
        let collapsed = self.readme_collapsed;

        Some(
            v_flex()
                .w_full()
                .rounded(px(10.0))
                .border_1()
                .border_color(border.opacity(0.85))
                .bg(surface)
                .px_4()
                .py_3()
                .gap_2()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .id("folder-readme-toggle")
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .child(
                                    Icon::new(if collapsed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .size_3p5()
                                    .text_color(muted),
                                )
                                .child(Icon::new(IconName::BookOpen).size_3p5().text_color(muted))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(fg)
                                        .child(readme.note.title.clone()),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.readme_collapsed = !this.readme_collapsed;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("folder-readme-edit")
                                .ghost()
                                .xsmall()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Pencil).size_3())
                                        .child(tr("folder_edit_readme")),
                                )
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(FolderViewEvent::OpenNote(note.clone()));
                                })),
                        ),
                )
                .when(!collapsed, |d| {
                    if preview.is_empty() {
                        d.child(div().text_xs().text_color(muted).child(
                            if self.snapshot.loaded_meta {
                                tr("folder_readme_empty")
                            } else {
                                tr("loading")
                            },
                        ))
                    } else {
                        d.child(v_flex().gap_1().children(preview.lines().map(|line| {
                            div()
                                .text_sm()
                                .line_height(px(21.0))
                                .text_color(fg.opacity(0.86))
                                .child(line.to_owned())
                        })))
                    }
                })
                .into_any_element(),
        )
    }

    fn render_tag_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.snapshot.tags.is_empty() {
            return None;
        }
        let t = cx.theme();
        let (border, fg, muted, primary, hover) = (
            t.border,
            t.foreground,
            t.muted_foreground,
            t.primary,
            t.list_hover,
        );
        let active_lower = self.active_tag.as_ref().map(|s| s.to_lowercase());
        let mut row = h_flex().w_full().flex_wrap().items_center().gap_1p5();
        row = row.child(Icon::new(IconName::Tag).size_3p5().text_color(muted));
        for (ix, item) in self.snapshot.tags.iter().take(24).enumerate() {
            let is_active = active_lower
                .as_deref()
                .is_some_and(|a| a == item.tag.to_lowercase());
            let tag_val = item.tag.clone();
            row = row.child(
                h_flex()
                    .id(("folder-tag-pill", ix))
                    .h(px(24.0))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .rounded(px(999.0))
                    .border_1()
                    .cursor_pointer()
                    .text_xs()
                    .when(is_active, move |d| {
                        d.border_color(primary.opacity(0.45))
                            .bg(primary.opacity(0.12))
                            .text_color(primary)
                            .font_medium()
                    })
                    .when(!is_active, move |d| {
                        d.border_color(border.opacity(0.8))
                            .text_color(muted)
                            .hover(move |d| d.bg(hover).text_color(fg))
                    })
                    .child(format!("#{}", item.tag))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(if is_active {
                                primary.opacity(0.8)
                            } else {
                                muted.opacity(0.7)
                            })
                            .child(item.count.to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_active {
                            this.active_tag = None;
                        } else {
                            this.active_tag = Some(tag_val.clone());
                        }
                        cx.notify();
                    })),
            );
        }
        if self.active_tag.is_some() {
            row = row.child(
                h_flex()
                    .id("folder-tag-clear")
                    .h(px(24.0))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .rounded(px(999.0))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |d| d.bg(hover).text_color(fg))
                    .child(Icon::new(IconName::Close).size_3())
                    .child(tr("folder_clear_filter"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_tag = None;
                        cx.notify();
                    })),
            );
        }
        Some(row.into_any_element())
    }

    fn section_heading(label: &'static str, count: usize, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_medium()
            .text_color(muted)
            .child(label)
            .child(
                div()
                    .px_1p5()
                    .rounded(px(999.0))
                    .bg(cx.theme().muted.opacity(0.7))
                    .text_size(px(11.0))
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    fn render_subfolders(
        &self,
        subfolders: &[&SubfolderItem],
        cols: usize,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if subfolders.is_empty() {
            return None;
        }
        let t = cx.theme();
        let (fg, muted, border, card_bg, hover_bg, primary) = (
            t.foreground,
            t.muted_foreground,
            t.border,
            t.muted.opacity(0.28),
            t.list_hover,
            t.primary,
        );
        let drop_bg = primary.opacity(0.12);

        let cards = subfolders.iter().enumerate().map(|(ix, sub)| {
            let open_path = sub.path.clone();
            let menu_path = sub.path.clone();
            let can_drop_path = sub.path.clone();
            let highlight_path = sub.path.clone();
            let drop_path = sub.path.clone();
            let icon_el = match self.icons.get(&sub.path).cloned() {
                Some(emoji) => emoji_view(emoji, 18.0, scale, cx),
                None => Icon::new(IconName::Folder)
                    .size_4()
                    .text_color(muted)
                    .into_any_element(),
            };
            let count_text = message("folder_item_count", &[("count", &sub.note_count)]);

            h_flex()
                .id(("folder-sub-card", ix))
                .px_3()
                .py_2p5()
                .gap_2p5()
                .items_center()
                .rounded(px(10.0))
                .border_1()
                .border_color(border.opacity(0.85))
                .bg(card_bg)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg).border_color(primary.opacity(0.38)))
                .can_drop(move |dragged, _, _| {
                    dragged
                        .downcast_ref::<DraggedTreeItem>()
                        .is_some_and(|item| item.can_move_to(&can_drop_path))
                })
                .drag_over::<DraggedTreeItem>(move |style, item, _, _| {
                    if item.can_move_to(&highlight_path) {
                        style.bg(drop_bg).border_color(primary)
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(move |_, item: &DraggedTreeItem, _, cx| {
                    cx.stop_propagation();
                    cx.emit(FolderViewEvent::DropItems {
                        target_folder: drop_path.clone(),
                        items: item.clone(),
                    });
                }))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(FolderViewEvent::OpenFolder(open_path.clone()));
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(FolderViewEvent::FolderMenu(menu_path.clone(), e.position));
                    }),
                )
                .child(icon_el)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .text_color(fg)
                                .truncate()
                                .child(sub.name.clone()),
                        )
                        .child(div().text_xs().text_color(muted).child(count_text)),
                )
        });

        Some(
            v_flex()
                .w_full()
                .gap_2p5()
                .child(Self::section_heading(
                    tr("folder_section_folders"),
                    subfolders.len(),
                    cx,
                ))
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(cols as u16)
                        .gap_2p5()
                        .children(cards),
                )
                .into_any_element(),
        )
    }

    fn render_boards(
        &self,
        boards: &[&FolderBoardItem],
        cols: usize,
        now_secs: i64,
        chinese: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if boards.is_empty() {
            return None;
        }
        let t = cx.theme();
        let (fg, muted, border, card_bg, hover_bg, primary) = (
            t.foreground,
            t.muted_foreground,
            t.border,
            t.muted.opacity(0.24),
            t.list_hover,
            t.primary,
        );

        let cards = boards.iter().enumerate().map(|(ix, item)| {
            let open_board = item.board.clone();
            let menu_board = item.board.clone();
            let modified = item
                .modified_secs
                .map(|s| folder_view::format_relative_time(s, now_secs, chinese))
                .unwrap_or_default();
            let rel_dir = item.rel_dir.clone();

            h_flex()
                .id(("folder-board-card", ix))
                .px_3()
                .py_2p5()
                .gap_2p5()
                .items_center()
                .rounded(px(10.0))
                .border_1()
                .border_color(border.opacity(0.85))
                .bg(card_bg)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg).border_color(primary.opacity(0.38)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(FolderViewEvent::OpenNote(open_board.clone()));
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(FolderViewEvent::NoteMenu(menu_board.clone(), e.position));
                    }),
                )
                .child(
                    div()
                        .size(px(30.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .bg(primary.opacity(0.10))
                        .child(
                            Icon::new(IconName::LayoutDashboard)
                                .size_4()
                                .text_color(primary),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .text_color(fg)
                                .truncate()
                                .child(item.board.title.clone()),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .text_xs()
                                .text_color(muted)
                                .when_some(rel_dir, |d, dir| d.child(div().truncate().child(dir)))
                                .when(!modified.is_empty(), |d| {
                                    d.child(div().flex_none().child(modified))
                                }),
                        ),
                )
        });

        Some(
            v_flex()
                .w_full()
                .gap_2p5()
                .child(Self::section_heading(
                    tr("folder_section_boards"),
                    boards.len(),
                    cx,
                ))
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(cols as u16)
                        .gap_2p5()
                        .children(cards),
                )
                .into_any_element(),
        )
    }

    fn render_notes(
        &self,
        notes: &[&FolderNoteItem],
        cols: usize,
        scale: f32,
        now_secs: i64,
        chinese: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if notes.is_empty() {
            return None;
        }
        let t = cx.theme();
        let (fg, muted, border, card_bg, hover_bg, primary, chip_bg) = (
            t.foreground,
            t.muted_foreground,
            t.border,
            t.muted.opacity(0.22),
            t.list_hover,
            t.primary,
            t.muted.opacity(0.75),
        );

        let content: AnyElement = match self.layout {
            FolderLayout::Grid => {
                let cards = notes.iter().enumerate().map(|(ix, item)| {
                    let open_note = item.note.clone();
                    let menu_note = item.note.clone();
                    let icon_el = match self.icons.get(&item.note.path).cloned() {
                        Some(emoji) => emoji_view(emoji, 16.0, scale, cx),
                        None => Icon::new(IconName::FileText)
                            .size_4()
                            .text_color(muted)
                            .into_any_element(),
                    };
                    let modified = item
                        .modified_secs
                        .map(|s| folder_view::format_relative_time(s, now_secs, chinese))
                        .unwrap_or_default();
                    let words_text = if item.words > 0 {
                        Some(message(
                            if item.words == 1 {
                                "one_word"
                            } else {
                                "word_count"
                            },
                            &[("count", &item.words)],
                        ))
                    } else {
                        None
                    };
                    let rel_dir = item.rel_dir.clone();
                    let preview_lines: Vec<String> =
                        item.preview.lines().take(3).map(str::to_owned).collect();
                    let tags: Vec<String> = item.tags.iter().take(2).cloned().collect();

                    v_flex()
                        .id(("folder-note-card", ix))
                        .h(px(152.0))
                        .p_3p5()
                        .gap_2()
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(border.opacity(0.85))
                        .bg(card_bg)
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg).border_color(primary.opacity(0.42)))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(FolderViewEvent::OpenNote(open_note.clone()));
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(FolderViewEvent::NoteMenu(menu_note.clone(), e.position));
                            }),
                        )
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icon_el)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .text_sm()
                                                .font_medium()
                                                .text_color(fg)
                                                .truncate()
                                                .child(item.note.title.clone()),
                                        )
                                        .when(item.is_index, |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .px_1p5()
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(primary.opacity(0.12))
                                                    .text_size(px(10.0))
                                                    .text_color(primary)
                                                    .child(tr("folder_index_badge")),
                                            )
                                        }),
                                )
                                .when_some(rel_dir, |d, dir| {
                                    d.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(muted.opacity(0.8))
                                            .truncate()
                                            .child(dir),
                                    )
                                }),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h(px(0.0))
                                .overflow_hidden()
                                .gap(px(2.0))
                                .children(preview_lines.into_iter().map(|line| {
                                    div()
                                        .text_xs()
                                        .line_height(px(17.0))
                                        .text_color(muted)
                                        .truncate()
                                        .child(line)
                                })),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .gap_1()
                                        .overflow_hidden()
                                        .children(tags.into_iter().map(|tag| {
                                            div()
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(chip_bg)
                                                .text_size(px(10.5))
                                                .text_color(muted)
                                                .truncate()
                                                .child(format!("#{tag}"))
                                        })),
                                )
                                .child(
                                    h_flex()
                                        .flex_none()
                                        .gap_2()
                                        .text_size(px(11.0))
                                        .text_color(muted.opacity(0.85))
                                        .when_some(words_text, |d, w| d.child(w))
                                        .when(!modified.is_empty(), |d| d.child(modified)),
                                ),
                        )
                });
                div()
                    .w_full()
                    .grid()
                    .grid_cols(cols as u16)
                    .gap_3()
                    .children(cards)
                    .into_any_element()
            }
            FolderLayout::List => {
                let rows = notes.iter().enumerate().map(|(ix, item)| {
                    let open_note = item.note.clone();
                    let menu_note = item.note.clone();
                    let icon_el = match self.icons.get(&item.note.path).cloned() {
                        Some(emoji) => emoji_view(emoji, 16.0, scale, cx),
                        None => Icon::new(IconName::FileText)
                            .size_4()
                            .text_color(muted)
                            .into_any_element(),
                    };
                    let modified = item
                        .modified_secs
                        .map(|s| folder_view::format_relative_time(s, now_secs, chinese))
                        .unwrap_or_default();
                    let words_text = if item.words > 0 {
                        message(
                            if item.words == 1 {
                                "one_word"
                            } else {
                                "word_count"
                            },
                            &[("count", &item.words)],
                        )
                    } else {
                        String::new()
                    };
                    let rel_dir = item.rel_dir.clone();
                    let tags: Vec<String> = item.tags.iter().take(2).cloned().collect();

                    h_flex()
                        .id(("folder-note-row", ix))
                        .h(px(42.0))
                        .w_full()
                        .px_3()
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .when(ix > 0, |d| {
                            d.border_t_1().border_color(border.opacity(0.55))
                        })
                        .hover(move |d| d.bg(hover_bg))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(FolderViewEvent::OpenNote(open_note.clone()));
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(FolderViewEvent::NoteMenu(menu_note.clone(), e.position));
                            }),
                        )
                        .child(
                            div()
                                .w(px(20.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el),
                        )
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(0.0))
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(fg)
                                        .truncate()
                                        .child(item.note.title.clone()),
                                )
                                .when(item.is_index, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px_1p5()
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(primary.opacity(0.12))
                                            .text_size(px(10.0))
                                            .text_color(primary)
                                            .child(tr("folder_index_badge")),
                                    )
                                })
                                .when_some(rel_dir, |d, dir| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(muted.opacity(0.75))
                                            .truncate()
                                            .child(dir),
                                    )
                                }),
                        )
                        .child(h_flex().flex_none().items_center().gap_1().children(
                            tags.into_iter().map(|tag| {
                                div()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(chip_bg)
                                    .text_size(px(10.5))
                                    .text_color(muted)
                                    .child(format!("#{tag}"))
                            }),
                        ))
                        .child(
                            div()
                                .w(px(64.0))
                                .flex_none()
                                .text_right()
                                .text_xs()
                                .text_color(muted.opacity(0.85))
                                .child(words_text),
                        )
                        .child(
                            div()
                                .w(px(76.0))
                                .flex_none()
                                .text_right()
                                .text_xs()
                                .text_color(muted.opacity(0.85))
                                .child(modified),
                        )
                });
                v_flex()
                    .w_full()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(border.opacity(0.85))
                    .overflow_hidden()
                    .children(rows)
                    .into_any_element()
            }
        };

        Some(
            v_flex()
                .w_full()
                .gap_2p5()
                .child(Self::section_heading(
                    tr("folder_section_notes"),
                    notes.len(),
                    cx,
                ))
                .child(content)
                .into_any_element(),
        )
    }

    fn render_empty(&self, has_filter: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let (fg, muted, border) = (t.foreground, t.muted_foreground, t.border);
        let dir = self.snapshot.path.clone();
        let dir2 = dir.clone();
        let dir3 = dir.clone();

        v_flex()
            .w_full()
            .py(px(56.0))
            .px_4()
            .items_center()
            .justify_center()
            .gap_3()
            .rounded(px(12.0))
            .border_1()
            .border_color(border.opacity(0.6))
            .child(
                Icon::new(if has_filter {
                    IconName::Search
                } else {
                    IconName::FolderOpen
                })
                .size_8()
                .text_color(muted.opacity(0.65)),
            )
            .child(
                div()
                    .text_sm()
                    .font_medium()
                    .text_color(fg)
                    .child(if has_filter {
                        tr("folder_empty_filtered")
                    } else {
                        tr("folder_empty")
                    }),
            )
            .child(if has_filter {
                h_flex()
                    .child(
                        Button::new("folder-empty-clear")
                            .outline()
                            .small()
                            .label(tr("folder_clear_filter"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_filters(window, cx);
                            })),
                    )
                    .into_any_element()
            } else {
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .justify_center()
                    .child(
                        Button::new("folder-empty-note")
                            .primary()
                            .small()
                            .label(tr("new_note"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(FolderViewEvent::CreateNote(dir.clone()));
                            })),
                    )
                    .child(
                        Button::new("folder-empty-board")
                            .outline()
                            .small()
                            .label(tr("new_board"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(FolderViewEvent::CreateBoard(dir2.clone()));
                            })),
                    )
                    .child(
                        Button::new("folder-empty-sub")
                            .outline()
                            .small()
                            .label(tr("new_folder"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(FolderViewEvent::CreateFolder(dir3.clone()));
                            })),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }
}

impl Render for FolderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_filter_input(window, cx);
        let scale = window.scale_factor();
        let cols = responsive_cols(f32::from(window.viewport_size().width));
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let chinese = i18n::is_chinese();

        let filtered_subfolders =
            folder_view::filter_subfolders(&self.snapshot.subfolders, &self.query, self.sort);
        let filtered_boards =
            folder_view::filter_boards(&self.snapshot.boards, &self.query, self.sort);
        let filtered_notes = folder_view::filter_notes(
            &self.snapshot.notes,
            &self.query,
            self.active_tag.as_deref(),
            self.sort,
        );
        let has_filter = !self.query.trim().is_empty() || self.active_tag.is_some();
        let all_empty = filtered_subfolders.is_empty()
            && filtered_boards.is_empty()
            && filtered_notes.is_empty();

        let target_path = self.snapshot.path.clone();
        let can_drop_path = target_path.clone();
        let highlight_path = target_path.clone();
        let drop_accent = cx.theme().primary;

        let id = SharedString::from(format!("folder-view-{}", self.snapshot.path.display()));

        div()
            .id(id)
            .track_scroll(&self.scroll)
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_y_scroll()
            .px(px(32.0))
            .pt(px(self.top_pad))
            .pb(px(64.0))
            .can_drop(move |dragged, _, _| {
                dragged
                    .downcast_ref::<DraggedTreeItem>()
                    .is_some_and(|item| item.can_move_to(&can_drop_path))
            })
            .drag_over::<DraggedTreeItem>(move |style, item, _, _| {
                if item.can_move_to(&highlight_path) {
                    style.border_2().border_color(drop_accent.opacity(0.6))
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |_, item: &DraggedTreeItem, _, cx| {
                cx.emit(FolderViewEvent::DropItems {
                    target_folder: target_path.clone(),
                    items: item.clone(),
                });
            }))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(1060.0))
                    .mx_auto()
                    .gap_5()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(self.render_breadcrumbs(cx))
                            .child(self.render_hero(scale, cx)),
                    )
                    .child(self.render_controls(cx))
                    .children(self.render_readme(cx))
                    .children(self.render_tag_bar(cx))
                    .when(all_empty, |d| d.child(self.render_empty(has_filter, cx)))
                    .when(!all_empty, |d| {
                        d.children(self.render_subfolders(&filtered_subfolders, cols, scale, cx))
                            .children(self.render_boards(
                                &filtered_boards,
                                cols,
                                now_secs,
                                chinese,
                                cx,
                            ))
                            .children(self.render_notes(
                                &filtered_notes,
                                cols,
                                scale,
                                now_secs,
                                chinese,
                                cx,
                            ))
                    }),
            )
    }
}
