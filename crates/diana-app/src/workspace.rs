use std::{collections::HashSet, path::Path, path::PathBuf};

use diana_core::{
    Document, Folder, Format, Heading, Note, TreeRow, TreeRowKind, Vault, VaultError, headings,
    top_level_folders, visible_rows,
};
use gpui::{
    App, Context, Entity, IntoElement, KeyBinding, Render, ScrollHandle, SharedString,
    Subscription, Task, Window, actions, div, prelude::*, px,
};
use material_for_gpui::{animate_value, prelude::*};

use crate::editor::{Editor, EditorEvent, Palette};
use crate::save::{AUTOSAVE_DELAY, ExternalAction, SaveState, external_action};
use crate::title_bar::{self, title_bar};

const RAIL_WIDTH: f32 = 80.0;
const TREE_WIDTH: f32 = 260.0;
/// Gap between the panes, and between the panes and the window edge.
const GAP: f32 = 8.0;
const OUTLINE_COLLAPSED: f32 = 26.0;
const OUTLINE_EXPANDED: f32 = 124.0;
/// How long panes take to slide in and out.
const SLIDE_MS: u64 = 300;

actions!(workspace, [Save]);

/// Registers the window-level key bindings.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("secondary-s", Save, None)]);
}

/// Why the conflict dialog is showing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictDialog {
    /// The file changed on disk while the editor has unsaved edits.
    Changed,
    /// The file is gone.
    Removed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Source,
    Live,
}

/// The editor's colors from the app theme. This is the only place the editor meets the UI
/// component library's theme.
fn editor_palette(cx: &App) -> Palette {
    let c = &cx.theme().colors;
    Palette {
        link: c.primary,
        code_background: c.surface_container_highest,
        marker: c.on_surface_variant,
        caret: c.primary,
        selection: c.primary.opacity(0.3),
        quote_bar: c.outline_variant,
        code_block_background: c.surface_container_highest.opacity(0.6),
        rule: c.outline_variant,
        table_border: c.outline_variant,
        table_header_background: c.surface_container_high,
        image_placeholder: c.on_surface_variant,
    }
}

