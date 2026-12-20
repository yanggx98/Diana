use super::*;

impl Editor {
    /// The picture or rendered diagram drawn at `at` (editor coordinates), as it would be shown
    fn enlarged_for_line(&self, line: &layout::LineLayout) -> Option<Enlarged> {
        if line.diagram_start.is_some() {
            let slot = line.image.as_ref()?;
            let natural = slot.data.size(0);
            return Some(Enlarged {
                data: slot.data.clone(),
                size: (natural.width.0 as f32, natural.height.0 as f32),
                alt: String::new(),
                surface: true,
            });
        }
        let image = line.display.as_ref()?.block.image.as_ref()?;
        let image::ImageState::Ready {
            data,
            size,
            is_svg,
            editable_canvas,
        } = self.images.borrow().get(&image.source).cloned()?
        else {
            return None;
        };
        Some(Enlarged {
            data,
            size,
            alt: image.alt.clone(),
            surface: is_svg || editable_canvas,
        })
    }

    /// The decoded picture or diagram under `at` (editor coordinates), ready to be shown
    /// larger.
    pub(crate) fn picture_at_local(&self, at: Point<Pixels>) -> Option<Enlarged> {
        let layout = self.layout.as_ref()?;
        let line = &layout.lines[layout.image_at(at)?];
        self.enlarged_for_line(line)
    }

    /// All currently laid-out images and diagrams in the open note, in document order, for
    /// next/previous navigation inside the lightbox.
    pub fn enlarged_gallery(&self) -> Vec<Enlarged> {
        let Some(layout) = self.layout.as_ref() else {
            return Vec::new();
        };
        layout
            .lines
            .iter()
            .filter_map(|line| self.enlarged_for_line(line))
            .collect()
    }

