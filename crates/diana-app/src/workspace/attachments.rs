use super::*;

impl Workspace {
    /// Images or attachments were pasted or dropped on the open note: store them in the `assets`
    /// folder next to it (off the UI thread) and insert their Markdown at the caret.
    pub(super) fn on_images(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let sources = editor.update(cx, |e, _| e.take_images());
        self.store_and_insert_attachments(sources, cx);
    }

    fn store_and_insert_attachments(
        &mut self,
        sources: Vec<attachment::ImageSource>,
        cx: &mut Context<Self>,
    ) {
        let (Some(editor), Some(note), Some(vault)) = (
            self.editor.clone(),
            self.editor_note.clone(),
            self.vault.clone(),
        ) else {
            return;
        };
        let Some(dir) = note.path.parent().map(Path::to_path_buf) else {
            return;
        };
        if sources.is_empty() {
            return;
        }
        let root = vault.root().to_path_buf();
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { attachment::store_all(&root, &dir, &sources) })
                .await;
            this.update(cx, |this, cx| {
                let mut lines = Vec::new();
                let mut problems = Vec::new();
                for result in results {
                    match result {
                        Ok(stored) => lines.push(stored.markdown()),
                        Err(e) => problems.push(e.to_string()),
                    }
                }
                if !lines.is_empty() {
                    if this.editor.as_ref() == Some(&editor) {
                        editor.update(cx, |e, cx| e.insert_attachments(&lines, cx));
                    } else {
                        problems.push(tr("note_closed_before_insert").to_owned());
                    }
                }
                if !problems.is_empty() {
                    this.status = Some(problems.join("; ").into());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens a file picker to copy one or more attachments into `assets/` and insert links at
    /// the caret (`![alt](...)` for images, `[name](...)` for other files).
    pub(super) fn pick_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            self.status = Some(tr("drop_open_note").into());
            cx.notify();
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("attach_file").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let sources: Vec<_> = paths
                .into_iter()
                .filter(|p| !p.is_dir())
                .map(attachment::ImageSource::File)
                .collect();
            if sources.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                this.store_and_insert_attachments(sources, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Files were dropped on the note area. Regular files are copied into `assets/` next to the
    /// note and linked at the drop position; directories are refused with a message.
    pub(super) fn on_files_dropped(
        &mut self,
        files: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let regular = files.paths().iter().filter(|p| !p.is_dir()).count();
        let Some(editor) = self.editor.clone().filter(|_| regular > 0) else {
            self.status = Some(if self.editor.is_none() {
                tr("drop_open_note").into()
            } else {
                tr("drop_types").into()
            });
            cx.notify();
            return;
        };
        editor.update(cx, |e, cx| e.drop_files(files, window, cx));
    }
}
