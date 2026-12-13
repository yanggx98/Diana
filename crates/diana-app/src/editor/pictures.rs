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
        let image::ImageState::Ready { data, size } =
            self.images.borrow().get(&image.source).cloned()?
        else {
            return None;
        };
        Some(Enlarged {
            data,
            size,
            alt: image.alt.clone(),
            surface: false,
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
}
