use super::*;
use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths};

/// How long a code block's copy button shows its tick.
pub(super) const COPIED_TICK: Duration = Duration::from_millis(1500);

/// The images on the clipboard: pictures it holds, and image files that were copied.
fn clipboard_images(item: &ClipboardItem) -> Vec<diana_core::attachment::ImageSource> {
    use diana_core::attachment::{ImageSource, image_extension};
    let mut out = Vec::new();
    for entry in item.entries() {
        match entry {
            ClipboardEntry::Image(image) => out.push(ImageSource::Bytes {
                extension: image.format.extension().to_owned(),
                bytes: image.bytes.clone(),
            }),
            ClipboardEntry::ExternalPaths(paths) => out.extend(
                paths
                    .paths()
                    .iter()
                    .filter(|p| image_extension(p).is_some())
                    .map(|p| ImageSource::File(p.clone())),
            ),
            ClipboardEntry::String(_) => {}
        }
    }
    out
}

impl Editor {
    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.doc.selection().range();
        if !range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.doc.text()[range].to_owned()));
        }
    }

    pub(super) fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.doc.selection().range();
        if range.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.doc.text()[range.clone()].to_owned(),
        ));
        self.edit(cx, |d, now| {
            d.replace(range, "", diana_core::EditKind::Other, now)
        });
    }

    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_inner(true, cx);
    }

    pub(super) fn paste_plain(&mut self, _: &PastePlain, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_inner(false, cx);
    }

    fn paste_inner(&mut self, smart: bool, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        // text wins: a browser copies the picture next to the words it copied
        if let Some(text) = item.text() {
            let mut range = self.doc.selection().range();
            if smart {
                let spans = self
                    .spans()
                    .unwrap_or_else(|| Rc::new(markdown::parse(self.doc.text())));
                if let Some(edit) =
                    diana_core::typing::smart_paste(self.doc.text(), &spans, range.clone(), &text)
                {
                    self.edit(cx, |d, now| d.apply_edit(edit, now));
                    return;
                }
            }
            let (text, _) = self.prepare_callout_input(&mut range, &text);
            self.edit(cx, |d, now| {
                d.replace(range, &text, diana_core::EditKind::Other, now)
            });
            return;
        }
        let images = clipboard_images(&item);
        if !images.is_empty() {
            self.request_images(images, cx);
        }
    }

    /// Tells the owner that `images` came in (see [`EditorEvent::Images`]).
    pub(crate) fn request_images(
        &mut self,
        images: Vec<diana_core::attachment::ImageSource>,
        cx: &mut Context<Self>,
    ) {
        self.incoming_images = images;
        cx.emit(EditorEvent::Images);
    }

    /// The images that were just pasted or dropped (see [`EditorEvent::Images`]).
    pub fn take_images(&mut self) -> Vec<diana_core::attachment::ImageSource> {
        std::mem::take(&mut self.incoming_images)
    }

    /// Files were dropped on the note (the owner receives the drop over the whole note area,
    /// see `Workspace::on_files_dropped`): the caret goes where they were let go, and the owner
    /// is asked to store them. Directories are left alone.
    pub(crate) fn drop_files(
        &mut self,
        files: &ExternalPaths,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let sources: Vec<_> = files
            .paths()
            .iter()
            .filter(|p| !p.is_dir())
            .map(|p| diana_core::attachment::ImageSource::File(p.clone()))
            .collect();
        if sources.is_empty() {
            return;
        }
        let index = self.index_for_mouse(window.mouse_position());
        self.doc.set_selection(Selection::caret(index));
        self.moved(cx);
        self.request_images(sources, cx);
    }

    /// Inserts stored attachment Markdown lines (`![alt](...)` or `[name](...)`) as one undo step
    /// and triggers a block creation animation when standalone image line(s) are inserted.
    pub fn insert_attachments(&mut self, lines: &[String], cx: &mut Context<Self>) -> bool {
        if self.marked_range.is_some() || lines.is_empty() {
            return false;
        }
        let joined = lines.join("\n");
        if joined.is_empty() {
            return false;
        }
        let prev_total = self.layout.as_ref().map(|l| l.total_height);
        let caret_before = self.doc.selection().range().start;
        let old_line_h = self
            .layout
            .as_ref()
            .and_then(|l| l.line_for_index(caret_before).map(|i| l.lines[i].height))
            .unwrap_or(px(28.0));
        if !self.insert_text(&joined, cx) {
            return false;
        }
        if self.live && lines.iter().any(|l| l.trim_start().starts_with("![")) {
            let doc_text = self.doc.text();
            let caret_after = self.doc.selection().head;
            let start_approx = caret_after.saturating_sub(joined.len());
            let mut safe = start_approx.min(doc_text.len());
            while !doc_text.is_char_boundary(safe) {
                safe -= 1;
            }
            let line_range = motion::line_range(doc_text, safe);
            if doc_text[line_range.clone()].trim().starts_with("![") {
                let style = cx
                    .try_global::<BlockAnim>()
                    .map_or_else(BlockAnimStyle::default, |b| b.0);
                self.anim.borrow_mut().block_spawn = block_anim::BlockSpawn::new(
                    line_range.start,
                    block_anim::SpawnKind::Image {
                        line_count: lines.len(),
                        decoded_seen: false,
                    },
                    prev_total,
                    old_line_h,
                    style,
                );
            }
        }
        true
    }

    pub(crate) fn copy_code_at(
        &mut self,
        at: Point<Pixels>,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(layout) = self.layout.as_ref() else {
            return false;
        };
        let Some(code_box) = layout
            .code_boxes
            .iter()
            .find(|box_| layout.copy_button_bounds(box_, width).contains(&at))
        else {
            return false;
        };
        let Some(code) = layout.code_text(self.doc.text(), code_box) else {
            return false;
        };
        let first = code_box.first;
        cx.write_to_clipboard(ClipboardItem::new_string(code));
        let stamp = Instant::now();
        self.copied_code = Some((first, stamp));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_TICK).await;
            this.update(cx, |editor, cx| {
                // a later copy has its own timer
                if editor.copied_code.is_some_and(|(_, at)| at == stamp) {
                    editor.copied_code = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn copy_card_url(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(card) = self.card_at_offset(start) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(card.data.url));
        let stamp = Instant::now();
        self.copied_card = Some((start, stamp));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_TICK).await;
            this.update(cx, |editor, cx| {
                if editor.copied_card.is_some_and(|(_, at)| at == stamp) {
                    editor.copied_card = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}
