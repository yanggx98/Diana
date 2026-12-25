use super::*;
use crate::canvas::CanvasView;
use crate::folder_view::FolderView;

/// A navigation target deferred while an in-flight save or file operation completes.
#[derive(Clone, Debug)]
pub(super) enum PendingTarget {
    Note(Note),
    Folder(PathBuf),
}

impl PendingTarget {
    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Note(note) => &note.path,
            Self::Folder(path) => path,
        }
    }
}

enum NotePhase {
    Closed,
    Loading {
        target: Rc<Note>,
        _task: Task<()>,
    },
    Failed(Note),
    Open {
        note: Note,
        editor: Entity<Editor>,
        _subscription: Subscription,
    },
    OpenBoard {
        note: Note,
        canvas: Entity<CanvasView>,
        disk_hash: u64,
        _subscription: Subscription,
    },
    OpenFolder {
        path: PathBuf,
        view: Entity<FolderView>,
        _subscription: Subscription,
    },
}

pub(super) struct NoteSession {
    phase: NotePhase,
    pub(super) scroll: ScrollHandle,
    pub(super) save: SaveState,
    pub(super) save_timer: Option<Task<()>>,
    pub(super) pending_select: Option<PendingTarget>,
    pub(super) close_warned: bool,
}

impl Default for NoteSession {
    fn default() -> Self {
        Self {
            phase: NotePhase::Closed,
            scroll: ScrollHandle::new(),
            save: SaveState::Saved,
            save_timer: None,
            pending_select: None,
            close_warned: false,
        }
    }
}

impl NoteSession {
    pub(super) fn is_loading(&self) -> bool {
        matches!(self.phase, NotePhase::Loading { .. })
    }

    pub(super) fn selected(&self) -> Option<&Note> {
        match &self.phase {
            NotePhase::Closed | NotePhase::OpenFolder { .. } => None,
            NotePhase::Loading { target, .. } => Some(target),
            NotePhase::Failed(note)
            | NotePhase::Open { note, .. }
            | NotePhase::OpenBoard { note, .. } => Some(note),
        }
    }

    pub(super) fn is_board(&self) -> bool {
        self.selected().is_some_and(Note::is_board)
    }

    pub(super) fn is_folder(&self) -> bool {
        matches!(self.phase, NotePhase::OpenFolder { .. })
    }

    pub(super) fn folder_path(&self) -> Option<&Path> {
        match &self.phase {
            NotePhase::OpenFolder { path, .. } => Some(path.as_path()),
            _ => None,
        }
    }

    pub(super) fn folder_view(&self) -> Option<&Entity<FolderView>> {
        match &self.phase {
            NotePhase::OpenFolder { view, .. } => Some(view),
            _ => None,
        }
    }

    pub(super) fn relocate_folder(&mut self, new_path: PathBuf) {
        if let NotePhase::OpenFolder { path, .. } = &mut self.phase {
            *path = new_path;
        }
    }

    pub(super) fn loaded(&self) -> Option<(&Note, &Entity<Editor>)> {
        match &self.phase {
            NotePhase::Open { note, editor, .. } => Some((note, editor)),
            _ => None,
        }
    }

    pub(super) fn loaded_board(&self) -> Option<(&Note, &Entity<CanvasView>, u64)> {
        match &self.phase {
            NotePhase::OpenBoard {
                note,
                canvas,
                disk_hash,
                ..
            } => Some((note, canvas, *disk_hash)),
            _ => None,
        }
    }

    pub(super) fn snapshot(&self) -> Option<(Note, Entity<Editor>)> {
        self.loaded()
            .map(|(note, editor)| (note.clone(), editor.clone()))
    }

    pub(super) fn board_snapshot(&self) -> Option<(Note, Entity<CanvasView>, u64)> {
        self.loaded_board()
            .map(|(note, canvas, hash)| (note.clone(), canvas.clone(), hash))
    }

    pub(super) fn note(&self) -> Option<&Note> {
        match &self.phase {
            NotePhase::Open { note, .. } | NotePhase::OpenBoard { note, .. } => Some(note),
            _ => None,
        }
    }

    pub(super) fn editor(&self) -> Option<&Entity<Editor>> {
        self.loaded().map(|(_, editor)| editor)
    }

    pub(super) fn board(&self) -> Option<&Entity<CanvasView>> {
        self.loaded_board().map(|(_, canvas, _)| canvas)
    }

    pub(super) fn is_loaded(&self) -> bool {
        matches!(
            self.phase,
            NotePhase::Open { .. } | NotePhase::OpenBoard { .. }
        )
    }