    /// A double click at `position` (window coordinates) on a drawn picture: asks the owner to
    /// show it larger. Returns whether there was one.
    pub(super) fn enlarge_picture_at(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bounds) = self.last_bounds else {
            return false;
        };
        self.enlarge_picture_at_local(position - bounds.origin, cx)
    }

    /// [`Editor::enlarge_picture_at`] for a point in editor coordinates.
    pub(crate) fn enlarge_picture_at_local(
        &mut self,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picture) = self.picture_at_local(at) else {
            return false;
        };
        self.enlarged = Some(picture);
        cx.emit(EditorEvent::ImageClick);
        true
    }

    // ---- a picture on its own line -----------------------------------------------------
    //
    // Such a line is shown as the picture, never as Markdown, so the caret cannot be seen on it:
    // it stands for "the picture is selected" (drawn with a ring). The keys then act on the
    // picture as a whole, and text typed there starts on a new line below it.

    /// The source range of the picture or rendered diagram/math block the caret is on (Live mode,
    /// no selection).
    pub(super) fn picture_line(&self) -> Option<Range<usize>> {
        let selection = self.doc.selection();
        if !self.live || !selection.is_empty() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        if let Some(range) = layout.rendered_diagram_range(selection.head) {
            return Some(range);
        }
        let line = &layout.lines[layout.picture_line_index(selection.head)?];
        Some(line.start..line.start + line.len)
    }

    /// Puts the caret at the start of the picture's line when it is on one (a click can land
    /// anywhere in the hidden Markdown).
    pub(super) fn snap_to_picture(&mut self) {
        if let Some(line) = self.picture_line() {
            self.doc.set_selection(Selection::caret(line.start));
        }
    }

    /// Backspace or Delete on a picture: the whole picture goes, the (empty) line stays.
    pub(super) fn delete_picture(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(line) = self.picture_line() else {
            return false;
        };
        let pending_delete = self.capture_block_delete_range(line.start, line.end, true, cx);
        self.marked_range = None;
        self.doc.replace(
            line.clone(),
            "",
            diana_core::EditKind::Other,
            Instant::now(),
        );
        self.doc.set_selection(Selection::caret(line.start));
        self.changed(cx);
        self.install_block_delete(pending_delete);
        true
    }

    /// Opens a new line below the picture the caret is on and moves the caret there (so that
    /// what is typed or pasted does not land in the hidden Markdown). Returns whether it did.
    pub(crate) fn open_line_below_picture(&mut self) -> bool {
        let Some(line) = self.picture_line() else {
            return false;
        };
        self.marked_range = None;
        self.doc.replace(
            line.end..line.end,
            "\n",
            diana_core::EditKind::Other,
            Instant::now(),
        );
        self.doc.set_selection(Selection::caret(line.end + 1));
        true
    }

    /// The middle of the first picture that is drawn, in editor coordinates (for tests of
    /// whoever hosts the editor).
    #[cfg(test)]
    pub(crate) fn picture_middle_for_test(&self) -> Option<Point<Pixels>> {
        let layout = self.layout.as_ref()?;
        layout.lines.iter().find_map(|line| {
            let slot = line.image.as_ref()?;
            Some(point(
                line.x + px(image::INSET) + slot.width * 0.5,
                line.y + line.pad_top + slot.height * 0.5,
            ))
        })
    }

    /// The picture that was just clicked (see [`EditorEvent::ImageClick`]).
    pub fn take_enlarged(&mut self) -> Option<Enlarged> {
        self.enlarged.take()
    }

    /// Loads local `.svg` files off the UI thread, detecting Diana canvas metadata and
    /// rasterizing via GPUI's `SvgRenderer` at `scale` so updated drawings refresh immediately
    /// without stale asset-cache entries.
    pub(super) fn queue_svg_images(
        &mut self,
        loads: Vec<(String, std::path::PathBuf, u64)>,
        scale: f32,
        dark: bool,
        stroke_feel: diana_core::canvas::StrokeFeel,
        stroke_brush: diana_core::canvas::StrokeBrush,
        cx: &mut Context<Self>,
    ) {
        let render_scale = scale.max(1.0);
        for (source, path, generation) in loads {
            let svg_renderer = cx.svg_renderer();
            let task = cx.background_executor().spawn(async move {
                let bytes = std::fs::read(&path).ok()?;
                let text = std::str::from_utf8(&bytes).ok();
                let editable_canvas = text.is_some_and(diana_core::canvas::svg::is_canvas_svg);
                // Re-render editable Diana canvases for the active light/dark theme, global
                // stroke feel, and brush tip so embedded drawings reflect style changes immediately.
                let themed_svg = if editable_canvas {
                    text.and_then(|s| diana_core::canvas::svg::from_svg(s).ok())
                        .and_then(|doc| {
                            diana_core::canvas::svg::to_svg_with_style(
                                &doc,
                                stroke_feel,
                                stroke_brush,
                                dark,
                            )
                            .ok()
                        })
                } else {
                    None
                };
                let render_bytes = themed_svg
                    .as_deref()
                    .map_or(bytes.as_slice(), str::as_bytes);
                let data = svg_renderer
                    .render_single_frame(render_bytes, render_scale)
                    .ok()?;
                let natural = data.size(0);
                let size = (
                    natural.width.0 as f32 / render_scale,
                    natural.height.0 as f32 / render_scale,
                );
                Some((data, size, editable_canvas))
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |editor, cx| {
                    let state = match result {
                        Some((data, size, editable_canvas)) => image::ImageState::Ready {
                            data,
                            size,
                            is_svg: true,
                            editable_canvas,
                        },
                        None => image::ImageState::Failed,
                    };
                    if editor
                        .images
                        .borrow_mut()
                        .finish_svg_load(&source, generation, state)
                    {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Drops any cached image matching `target` (either a Markdown source string such as
    /// `"assets/Drawing%201.svg"` or a resolved filesystem path) from the editor's image store
    /// and GPUI's asset cache so the next paint re-reads it from disk without touching the note.
    pub fn invalidate_image(
        &mut self,
        target: impl AsRef<std::path::Path>,
        cx: &mut Context<Self>,
    ) {
        let target = target.as_ref();
        let paths = {
            let mut store = self.images.borrow_mut();
            let before = store.revision;
            let paths = store.invalidate(target);
            if store.revision == before {
                store.revision += 1;
            }
            paths
        };
        if paths.is_empty() && target.is_absolute() {
            let resource = gpui::Resource::Path(std::sync::Arc::from(target));
            cx.remove_asset::<gpui::ImageAssetLoader>(&resource);
        } else {
            for path in paths {
                let resource = gpui::Resource::Path(std::sync::Arc::from(path.as_path()));
                cx.remove_asset::<gpui::ImageAssetLoader>(&resource);
            }
        }
        self.version += 1;
        cx.notify();
    }

    /// If `line` displays a decoded local Diana canvas SVG, returns its resolved path on disk.
    pub(super) fn editable_canvas_path_for_line(
        &self,
        line: &layout::LineLayout,
    ) -> Option<std::path::PathBuf> {
        if line.diagram_start.is_some() || line.image.is_none() {
            return None;
        }
        let img = line.display.as_ref()?.block.image.as_ref()?;
        let store = self.images.borrow();
        if !store.editable_canvas(&img.source) {
            return None;
        }
        let base = store.base_dir.as_deref()?;
        image::resolve(base, &img.source)
    }

    /// If the top-level block at `block_index` is an editable Diana canvas SVG picture, returns
    /// its resolved path on disk (for the block context menu).
    pub fn editable_canvas_for_block(&self, block_index: usize) -> Option<std::path::PathBuf> {
        let blocks = self.blocks()?;
        let block = blocks.get(block_index)?;
        let layout = self.layout.as_ref()?;
        let line_idx = layout.line_for_index(block.range.start)?;
        self.editable_canvas_path_for_line(layout.lines.get(line_idx)?)
    }

    /// Requests opening the lightbox for the image block at `block_index`, if decoded.
    pub fn enlarge_block(&mut self, block_index: usize, cx: &mut Context<Self>) -> bool {
        let Some(picture) = (|| {
            let blocks = self.blocks()?;
            let block = blocks.get(block_index)?;
            let layout = self.layout.as_ref()?;
            let line_idx = layout.line_for_index(block.range.start)?;
            self.enlarged_for_line(layout.lines.get(line_idx)?)
        })() else {
            return false;
        };
        self.enlarged = Some(picture);
        cx.emit(EditorEvent::ImageClick);
        true
    }

    /// Records the editable canvas path requested by the user and notifies the host.
    pub(crate) fn request_edit_drawing(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.pending_edit_drawing = Some(path);
        cx.emit(EditorEvent::EditDrawing);
    }

    /// The editable canvas SVG path whose "Edit" button was clicked (see
    /// [`EditorEvent::EditDrawing`]).
    pub fn take_edit_drawing(&mut self) -> Option<std::path::PathBuf> {
        self.pending_edit_drawing.take()
    }
}
