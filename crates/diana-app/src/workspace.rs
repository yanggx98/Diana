use std::{collections::HashSet, path::Path, path::PathBuf};

use diana_core::{
    Folder, Heading, Note, TreeRow, TreeRowKind, Vault, count_matches, filter_rows, headings,
    top_level_folders, visible_rows,
};
use gpui::{Context, Entity, IntoElement, Render, SharedString, Window, div, prelude::*, px};
use material_for_gpui::{animate_value, prelude::*};

use crate::title_bar::{self, title_bar};

const RAIL_WIDTH: f32 = 80.0;
const TREE_WIDTH: f32 = 260.0;
/// Gap between the panes, and between the panes and the window edge.
const GAP: f32 = 8.0;
const OUTLINE_COLLAPSED: f32 = 26.0;
const OUTLINE_EXPANDED: f32 = 124.0;
/// How long panes take to slide in and out.
const SLIDE_MS: u64 = 300;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Source,
    Live,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The main window: navigation rail, file tree and the selected note.
pub struct Workspace {
    vault: Option<Vault>,
    /// `None` until the first scan finishes.
    tree: Option<Folder>,
    /// Folders the user has opened (the tree as it is when not filtering).
    expanded: HashSet<PathBuf>,
    search: Entity<TextField>,
    /// What is typed in the search box.
    query: String,
    /// While filtering, matching folders are open unless the user closed them here. Reset
    /// whenever the query changes; `expanded` is left alone so it comes back when the search ends.
    filter_collapsed: HashSet<PathBuf>,
    selected: Option<Note>,
    /// Raw text of the selected note, once read.
    text: Option<String>,
    /// The last error to show to the user.
    status: Option<SharedString>,
    /// Which rail destination is highlighted. The destinations have no pages yet.
    nav: usize,
    /// Focus mode: the rail, the file tree and the title bar slide out and the note fills the window.
    focus: bool,
    view: ViewMode,
    outline_open: bool,
    /// The outline entry that is highlighted.
    outline_active: usize,
}