    pub(super) fn is_modified(&self, cx: &App) -> bool {
        match &self.phase {
            NotePhase::Open { editor, .. } => editor.read(cx).doc().is_modified(),
            NotePhase::OpenBoard { canvas, .. } => canvas.read(cx).is_dirty(),
            _ => false,
        }
    }

    pub(super) fn set_board_disk_hash(&mut self, target: &Entity<CanvasView>, hash: u64) {
        if let NotePhase::OpenBoard {
            canvas, disk_hash, ..
        } = &mut self.phase
            && canvas == target
        {
            *disk_hash = hash;
        }
    }

    pub(super) fn relocate(&mut self, target: Note, cx: &mut Context<Workspace>) {
        match &mut self.phase {
            NotePhase::Open { note, editor, .. } => {
                *note = target;
                let dir = note.path.parent().map(Path::to_path_buf);
                let (title, filename) = note_meta(note);
                editor.update(cx, |editor, cx| {
                    editor.set_note_meta(title, filename);
                    editor.set_base_dir(dir, cx);
                });
            }
            NotePhase::OpenBoard { note, canvas, .. } => {
                *note = target.clone();
                canvas.update(cx, |view, cx| view.set_board_path(target.path, cx));
            }
            _ => {}
        }
    }

    pub(super) fn load(note: Note, vault: Vault, cx: &mut Context<Workspace>) -> Self {
        let target = Rc::new(note);
        let request = target.clone();
        let task = cx.spawn(async move |this, cx| {
            let target = (*request).clone();
            if target.is_board() {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = vault.read_bytes(&target).map_err(|e| e.to_string())?;
                        let hash = diana_core::content_hash(&bytes);
                        let text = std::str::from_utf8(&bytes)
                            .map_err(|e| format!("{}: {e}", target.title))?;
                        let doc = diana_core::canvas::from_svg(text)
                            .map_err(|e| format!("{}: {e}", target.title))?;
                        Ok::<_, String>((doc, hash))
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if !matches!(&this.session.phase, NotePhase::Loading { target, .. } if Rc::ptr_eq(target, &request)) {
                        return;
                    }
                    let note = (*request).clone();
                    match result {
                        Ok((doc, disk_hash)) => {
                            this.open_board_session(note, doc, disk_hash, cx);
                            this.status = None;
                        }
                        Err(error) => {
                            this.session.phase = NotePhase::Failed(note);
                            this.status =
                                Some(message("board_load_failed", &[("error", &error)]).into());
                        }
                    }
                    cx.notify();
                })
                .ok();
            } else {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        vault.read_bytes(&target).map(|bytes| {
                            let op = diana_core::git::conflict_operation(
                                vault.root(),
                                &target.path,
                                &bytes,
                            );
                            (bytes, op)
                        })
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if !matches!(&this.session.phase, NotePhase::Loading { target, .. } if Rc::ptr_eq(target, &request)) {
                        return;
                    }
                    let note = (*request).clone();
                    let loaded = result
                        .map_err(|error| error.to_string())
                        .and_then(|(bytes, op)| {
                            Document::from_bytes(&bytes)
                                .map(|doc| (doc, op))
                                .map_err(|error| format!("{}: {error}", note.title))
                        });
                    match loaded {
                        Ok((doc, op)) => {
                            this.open_editor(note, doc, op, cx);
                            this.status = None;
                        }
                        Err(error) => {
                            this.session.phase = NotePhase::Failed(note);
                            this.status = Some(error.into());
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        });
        Self {
            phase: NotePhase::Loading {
                target,
                _task: task,
            },
            ..Self::default()
        }
    }

    pub(super) fn attach(
        &mut self,
        note: Note,
        editor: Entity<Editor>,
        subscription: Subscription,
    ) {
        self.phase = NotePhase::Open {
            note,
            editor,
            _subscription: subscription,
        };
    }

    pub(super) fn attach_board(
        &mut self,
        note: Note,
        canvas: Entity<CanvasView>,
        disk_hash: u64,
        subscription: Subscription,
    ) {
        self.phase = NotePhase::OpenBoard {
            note,
            canvas,
            disk_hash,
            _subscription: subscription,
        };
    }

    pub(super) fn attach_folder(
        &mut self,
        path: PathBuf,
        view: Entity<FolderView>,
        subscription: Subscription,
    ) {
        self.phase = NotePhase::OpenFolder {
            path,
            view,
            _subscription: subscription,
        };
    }
}
