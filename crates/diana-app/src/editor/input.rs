//! Text input from the platform: typing and input-method composition (IME). The platform
//! speaks UTF-16 offsets; the document speaks bytes.

use std::{ops::Range, time::Instant};

use diana_core::{Selection, motion};
use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point};

use super::{Editor, EditorEvent, TypeSoundKind};

impl Editor {
    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let text = self.doc.text();
        motion::byte_from_utf16(text, r.start)..motion::byte_from_utf16(text, r.end)
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let text = self.doc.text();
        motion::utf16_from_byte(text, r.start)..motion::utf16_from_byte(text, r.end)
    }

    /// The range a platform call targets: the one it names, else the composition, else the
    /// selection.
    fn target_range(&self, given: Option<&Range<usize>>) -> Range<usize> {
        given
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.doc.selection().range())
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.doc.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.doc.selection();
        Some(UTF16Selection {
            range: self.range_to_utf16(&selection.range()),
            reversed: selection.reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.unmark();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // typing from a picture starts on a new line below it
        self.open_line_below_picture();
        self.ensure_body_line_after_front_matter();
        let mut range = self.target_range(range_utf16.as_ref());
        let composing = self.marked_range.is_some();
        // a `|` typed in a table cell is text, not a new column: it is written escaped
        let new_text = if new_text == "|" && !composing && self.in_table_cell() {
            "\\|"
        } else {
            new_text
        };
        let (new_text, _) = self.prepare_callout_input(&mut range, new_text);
        if !composing && range == self.doc.selection().range() {
            let now = Instant::now();
            if let Some(edit) =
                diana_core::typing::wrap_selection(self.doc.text(), range.clone(), &new_text)
            {
                self.doc.apply_edit(edit, now);
                self.marked_range = None;
                self.changed(cx);
                cx.emit(EditorEvent::TypeSound(TypeSoundKind::Key));
                return;
            }
            if self.live {
                let spans = self.spans().unwrap_or_default();
                if let Some(edit) = diana_core::typing::cjk_trigger(
                    self.doc.text(),
                    &spans,
                    range.clone(),
                    &new_text,
                ) {
                    let sound = if new_text == " " {
                        TypeSoundKind::Space
                    } else {
                        TypeSoundKind::Key
                    };
                    self.doc.apply_edit(edit, now);
                    self.marked_range = None;
                    self.changed(cx);
                    cx.emit(EditorEvent::TypeSound(sound));
                    return;
                }
            }
        }
        let was_caret = range.is_empty();
        let now = Instant::now();
        if composing {
            // committing a composition belongs to the undo step it opened
            self.doc.replace_marked(range, &new_text, now, false);
        } else if range == self.doc.selection().range() {
            self.doc.insert(&new_text, now);
        } else {
            self.doc
                .replace(range, &new_text, diana_core::EditKind::Other, now);
        }
        self.marked_range = None;
        if (was_caret || composing)
            && diana_core::quick_insert::is_closing_brace_str(&new_text)
            && cx
                .try_global::<super::QuickInsert>()
                .is_none_or(|q| q.0.enabled)
        {
            let spans = diana_core::markdown::parse(self.doc.text());
            let qctx = self.quick_insert_context(cx);
            if let Some(edit) = diana_core::quick_insert::try_expand_at(
                self.doc.text(),
                &spans,
                self.doc.selection().head,
                &qctx,
            ) {
                // Separate undo step (EditKind::Other): one Ctrl+Z restores the literal `{token}`.
                self.doc.apply_edit(edit, now);
            }
        }
        if !new_text.is_empty() {
            self.record_auto_space_line();
        }
        self.changed(cx);
        if !new_text.is_empty() {
            let sound = if composing || new_text == " " {
                TypeSoundKind::Space
            } else {
                TypeSoundKind::Key
            };
            cx.emit(EditorEvent::TypeSound(sound));
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_marked = self
            .marked_range
            .as_ref()
            .and_then(|r| self.doc.text().get(r.clone()))
            .map(str::to_owned);
        // typing from a picture starts on a new line below it
        self.open_line_below_picture();
        self.ensure_body_line_after_front_matter();
        let mut range = self.target_range(range_utf16.as_ref());
        let (new_text, separator) = self.prepare_callout_input(&mut range, new_text);
        let first = self.marked_range.is_none();
        let start = range.start + separator;
        self.doc
            .replace_marked(range, &new_text, Instant::now(), first);
        let end = self.doc.selection().head;
        self.marked_range = (end > start).then_some(start..end);
        if let Some(r) = new_selected_range_utf16 {
            let marked_text = &self.doc.text()[start..end];
            self.doc.set_selection(Selection {
                anchor: start + motion::byte_from_utf16(marked_text, r.start),
                head: start + motion::byte_from_utf16(marked_text, r.end),
            });
        }
        self.changed(cx);
        let old_str = prev_marked.as_deref().unwrap_or("");
        let new_str = self
            .marked_range
            .as_ref()
            .and_then(|r| self.doc.text().get(r.clone()))
            .unwrap_or("");
        if new_str != old_str {
            let sound = if new_str.len() < old_str.len() {
                TypeSoundKind::Backspace
            } else {
                TypeSoundKind::Key
            };
            cx.emit(EditorEvent::TypeSound(sound));
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (a, b) = (
            layout.position_for_index(range.start),
            layout.position_for_index(range.end),
        );
        let origin = bounds.origin;
        Some(Bounds::from_corners(
            point(origin.x + a.x, origin.y + a.y),
            point(
                origin.x + b.x,
                origin.y + b.y + layout.line_height_at(range.start),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let layout = self.layout.as_ref()?;
        bounds.localize(&pt)?;
        let byte = layout.index_for_position(pt - bounds.origin);
        Some(motion::utf16_from_byte(self.doc.text(), byte))
    }
}
