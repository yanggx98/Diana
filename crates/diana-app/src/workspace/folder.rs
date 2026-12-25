use diana_core::folder_view::{self, FolderScope};

use super::*;
use crate::folder_view::{FolderView, FolderViewEvent};

impl Workspace {
    /// Opens the dedicated directory overview page for `path` (including the vault root).
    /// Respects unsaved-edit save guards identically to [`Workspace::select_note`].
    pub(super) fn select_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.sidebar.selected_notes.clear();
        self.sidebar.selection_anchor = None;
        if let Some(change) = &mut self.file_change {
            change.next = Some(PendingTarget::Folder(path));
            return;
        }
        if self.session.folder_path() == Some(path.as_path()) {
            self.session.pending_select = None;
            return;
        }
        if self.session.save == SaveState::Saving {
            self.session.pending_select = Some(PendingTarget::Folder(path));
            return;
        }
        if self.session.is_modified(cx) {
            if self.session.save.blocks_switching() {
                self.status = Some(tr("unsaved_switch").into());
                cx.notify();
                return;
            }
            self.session.pending_select = Some(PendingTarget::Folder(path));
            self.flush_save(cx);
            return;
        }
        let (Some(vault), Some(tree)) = (self.vault.clone(), self.tree.as_ref()) else {
            return;
        };
        let Some(folder) = tree.find_folder(&path).cloned() else {
            return;
        };
        let scope = FolderScope::Direct;
        let skeleton = folder_view::skeleton(vault.root(), &folder, scope);
        let icons = self.note_icons.clone();
        let layout = self.folder_layout;
        let sort = self.folder_sort;