impl Workspace {
    pub fn new(vault: anyhow::Result<Vault>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            TextField::new(window, cx)
                .search()
                .placeholder("Search notes")
        });
        cx.subscribe(&search, |this, _, event: &TextFieldEvent, cx| {
            if let TextFieldEvent::Change(text) = event {
                this.set_query(text.to_string(), cx);
            }
        })
        .detach();

        let mut this = Self {
            vault: None,
            tree: None,
            expanded: HashSet::new(),
            search,
            query: String::new(),
            filter_collapsed: HashSet::new(),
            selected: None,
            text: None,
            status: None,
            nav: 0,
            focus: false,
            view: ViewMode::Live,
            outline_open: true,
            outline_active: 0,
        };
        match vault {
            Ok(vault) => {
                this.vault = Some(vault);
                this.reload(cx);
            }
            Err(e) => this.status = Some(format!("{e:#}").into()),
        }
        this
    }

    /// Scans the vault on a background thread and shows the result when it is ready.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let tree = cx
                .background_executor()
                .spawn(async move { vault.tree() })
                .await;
            this.update(cx, |this, cx| {
                match tree {
                    Ok(tree) => {
                        if this.tree.is_none() {
                            this.expanded = top_level_folders(&tree);
                        }
                        this.tree = Some(tree);
                        this.status = None;
                    }
                    Err(e) => this.status = Some(e.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn is_filtering(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.filter_collapsed.clear();
        cx.notify();
    }

    fn toggle_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        // While filtering, the folders that show are open by default, so what the user changes
        // is the set of closed ones; otherwise it is the set of open ones.
        let set = if self.is_filtering() {
            &mut self.filter_collapsed
        } else {
            &mut self.expanded
        };
        if !set.remove(path) {
            set.insert(path.to_path_buf());
        }
        cx.notify();
    }

    fn select_note(&mut self, note: Note, cx: &mut Context<Self>) {
        self.selected = Some(note.clone());
        self.text = None;
        self.outline_active = 0;
        cx.notify();
        let Some(vault) = self.vault.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move { vault.read(&target) })
                .await;
            this.update(cx, |this, cx| {
                // The user may have clicked another note while this one was loading.
                if this.selected.as_ref() != Some(&note) {
                    return;
                }
                match result {
                    Ok(text) => this.text = Some(text),
                    Err(e) => this.status = Some(e.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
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

    fn tree_row(&self, row: TreeRow, cx: &mut Context<Self>) -> TreeItem {
        let id = SharedString::from(row.path.to_string_lossy().into_owned());
        match row.kind {
            TreeRowKind::Folder { expanded } => {
                let path = row.path;
                let icon = if expanded {
                    IconName::FolderFilled
                } else {
                    IconName::Folder
                };
                TreeItem::new(id, row.label, icon)
                    .depth(row.depth)
                    .corner(shape::SMALL)
                    .expanded(Some(expanded))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_folder(&path, cx)))
            }
            TreeRowKind::Note => {
                let selected = self.selected.as_ref().is_some_and(|n| n.path == row.path);
                let note = Note {
                    path: row.path,
                    title: row.label.clone(),
                };
                TreeItem::new(id, row.label, IconName::Description)
                    .depth(row.depth)
                    .corner(shape::SMALL)
                    .selected(selected)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_note(note.clone(), cx)))
            }
        }
    }

    fn render_rail(&self, slide: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex_none()
            .h_full()
            .ml(px(-(RAIL_WIDTH + GAP) * slide))
            .mr(px(GAP))
            .child(
                NavigationRail::new("rail")
                    .surface(Surface::Container)
                    .top_inset(8.0)
                    .item(NavItem::new(IconName::Description, "Notes"))
                    .item(NavItem::new(IconName::Link, "Links"))
                    .item(NavItem::new(IconName::Tag, "Tags"))
                    .item(NavItem::new(IconName::CalendarToday, "Daily"))
                    .selected(self.nav)
                    .on_select(cx.listener(|this, i: &usize, _, cx| {
                        this.nav = *i;
                        cx.notify();
                    }))
                    .footer(IconButton::new("settings", IconName::Settings).tooltip("Settings")),
            )
    }

    fn render_tree_pane(&self, slide: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors.clone();
        let filtering = self.is_filtering();
        let rows = match &self.tree {
            Some(tree) if filtering => filter_rows(tree, &self.query, &self.filter_collapsed),
            Some(tree) => visible_rows(tree, &self.expanded),
            None => Vec::new(),
        };
        let empty = self.tree.is_some() && rows.is_empty();
        let empty_text = if filtering {
            format!("No notes match “{}”.", self.query.trim())
        } else {
            "No notes yet.".to_owned()
        };
        let loading = self.tree.is_none() && self.status.is_none();
        let items: Vec<TreeItem> = rows.into_iter().map(|r| self.tree_row(r, cx)).collect();

        let vault_name = self
            .vault
            .as_ref()
            .and_then(|v| v.root().file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Notes".to_owned());
        let count_text = self.tree.as_ref().map(|tree| {
            let total = tree.note_count();
            if filtering {
                format!("{} of {total} notes", count_matches(tree, &self.query))
            } else {
                format!("{total} notes")
            }
        });
        let hint = |text: SharedString| {
            div()
                .px(px(16.0))
                .py(px(8.0))
                .type_style(type_scale::BODY_MEDIUM)
                .text_color(c.on_surface_variant)
                .child(text)
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(TREE_WIDTH))
            .h_full()
            .ml(px(-(TREE_WIDTH + GAP) * slide))
            .mr(px(GAP))
            .rounded(shape::SMALL)
            .bg(c.surface)
            .overflow_hidden()
            .child(
                div()
                    .px(px(16.0))
                    .pt(px(14.0))
                    .pb(px(8.0))
                    .child(
                        div()
                            .type_style(type_scale::TITLE_SMALL)
                            .text_color(c.on_surface)
                            .truncate()
                            .child(vault_name),
                    )
                    .when_some(count_text, |d, text| {
                        d.child(
                            div()
                                .type_style(type_scale::BODY_SMALL)
                                .text_color(c.on_surface_variant)
                                .child(text),
                        )
                    }),
            )
            .child(div().px(px(12.0)).pb(px(8.0)).child(self.search.clone()))
            .child(
                div()
                    .id("tree-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    // room for the New button floating over the bottom
                    .pb(px(80.0))
                    .children(items)
                    .when(empty, |d| d.child(hint(empty_text.into())))
                    .when(loading, |d| d.child(hint("Loading…".into()))),
            )
            .child(
                div().absolute().left(px(12.0)).bottom(px(12.0)).child(
                    Fab::new("new-note", IconName::Add)
                        .label("New")
                        .corner(shape::SMALL),
                ),
            )
    }

    fn render_note_pane(
        &self,
        slide: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = cx.theme().colors.clone();
        let heads: Vec<Heading> = self.text.as_deref().map(headings).unwrap_or_default();
        let outline = animate_value(
            "outline-width",
            if self.outline_open { 1.0 } else { 0.0 },
            250,
            window,
            cx,
        );
        let words = self.text.as_deref().map(|t| t.split_whitespace().count());
        let title = self
            .selected
            .as_ref()
            .map_or_else(|| "Diana".to_owned(), |n| n.title.clone());

        // top bar: with the title bar gone it also makes room for it
        let bar = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .pt(px(GAP + title_bar::HEIGHT * slide))
            .pb(px(4.0))
            .child(
                IconButton::new("toggle-sidebar", IconName::MenuOpen)
                    .tooltip(if self.focus {
                        "Show sidebar"
                    } else {
                        "Hide sidebar"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.focus = !this.focus;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .max_w_full()
                            .type_style(type_scale::TITLE_SMALL)
                            .text_color(c.on_surface)
                            .truncate()
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .type_style(type_scale::BODY_SMALL)
                            .text_color(c.on_surface_variant)
                            .truncate()
                            .child(self.folder_label()),
                    ),
            )
            .child(
                SegmentedButton::new("view-mode")
                    .segment(Segment::new("Source").icon(IconName::Code))
                    .segment(Segment::new("Live").icon(IconName::Visibility))
                    .selected([match self.view {
                        ViewMode::Source => 0,
                        ViewMode::Live => 1,
                    }])
                    .on_select(cx.listener(|this, i: &usize, _, cx| {
                        this.view = if *i == 0 {
                            ViewMode::Source
                        } else {
                            ViewMode::Live
                        };
                        cx.notify();
                    })),
            )
            .child(
                IconButton::new("toggle-outline", IconName::FormatListBulleted)
                    .tooltip("Outline")
                    .selected(self.outline_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.outline_open = !this.outline_open;
                        cx.notify();
                    })),
            )
            .child(IconButton::new("more", IconName::MoreVert).tooltip("More"));

        let body = div()
            .id("note-scroll")
            .flex_1()
            .min_w(px(0.0))
            .overflow_y_scroll()
            .px(px(28.0))
            .pt(px(12.0))
            // room for the toolbar floating over the bottom
            .pb(px(110.0))
            .child(
                div()
                    .w_full()
                    .max_w(px(680.0))
                    .mx_auto()
                    .when_some(self.status.clone(), |d, status| {
                        d.child(
                            div()
                                .mb(px(12.0))
                                .type_style(type_scale::BODY_MEDIUM)
                                .text_color(c.error)
                                .child(status),
                        )
                    })
                    .child(match &self.selected {
                        Some(note) => div()
                            .type_style(type_scale::HEADLINE_MEDIUM)
                            .text_color(c.on_surface)
                            .child(note.title.clone()),
                        None => div()
                            .type_style(type_scale::BODY_LARGE)
                            .text_color(c.on_surface_variant)
                            .child("Select a note"),
                    })
                    .when_some(self.text.clone(), |d, text| {
                        d.child(
                            div()
                                .mt(px(12.0))
                                .text_color(c.on_surface)
                                .map(|d| match self.view {
                                    ViewMode::Source => d
                                        .font_family("Consolas")
                                        .text_size(px(13.0))
                                        .line_height(px(21.0)),
                                    ViewMode::Live => d.type_style(type_scale::BODY_LARGE),
                                })
                                .child(text),
                        )
                    }),
            );

        let outline_col = (!heads.is_empty()).then(|| {
            self.render_outline(
                &heads,
                lerp(OUTLINE_COLLAPSED, OUTLINE_EXPANDED, outline),
                cx,
            )
        });

        let toolbar = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(28.0))
            .flex()
            .justify_center()
            .child(
                FloatingToolbar::new().children(
                    [
                        ("fmt-bold", IconName::FormatBold, "Bold"),
                        ("fmt-italic", IconName::FormatItalic, "Italic"),
                        ("fmt-strike", IconName::FormatStrikethrough, "Strikethrough"),
                        ("fmt-heading", IconName::Title, "Heading"),
                        ("fmt-list", IconName::FormatListBulleted, "List"),
                        ("fmt-task", IconName::CheckBox, "Task list"),
                        ("fmt-code", IconName::Code, "Code"),
                        ("fmt-link", IconName::Link, "Link"),
                    ]
                    .map(|(id, icon, tip)| {
                        IconButton::new(id, icon)
                            .tooltip(tip)
                            .shape(ButtonShape::Round)
                    }),
                ),
            );

        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .bg(c.surface)
            .rounded(shape::SMALL * (1.0 - slide))
            .overflow_hidden()
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(body)
                    .children(outline_col),
            )
            .child(toolbar)
            .when_some(words, |d, n| {
                d.child(
                    div()
                        .absolute()
                        .left(px(24.0))
                        .bottom(px(8.0))
                        .type_style(type_scale::BODY_SMALL)
                        .text_color(c.on_surface_variant)
                        .child(format!("{n} words")),
                )
            })
    }

    /// The outline column on the right of the note: short ticks when narrow, titles when wide.
    fn render_outline(
        &self,
        heads: &[Heading],
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = cx.theme().colors.clone();
        let expanded = self.outline_open;
        let rows = heads.iter().enumerate().map(|(i, h)| {
            let active = i == self.outline_active;
            let level = usize::from(h.level);
            let row = div()
                .id(("outline", i))
                .flex()
                .items_center()
                .h(px(26.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.outline_active = i;
                    cx.notify();
                }));
            if expanded {
                row.pl(px(8.0 + (level - 1) as f32 * 10.0))
                    .border_l(px(1.5))
                    .border_color(if active { c.primary } else { c.outline_variant })
                    .type_style(type_scale::BODY_SMALL)
                    .text_color(if active {
                        c.primary
                    } else {
                        c.on_surface_variant
                    })
                    .child(div().min_w(px(0.0)).truncate().child(h.text.clone()))
            } else {
                let tick = match level {
                    1 => 18.0,
                    2 => 12.0,
                    _ => 8.0,
                };
                row.justify_end().child(
                    div()
                        .w(px(tick))
                        .h(px(2.5))
                        .rounded(shape::FULL)
                        .bg(if active { c.primary } else { c.outline_variant }),
                )
            }
        });
        div()
            .id("outline")
            .flex_none()
            .w(px(width))
            .mr(px(12.0))
            .pt(px(14.0))
            .overflow_y_scroll()
            .children(rows)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors.clone();
        // 0 = normal, 1 = focus mode. The panes slide off the left edge and the note pane grows
        // over the margins and the title bar until it fills the window.
        let slide = animate_value(
            "focus-slide",
            if self.focus { 1.0 } else { 0.0 },
            SLIDE_MS,
            window,
            cx,
        );

        let rail = self.render_rail(slide, cx);
        let tree = self.render_tree_pane(slide, cx);
        let note = self.render_note_pane(slide, window, cx);

        div()
            .relative()
            .size_full()
            .bg(c.surface_container)
            .text_color(c.on_surface)
            .child(
                div()
                    .flex()
                    .size_full()
                    .overflow_hidden()
                    .pt(px(lerp(title_bar::HEIGHT, 0.0, slide)))
                    .pb(px(lerp(GAP, 0.0, slide)))
                    .px(px(lerp(GAP, 0.0, slide)))
                    .child(rail)
                    .child(tree)
                    .child(note),
            )
            .child(title_bar(cx))
    }
}
