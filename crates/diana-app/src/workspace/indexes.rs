use super::*;
use diana_core::{link::Backlink, tags::TagIndex};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct IndexState {
    tag_index: TagIndex,
    backlinks: Vec<Backlink>,
    backlink_query: Option<Task<()>>,
    graph_load: Option<Task<()>>,
    tag_sync: bool,
    tag_files: BTreeSet<PathBuf>,
    tag_task: Option<Task<()>>,
}

impl IndexState {
    pub(super) fn tag_index(&self) -> &TagIndex {
        &self.tag_index
    }

    pub(super) fn backlinks(&self) -> &[Backlink] {
        &self.backlinks
    }

    pub(super) fn clear_backlinks(&mut self) {
        self.backlinks.clear();
        self.backlink_query = None;
    }

    fn next_batch(&mut self) -> Option<(bool, Vec<PathBuf>)> {
        let sync = std::mem::take(&mut self.tag_sync);
        let files = std::mem::take(&mut self.tag_files);
        if !sync && files.is_empty() {
            self.tag_task = None;
            return None;
        }
        Some((sync, files.into_iter().collect()))
    }
}

impl Workspace {
    pub(super) fn toggle_graph(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.indexes.graph_load.take().is_some() {
            return;
        }
        if self.overlays.graph.take().is_some() {
            self.focus_editor_or_root(window, cx);
            cx.notify();
            return;
        }
        let (Some(vault), Some(db)) = (self.vault.as_ref(), self.db.clone()) else {
            return;
        };
        let root = vault.root().to_path_buf();
        let notes = self
            .tree
            .as_ref()
            .map(Folder::all_notes)
            .unwrap_or_default();
        let current = self.editor_note.as_ref().map(|n| n.path.clone());
        let live_text = self
            .editor
            .as_ref()
            .map(|editor| editor.read(cx).doc().text().to_owned());
        self.indexes.graph_load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut index = db.link_graph_snapshot(&notes)?;
                    if let (Some(path), Some(text)) = (&current, live_text) {
                        index.set(&root, path.clone(), &text);
                    }
                    Ok::<_, diana_core::DbError>((index, notes, current))
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.indexes.graph_load = None;
                match result {
                    Ok((index, notes, current)) => {
                        this.open_graph(index, notes, current, window, cx)
                    }
                    Err(e) => {
                        this.status = Some(e.to_string().into());
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }

    fn open_graph(
        &mut self,
        index: diana_core::link::LinkIndex,
        notes: Vec<Note>,
        current: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| crate::graph_view::GraphView::new(index, notes, current, cx));
        view.read(cx).focus_handle(cx).focus(window, cx);
        let sub = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            crate::graph_view::GraphEvent::OpenNote(path) => {
                this.overlays.graph = None;
                this.restore_note(path, cx);
                cx.notify();
            }
            crate::graph_view::GraphEvent::Close => {
                this.overlays.graph = None;
                this.focus_editor_or_root(window, cx);
                cx.notify();
            }
        });
        self.overlays.graph = Some(OpenGraph { view, _sub: sub });
        cx.notify();
    }

    pub(super) fn render_graph(&self) -> Option<impl IntoElement + use<>> {
        self.overlays.graph.as_ref().map(|g| g.view.clone())
    }

    /// Brings the tag index in line with the notes in the tree: the notes it has not read yet are
    /// read (off the UI thread), the ones that are gone are forgotten.
    pub(super) fn refresh_tag_index(&mut self, cx: &mut Context<Self>) {
        self.queue_tags(true, Vec::new(), cx);
    }

    /// Reads the notes at `paths` again for the tag index (they were saved or changed outside).
    pub(super) fn refresh_tags_of(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.queue_tags(false, paths, cx);
    }

    pub(super) fn refresh_backlinks(&mut self, cx: &mut Context<Self>) {
        let (Some(db), Some(note)) = (self.db.clone(), self.editor_note.as_ref()) else {
            return;
        };
        let path = note.path.clone();
        self.indexes.backlink_query = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { db.backlinks_for(&path) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(entries) => this.indexes.backlinks = entries,
                    Err(error) => this.status = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Asks for the tag index to be brought up to date: `sync` lists the tree's notes again,
    /// `files` are read again. One background task does the work, in batches, so two requests
    /// never overwrite each other's result.
    fn queue_tags(&mut self, sync: bool, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.indexes.tag_sync |= sync;
        self.indexes.tag_files.extend(files);
        if self.indexes.tag_task.is_some() {
            return;
        }
        self.indexes.tag_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let work = this.update(cx, |this, _| {
                    let (sync, files) = this.indexes.next_batch()?;
                    let notes = sync
                        .then(|| this.tree.as_ref().map(Folder::all_notes))
                        .flatten();
                    let root = this.vault.as_ref().map(|v| v.root().to_path_buf());
                    Some((
                        this.indexes.tag_index.clone(),
                        this.db.clone(),
                        root,
                        notes,
                        files,
                    ))
                });
                let Ok(Some((mut index, db, root, notes, files))) = work else {
                    break;
                };
                let (index, link_result) = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(notes) = &notes {
                            index.sync(notes);
                        }
                        for file in &files {
                            index.refresh_file(file);
                        }
                        let link_result = (|| {
                            if let Some(db) = db {
                                if let Some(notes) = notes {
                                    db.sync_note_links(&notes)?;
                                }
                                db.refresh_note_links(&files)?;
                            }
                            Ok::<_, diana_core::DbError>(())
                        })();
                        (index, link_result)
                    })
                    .await;
                let applied = this.update(cx, |this, cx| {
                    if this.vault.as_ref().map(Vault::root) != root.as_deref() {
                        return;
                    }
                    this.indexes.tag_index = index;
                    if let Err(error) = link_result {
                        this.status = Some(error.to_string().into());
                    }
                    this.refresh_backlinks(cx);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        }));
    }
}