/// The folder a new note goes in: the selected note's folder, else the vault root.
fn target_folder(selected: Option<&Note>, root: &Path) -> PathBuf {
    selected
        .and_then(|n| n.path.parent())
        .map_or_else(|| root.to_path_buf(), Path::to_path_buf)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The main window: navigation rail, file tree and the selected note.
pub struct Workspace {
    vault: Option<Vault>,
    /// `None` until the first scan finishes.
    tree: Option<Folder>,
    /// Folders the user has opened.
    expanded: HashSet<PathBuf>,
    selected: Option<Note>,
    /// The editor for the selected note, once it has been read.
    editor: Option<Entity<Editor>>,
    /// The note the editor was loaded from (differs from `selected` while loading).
    editor_note: Option<Note>,
    editor_sub: Option<Subscription>,
    /// The note area's scroll container, which the editor keeps the caret inside.
    note_scroll: ScrollHandle,
    save: SaveState,
    /// Pending autosave; dropping it cancels the wait.
    save_timer: Option<Task<()>>,
    /// A note to open once the current one has been saved.
    pending_select: Option<Note>,
    dialog: Option<ConflictDialog>,
    /// A close was refused because saving failed; a second close discards the edits.
    close_warned: bool,
    /// Focus the editor as soon as it exists (a note was just created).
    pending_focus: bool,
    _activation: Option<Subscription>,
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
        let mut this = Self {
            vault: None,
            tree: None,
            expanded: HashSet::new(),
            selected: None,
            editor: None,
            editor_note: None,
            editor_sub: None,
            note_scroll: ScrollHandle::new(),
            save: SaveState::Saved,
            save_timer: None,
            pending_select: None,
            dialog: None,
            close_warned: false,
            pending_focus: false,
            _activation: None,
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
        // save when the window loses focus; look for outside changes when it gets it back
        this._activation = Some(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.check_external(cx);
            } else {
                this.flush_save(cx);
            }
        }));
        let me = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            me.update(cx, |this, cx| this.can_close(cx)).unwrap_or(true)
        });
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

    fn toggle_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_path_buf());
        }
        cx.notify();
    }

    fn select_note(&mut self, note: Note, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&note) && self.editor.is_some() {
            return;
        }
        if let Some(editor) = &self.editor
            && editor.read(cx).doc().is_modified()
        {
            if self.save.blocks_switching() {
                self.status = Some(
                    "This note has changes that could not be saved. Resolve that before opening another note."
                        .into(),
                );
                cx.notify();
                return;
            }
            // save first; the switch happens when the write has finished
            self.pending_select = Some(note);
            self.flush_save(cx);
            return;
        }
        self.pending_select = None;
        self.selected = Some(note.clone());
        self.editor = None;
        self.editor_note = None;
        self.editor_sub = None;
        self.save = SaveState::Saved;
        self.save_timer = None;
        self.dialog = None;
        self.close_warned = false;
        self.outline_active = 0;
        cx.notify();
        let Some(vault) = self.vault.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move { vault.read_bytes(&target) })
                .await;
            this.update(cx, |this, cx| {
                // The user may have clicked another note while this one was loading.
                if this.selected.as_ref() != Some(&note) {
                    return;
                }
                match result {
                    Ok(bytes) => match Document::from_bytes(&bytes) {
                        Ok(doc) => {
                            this.open_editor(note, doc, cx);
                            this.status = None;
                        }
                        Err(e) => this.status = Some(format!("{}: {e}", note.title).into()),
                    },
                    Err(e) => this.status = Some(e.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Creates an empty note next to the selected one and opens it.
    fn new_note(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else {
            return;
        };
        let folder = target_folder(self.selected.as_ref(), vault.root());
        cx.spawn(async move |this, cx| {
            let (v, f) = (vault.clone(), folder.clone());
            let result = cx
                .background_executor()
                .spawn(async move { v.create_note(&f) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(note) => {
                    // show the new note: open its folder and the folders above it
                    let mut dir = Some(folder.as_path());
                    while let Some(d) = dir.filter(|d| *d != vault.root()) {
                        this.expanded.insert(d.to_path_buf());
                        dir = d.parent();
                    }
                    this.reload(cx);
                    this.pending_focus = true;
                    this.select_note(note, cx);
                }
                Err(e) => {
                    this.status = Some(e.to_string().into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Applies a toolbar format to the open note and puts the focus back in the editor.
    fn apply_format(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        editor.update(cx, |e, cx| e.apply_format(format, cx));
        editor.read(cx).focus(window);
    }

    fn open_editor(&mut self, note: Note, doc: Document, cx: &mut Context<Self>) {
        let handle = self.note_scroll.clone();
        let live = self.view == ViewMode::Live;
        let palette = editor_palette(cx);
        let base_dir = note.path.parent().map(Path::to_path_buf);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(doc, cx);
            editor.set_base_dir(base_dir, cx);
            editor.set_scroll_handle(handle);
            editor.set_live(live, cx);
            editor.set_palette(palette, cx);
            editor
        });
        self.editor_sub = Some(cx.subscribe(&editor, |this, _, _: &EditorEvent, cx| {
            this.on_editor_changed(cx)
        }));
        self.editor = Some(editor);
        self.editor_note = Some(note);
        self.save = SaveState::Saved;
    }

    // ---- saving ------------------------------------------------------------------------

    fn on_editor_changed(&mut self, cx: &mut Context<Self>) {
        self.save = self.save.after_change();
        self.close_warned = false;
        if self.save != SaveState::Conflict {
            self.schedule_save(cx);
        }
        cx.notify();
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
    }

    /// Saves now instead of waiting for the autosave delay.
    fn flush_save(&mut self, cx: &mut Context<Self>) {
        self.save_timer = None;
        self.save_now(cx);
    }

    fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save_timer = None;
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        if matches!(self.save, SaveState::Saving | SaveState::Conflict) {
            return;
        }
        let (text, bytes, hash) = {
            let doc = editor.read(cx).doc();
            if !doc.is_modified() {
                self.save = SaveState::Saved;
                cx.notify();
                return;
            }
            (doc.text().to_owned(), doc.to_bytes(), doc.disk_hash())
        };
        self.save = SaveState::Saving;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (written, target) = (bytes.clone(), note.clone());
            let result = cx
                .background_executor()
                .spawn(async move { vault.write_checked(&target, &written, hash) })
                .await;
            this.update(cx, |this, cx| {
                this.finish_save(editor, note, text, bytes, result, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_save(
        &mut self,
        editor: Entity<Editor>,
        note: Note,
        text: String,
        bytes: Vec<u8>,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        let current = self.editor.as_ref() == Some(&editor);
        match result {
            Ok(hash) => {
                editor.update(cx, |e, _| e.doc_mut().mark_saved(text, &bytes, hash));
                self.close_warned = false;
                if current {
                    let modified = editor.read(cx).doc().is_modified();
                    self.save = SaveState::after_write(modified);
                    if modified {
                        self.schedule_save(cx);
                    }
                }
                if let Some(next) = self.pending_select.take() {
                    self.select_note(next, cx);
                }
            }
            Err(VaultError::Conflict(_)) => {
                self.pending_select = None;
                if current {
                    self.save = SaveState::Conflict;
                    self.dialog = Some(ConflictDialog::Changed);
                }
            }
            Err(e) => {
                self.pending_select = None;
                let message = format!("Couldn't save {}: {e}", note.title);
                if current {
                    self.save = SaveState::Failed(message.clone());
                }
                self.status = Some(message.into());
            }
        }
        cx.notify();
    }

    /// Called when the window is asked to close. Saves first (a single small write on the UI
    /// thread is acceptable while quitting). When that fails the first close is refused with a
    /// message; closing again discards the edits.
    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return true;
        };
        let (bytes, hash) = {
            let doc = editor.read(cx).doc();
            if !doc.is_modified() {
                return true;
            }
            (doc.to_bytes(), doc.disk_hash())
        };
        if self.close_warned {
            return true;
        }
        if self.save == SaveState::Saving {
            // the autosave in flight changes the file under our feet; a second write now would
            // look like an outside change. It finishes in moments: close again then.
            self.status = Some("Saving your changes. Close again in a moment.".into());
            cx.notify();
            return false;
        }
        match vault.write_checked(&note, &bytes, hash) {
            Ok(_) => true,
            Err(e) => {
                self.close_warned = true;
                self.save = match e {
                    VaultError::Conflict(_) => {
                        self.dialog = Some(ConflictDialog::Changed);
                        SaveState::Conflict
                    }
                    _ => SaveState::Failed(e.to_string()),
                };
                self.status = Some(
                    format!(
                        "{} has changes that could not be saved. Close again to discard them.",
                        note.title
                    )
                    .into(),
                );
                cx.notify();
                false
            }
        }
    }

    // ---- changes made outside Diana ----------------------------------------------------

    /// Compares the file on disk with what the editor was loaded from.
    fn check_external(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        if self.save == SaveState::Saving {
            return;
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { vault.current_hash(&note) })
                .await;
            this.update(cx, |this, cx| this.apply_external(editor, result, cx))
                .ok();
        })
        .detach();
    }

    fn apply_external(
        &mut self,
        editor: Entity<Editor>,
        result: Result<u64, VaultError>,
        cx: &mut Context<Self>,
    ) {
        if self.editor.as_ref() != Some(&editor) || self.save == SaveState::Saving {
            return;
        }
        let doc = editor.read(cx).doc();
        let missing = matches!(
            &result,
            Err(VaultError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
        );
        let changed = matches!(&result, Ok(h) if *h != doc.disk_hash());
        match external_action(doc.is_modified(), changed, missing) {
            ExternalAction::Nothing => {}
            ExternalAction::Reload => self.reload_from_disk(cx),
            ExternalAction::Conflict => {
                self.save = SaveState::Conflict;
                self.save_timer = None;
                self.dialog = Some(ConflictDialog::Changed);
            }
            ExternalAction::Missing => {
                self.save = SaveState::Conflict;
                self.save_timer = None;
                self.dialog = Some(ConflictDialog::Removed);
            }
        }
        cx.notify();
    }

    /// Replaces the editor's contents with what is on disk, discarding unsaved edits.
    fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let target = note.clone();
            let result = cx
                .background_executor()
                .spawn(async move { vault.read_bytes(&target) })
                .await;
            this.update(cx, |this, cx| {
                if this.editor.as_ref() != Some(&editor) {
                    return;
                }
                match result.map_err(|e| e.to_string()).and_then(|bytes| {
                    Document::from_bytes(&bytes).map_err(|e| format!("{}: {e}", note.title))
                }) {
                    Ok(doc) => {
                        editor.update(cx, |e, cx| e.set_document(doc, cx));
                        this.save = SaveState::Saved;
                        this.save_timer = None;
                    }
                    Err(message) => this.status = Some(message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Closes the open note (its file was removed).
    fn close_note(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.editor = None;
        self.editor_note = None;
        self.editor_sub = None;
        self.selected = None;
        self.save = SaveState::Saved;
        self.save_timer = None;
        self.reload(cx);
        cx.notify();
    }

    fn render_dialog(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (title, body) = match self.dialog {
            Some(ConflictDialog::Removed) => (
                "File removed",
                "This note's file was removed from disk. Your edits are still here.",
            ),
            _ => (
                "File changed on disk",
                "This note was changed outside Diana while you have unsaved edits. Diana never overwrites the file.",
            ),
        };
        let second = if self.dialog == Some(ConflictDialog::Removed) {
            Button::new("dialog-close-note", "Close note")
                .text()
                .on_click(cx.listener(|this, _, _, cx| this.close_note(cx)))
        } else {
            Button::new("dialog-reload", "Reload from disk")
                .text()
                .on_click(cx.listener(|this, _, _, cx| this.reload_from_disk(cx)))
        };
        let me = cx.entity();
        Dialog::new(title)
            .open(self.dialog.is_some())
            .child(body)
            .action(
                Button::new("dialog-keep", "Keep editing")
                    .text()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dialog = None;
                        cx.notify();
                    })),
            )
            .action(second)
            .on_dismiss(move |_, cx| {
                me.update(cx, |this, cx| {
                    this.dialog = None;
                    cx.notify();
                })
            })
    }

    /// The line under the note's title: its folder and whether it is saved.
    fn subtitle(&self) -> String {
        let folder = self.folder_label();
        if self.editor.is_some() {
            format!("{folder} · {}", self.save.label())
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
        let rows = match &self.tree {
            Some(tree) => visible_rows(tree, &self.expanded),
            None => Vec::new(),
        };
        let empty = self.tree.is_some() && rows.is_empty();
        let empty_text = "No notes yet.".to_owned();
        let loading = self.tree.is_none() && self.status.is_none();
        let items: Vec<TreeItem> = rows.into_iter().map(|r| self.tree_row(r, cx)).collect();

        let vault_name = self
            .vault
            .as_ref()
            .and_then(|v| v.root().file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Notes".to_owned());
        let count_text = self
            .tree
            .as_ref()
            .map(|tree| format!("{} notes", tree.note_count()));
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
                        .tooltip("New note")
                        .on_click(cx.listener(|this, _, _, cx| this.new_note(cx)))
                        .elevation(1)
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
        let text: Option<String> = self
            .editor
            .as_ref()
            .map(|e| e.read(cx).doc().text().to_owned());
        let heads: Vec<Heading> = text.as_deref().map(headings).unwrap_or_default();
        let outline = animate_value(
            "outline-width",
            if self.outline_open { 1.0 } else { 0.0 },
            250,
            window,
            cx,
        );
        let words = text.as_deref().map(|t| t.split_whitespace().count());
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
                            .child(self.subtitle()),
                    ),
            )
            .child(
                SegmentedButton::new("view-mode")
                    .compact(true)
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
                        let live = this.view == ViewMode::Live;
                        if let Some(editor) = &this.editor {
                            editor.update(cx, |e, cx| e.set_live(live, cx));
                        }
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
            .track_scroll(&self.note_scroll)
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
                    .when_some(self.editor.clone(), |d, editor| {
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
                                .child(editor),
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
                FloatingToolbar::new().height(48.0).children(
                    [
                        ("fmt-bold", IconName::FormatBold, "Bold", Format::Bold),
                        (
                            "fmt-italic",
                            IconName::FormatItalic,
                            "Italic",
                            Format::Italic,
                        ),
                        (
                            "fmt-strike",
                            IconName::FormatStrikethrough,
                            "Strikethrough",
                            Format::Strike,
                        ),
                        ("fmt-heading", IconName::Title, "Heading", Format::Heading),
                        (
                            "fmt-list",
                            IconName::FormatListBulleted,
                            "List",
                            Format::List,
                        ),
                        ("fmt-task", IconName::CheckBox, "Task list", Format::Task),
                        ("fmt-code", IconName::Code, "Code", Format::Code),
                        ("fmt-link", IconName::Link, "Link", Format::Link),
                    ]
                    .map(|(id, icon, tip, format)| {
                        IconButton::new(id, icon)
                            .tooltip(tip)
                            .size(ButtonSize::ExtraSmall)
                            .shape(ButtonShape::Round)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_format(format, window, cx)
                            }))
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

        if self.pending_focus
            && let Some(editor) = &self.editor
        {
            editor.read(cx).focus(window);
            self.pending_focus = false;
        }
        let rail = self.render_rail(slide, cx);
        let tree = self.render_tree_pane(slide, cx);
        let note = self.render_note_pane(slide, window, cx);

        div()
            .relative()
            .size_full()
            .on_action(cx.listener(|this, _: &Save, _, cx| this.flush_save(cx)))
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
            .child(self.render_dialog(cx))
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

    struct Fixture {
        dir: tempfile::TempDir,
        ws: Entity<Workspace>,
        vault: Vault,
    }

    fn open_vault<'a>(
        files: &[(&str, &[u8])],
        cx: &'a mut TestAppContext,
    ) -> (Fixture, &'a mut VisualTestContext) {
        cx.update(|cx| {
            material_for_gpui::init(cx, 0x6750A4, ThemeMode::Light);
            crate::editor::init(cx);
        });
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let vault = Vault::open(dir.path()).unwrap();
        let v = vault.clone();
        let (ws, cx) = cx.add_window_view(|window, cx| Workspace::new(Ok(v), window, cx));
        cx.run_until_parked();
        (Fixture { dir, ws, vault }, cx)
    }

    fn note(f: &Fixture, name: &str) -> Note {
        Note {
            path: f.dir.path().join(name),
            title: name.trim_end_matches(".md").to_owned(),
        }
    }

    fn open_note(f: &Fixture, name: &str, cx: &mut VisualTestContext) {
        let n = note(f, name);
        f.ws.update(cx, |w, cx| w.select_note(n, cx));
        cx.run_until_parked();
    }

    fn type_text(f: &Fixture, text: &str, cx: &mut VisualTestContext) {
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, cx| e.edit(cx, |d, now| d.insert(text, now)));
    }

    fn save_state(f: &Fixture, cx: &VisualTestContext) -> SaveState {
        f.ws.read_with(cx, |w, _| w.save.clone())
    }

    #[test]
    fn new_notes_go_in_the_selected_notes_folder() {
        let root = Path::new("/v");
        let note = Note {
            path: PathBuf::from("/v/Work/Projects/a.md"),
            title: "a".into(),
        };
        assert_eq!(
            target_folder(Some(&note), root),
            PathBuf::from("/v/Work/Projects")
        );
        assert_eq!(target_folder(None, root), PathBuf::from("/v"));
    }

    #[gpui::test]
    fn new_note_is_created_opened_and_never_overwrites(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("Untitled.md", b"mine"), ("Work/x.md", b"x")], cx);
        open_note(&f, "Work/x.md", cx);
        f.ws.update(cx, |w, cx| w.new_note(cx));
        cx.run_until_parked();
        let created = f.dir.path().join("Work").join("Untitled.md");
        assert!(created.exists());
        assert_eq!(fs::read(f.dir.path().join("Untitled.md")).unwrap(), b"mine");
        let selected = f.ws.read_with(cx, |w, _| w.selected.clone()).unwrap();
        assert_eq!(selected.path, created);
        assert!(f.ws.read_with(cx, |w, _| w.editor.is_some()));
        // from the root, with the first name taken
        f.ws.update(cx, |w, cx| {
            w.selected = None;
            w.editor = None;
            w.new_note(cx)
        });
        cx.run_until_parked();
        assert!(f.dir.path().join("Untitled 2.md").exists());
    }

    #[gpui::test]
    fn toolbar_bold_wraps_the_selection(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"a word b")], cx);
        open_note(&f, "a.md", cx);
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        editor.update(cx, |e, _| {
            e.doc_mut()
                .set_selection(diana_core::Selection { anchor: 2, head: 6 });
        });
        f.ws.update_in(cx, |w, window, cx| {
            w.apply_format(diana_core::Format::Bold, window, cx)
        });
        let text = editor.read_with(cx, |e, _| e.doc().text().to_owned());
        assert_eq!(text, "a **word** b");
        assert_eq!(save_state(&f, cx), SaveState::Dirty);
    }

    #[gpui::test]
    fn format_buttons_do_nothing_without_a_note(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"x")], cx);
        f.ws.update_in(cx, |w, window, cx| {
            w.apply_format(diana_core::Format::Bold, window, cx)
        });
        assert!(f.ws.read_with(cx, |w, _| w.editor.is_none() && w.status.is_none()));
    }

    #[gpui::test]
    fn switching_notes_saves_the_edit_to_the_old_note(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"A\n"), ("b.md", b"B\n")], cx);
        open_note(&f, "a.md", cx);
        type_text(&f, "X", cx);
        // switch within the autosave delay
        open_note(&f, "b.md", cx);
        assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"XA\n");
        assert_eq!(fs::read(f.dir.path().join("b.md")).unwrap(), b"B\n");
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().text().to_owned()),
            "B\n"
        );
    }

    #[gpui::test]
    fn autosave_writes_after_the_delay(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("a.md", b"A\n")], cx);
        open_note(&f, "a.md", cx);
        type_text(&f, "X", cx);
        assert_eq!(save_state(&f, cx), SaveState::Dirty);
        assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"A\n");
        cx.executor()
            .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
        cx.run_until_parked();
        assert_eq!(fs::read(f.dir.path().join("a.md")).unwrap(), b"XA\n");
        assert_eq!(save_state(&f, cx), SaveState::Saved);
    }

    #[gpui::test]
    fn bom_and_crlf_survive_a_save(cx: &mut TestAppContext) {
        let original = [BOM, b"a\r\nb\r\n"].concat();
        let (f, cx) = open_vault(&[("n.md", &original)], cx);
        open_note(&f, "n.md", cx);
        type_text(&f, "X", cx);
        f.ws.update(cx, |w, cx| w.flush_save(cx));
        cx.run_until_parked();
        let expected = [BOM, b"Xa\r\nb\r\n"].concat();
        assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), expected);
    }

    #[gpui::test]
    fn an_unmodified_note_is_never_written(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"a\r\nb\nc")], cx);
        let path = f.dir.path().join("n.md");
        let before = fs::metadata(&path).unwrap().modified().unwrap();
        open_note(&f, "n.md", cx);
        f.ws.update(cx, |w, cx| w.flush_save(cx));
        cx.run_until_parked();
        assert_eq!(fs::read(&path).unwrap(), b"a\r\nb\nc");
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
        assert_eq!(save_state(&f, cx), SaveState::Saved);
    }

    #[gpui::test]
    fn a_save_never_overwrites_an_outside_change(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"mine\n")], cx);
        open_note(&f, "n.md", cx);
        type_text(&f, "X", cx);
        fs::write(f.dir.path().join("n.md"), b"theirs\n").unwrap();
        f.ws.update(cx, |w, cx| w.flush_save(cx));
        cx.run_until_parked();
        assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), b"theirs\n");
        assert_eq!(save_state(&f, cx), SaveState::Conflict);
        assert!(f.ws.read_with(cx, |w, _| w.dialog.is_some()));
        // the edit is still in the editor, and autosave stays paused
        type_text(&f, "Y", cx);
        cx.executor()
            .advance_clock(AUTOSAVE_DELAY + Duration::from_millis(50));
        cx.run_until_parked();
        assert_eq!(fs::read(f.dir.path().join("n.md")).unwrap(), b"theirs\n");
        assert_eq!(save_state(&f, cx), SaveState::Conflict);
        let _ = &f.vault;
    }

    #[gpui::test]
    fn an_outside_change_without_edits_reloads_silently(cx: &mut TestAppContext) {
        let (f, cx) = open_vault(&[("n.md", b"old\n")], cx);
        open_note(&f, "n.md", cx);
        fs::write(f.dir.path().join("n.md"), b"new\n").unwrap();
        f.ws.update(cx, |w, cx| w.check_external(cx));
        cx.run_until_parked();
        let editor = f.ws.read_with(cx, |w, _| w.editor.clone()).unwrap();
        assert_eq!(
            editor.read_with(cx, |e, _| e.doc().text().to_owned()),
            "new\n"
        );
        assert!(f.ws.read_with(cx, |w, _| w.dialog.is_none()));
        assert_eq!(save_state(&f, cx), SaveState::Saved);
    }
}