        let view = cx.new(|_| FolderView::new(skeleton, icons, layout, sort));
        let sub = cx.subscribe(&view, |this, _, event: &FolderViewEvent, cx| {
            this.on_folder_view_event(event, cx)
        });
        self.session = NoteSession::default();
        self.session.attach_folder(path.clone(), view.clone(), sub);
        self.scroll_velocity = 0.0;
        self.indexes.clear_backlinks();
        self.overlays.dialog = None;
        self.overlays.canvas = None;
        self.overlays.slash_menu = None;
        self.overlays.link_menu = None;
        self.overlays.quick_insert_menu = None;
        self.overlays.pending_drawing = false;
        self.overlays.pending_edit_drawing = None;
        self.animation.reset_indicator();
        self.spawn_folder_scan(vault.root().to_path_buf(), folder, scope, view, cx);
        cx.notify();
    }

    /// Re-syncs the currently open folder page with the latest vault tree and icons.
    /// If the open folder disappeared, falls back to its nearest existing ancestor or closes.
    pub(super) fn refresh_open_folder(&mut self, cx: &mut Context<Self>) {
        let (Some(vault), Some(tree), Some(current_path), Some(view)) = (
            self.vault.as_ref(),
            self.tree.as_ref(),
            self.session.folder_path().map(Path::to_path_buf),
            self.session.folder_view().cloned(),
        ) else {
            return;
        };
        if let Some(folder) = tree.find_folder(&current_path).cloned() {
            let scope = view.read(cx).scope();
            let icons = self.note_icons.clone();
            view.update(cx, |v, cx| v.set_icons(icons, cx));
            self.spawn_folder_scan(vault.root().to_path_buf(), folder, scope, view, cx);
            return;
        }
        // Folder was deleted externally: walk up to the nearest surviving ancestor inside the vault.
        let mut parent = current_path.parent();
        while let Some(dir) = parent {
            if dir.starts_with(vault.root()) && tree.find_folder(dir).is_some() {
                let target = dir.to_path_buf();
                self.select_folder(target, cx);
                return;
            }
            if dir == vault.root() {
                break;
            }
            parent = dir.parent();
        }
        self.session = NoteSession::default();
        cx.notify();
    }

    pub(super) fn sync_open_folder_icons(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.session.folder_view().cloned() {
            let icons = self.note_icons.clone();
            view.update(cx, |v, cx| v.set_icons(icons, cx));
        }
    }

    fn spawn_folder_scan(
        &mut self,
        root: PathBuf,
        folder: Folder,
        scope: FolderScope,
        view: Entity<FolderView>,
        cx: &mut Context<Self>,
    ) {
        self.folder_scan_seq = self.folder_scan_seq.wrapping_add(1);
        let seq = self.folder_scan_seq;
        cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_executor()
                .spawn(async move { folder_view::scan(&root, &folder, scope) })
                .await;
            this.update(cx, |this, cx| {
                if this.folder_scan_seq != seq || this.session.folder_view() != Some(&view) {
                    return;
                }
                let icons = this.note_icons.clone();
                view.update(cx, |v, cx| v.set_snapshot(snapshot, icons, cx));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn on_folder_view_event(&mut self, event: &FolderViewEvent, cx: &mut Context<Self>) {
        match event {
            FolderViewEvent::OpenNote(note) => {
                self.expand_ancestors(&note.path);
                self.select_note(note.clone(), cx);
            }
            FolderViewEvent::OpenFolder(path) => {
                self.expand_ancestors(path);
                self.select_folder(path.clone(), cx);
            }
            FolderViewEvent::CreateNote(dir) => {
                if self.vault.as_ref().is_some_and(|v| dir != v.root()) {
                    self.sidebar.expanded.insert(dir.clone());
                }
                self.create_note_in(dir.clone(), cx);
            }
            FolderViewEvent::CreateBoard(dir) => {
                if self.vault.as_ref().is_some_and(|v| dir != v.root()) {
                    self.sidebar.expanded.insert(dir.clone());
                }
                self.create_board_in(dir.clone(), cx);
            }
            FolderViewEvent::CreateFolder(dir) => {
                if self.vault.as_ref().is_some_and(|v| dir != v.root()) {
                    self.sidebar.expanded.insert(dir.clone());
                }
                self.pending_new_folder = Some(dir.clone());
                cx.notify();
            }
            FolderViewEvent::PickFolderIcon(dir, at) => {
                self.pending_folder_icon = Some((dir.clone(), *at));
                cx.notify();
            }
            FolderViewEvent::NoteMenu(note, at) => {
                self.open_menu(note.clone(), *at, cx);
            }
            FolderViewEvent::FolderMenu(path, at) => {
                self.overlays.multi_menu = None;
                self.overlays.folder_menu = Some((path.clone(), *at));
                cx.notify();
            }
            FolderViewEvent::LayoutChanged(layout) => {
                self.folder_layout = *layout;
                let id = layout.id().to_owned();
                self.remember(move |c| c.folder_view_layout = Some(id));
            }
            FolderViewEvent::SortChanged(sort) => {
                self.folder_sort = *sort;
                let id = sort.id().to_owned();
                self.remember(move |c| c.folder_view_sort = Some(id));
            }
            FolderViewEvent::ScopeChanged(scope) => {
                if let (Some(vault), Some(tree), Some(path), Some(view)) = (
                    self.vault.as_ref(),
                    self.tree.as_ref(),
                    self.session.folder_path().map(Path::to_path_buf),
                    self.session.folder_view().cloned(),
                ) && let Some(folder) = tree.find_folder(&path).cloned()
                {
                    let skel = folder_view::skeleton(vault.root(), &folder, *scope);
                    let icons = self.note_icons.clone();
                    view.update(cx, |v, cx| v.set_snapshot(skel, icons, cx));
                    self.spawn_folder_scan(vault.root().to_path_buf(), folder, *scope, view, cx);
                }
            }
            FolderViewEvent::DropItems {
                target_folder,
                items,
            } => {
                self.perform_move_tree_item(items.clone(), target_folder.clone(), cx);
            }
        }
    }

    pub(super) fn navigate_pending(&mut self, target: PendingTarget, cx: &mut Context<Self>) {
        match target {
            PendingTarget::Note(note) => self.select_note(note, cx),
            PendingTarget::Folder(path) => self.select_folder(path, cx),
        }
    }
}
