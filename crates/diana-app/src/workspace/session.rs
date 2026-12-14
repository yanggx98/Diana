use super::*;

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
}

pub(super) struct NoteSession {
    phase: NotePhase,
    pub(super) scroll: ScrollHandle,
    pub(super) save: SaveState,
    pub(super) save_timer: Option<Task<()>>,
    pub(super) pending_select: Option<Note>,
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
            NotePhase::Closed => None,
            NotePhase::Loading { target, .. } => Some(target),
            NotePhase::Failed(note) | NotePhase::Open { note, .. } => Some(note),
        }
    }

    pub(super) fn loaded(&self) -> Option<(&Note, &Entity<Editor>)> {
        match &self.phase {
            NotePhase::Open { note, editor, .. } => Some((note, editor)),
            _ => None,
        }
    }

    pub(super) fn snapshot(&self) -> Option<(Note, Entity<Editor>)> {
        self.loaded()
            .map(|(note, editor)| (note.clone(), editor.clone()))
    }

    pub(super) fn note(&self) -> Option<&Note> {
        self.loaded().map(|(note, _)| note)
    }

    pub(super) fn editor(&self) -> Option<&Entity<Editor>> {
        self.loaded().map(|(_, editor)| editor)
    }

    pub(super) fn relocate(&mut self, target: Note, cx: &mut Context<Workspace>) {
        if let NotePhase::Open { note, editor, .. } = &mut self.phase {
            *note = target;
            let dir = note.path.parent().map(Path::to_path_buf);
            editor.update(cx, |editor, cx| editor.set_base_dir(dir, cx));
        }
    }

    pub(super) fn load(note: Note, vault: Vault, cx: &mut Context<Workspace>) -> Self {
        let target = Rc::new(note);
        let request = target.clone();
        let task = cx.spawn(async move |this, cx| {
            let target = (*request).clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    vault.read_bytes(&target).map(|bytes| {
                        let op =
                            diana_core::git::conflict_operation(vault.root(), &target.path, &bytes);
                        (bytes, op)
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                if !matches!(&this.session.phase, NotePhase::Loading { target, .. } if Rc::ptr_eq(target, &request)) {
                    return;
                }
                let note = (*request).clone();
                let loaded = result.map_err(|error| error.to_string()).and_then(|(bytes, op)| {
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
}
