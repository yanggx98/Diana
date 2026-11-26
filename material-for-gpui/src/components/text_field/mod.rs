//! Material 3 text field (filled / outlined / search), built on GPUI's `EntityInputHandler`.
//!
//! ```ignore
//! let field = cx.new(|cx| TextField::new(window, cx).label("Name").outlined());
//! cx.subscribe(&field, |_, _, ev: &TextFieldEvent, _| { ... }).detach();
//! div().child(field.clone())
//! ```
//!
//! Beyond plain editing it supports multi-line text areas (`.multiline()` / `.rows(n)`), password
//! masking with a show/hide toggle, undo / redo, leading and trailing icons, a character counter
//! (`.max_length(n)`), a blinking caret, and horizontal / vertical scrolling for long text.

mod element;
mod model;
mod render;

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, Context, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    KeyBinding, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollWheelEvent,
    SharedString, UTF16Selection, Window, actions, point,
};
use unicode_segmentation::UnicodeSegmentation;

use self::element::TextLayout;
use self::model::{
    EditKind, History, Snapshot, char_count, fit_to_limit, from_display_index, line_range, masked,
    normalize_newlines, single_line, to_display_index,
};
use super::icon::IconName;

actions!(
    material_text_field,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        Paste,
        Cut,
        Copy,
        Enter,
        Submit,
        Undo,
        Redo,
    ]
);

const CONTEXT: &str = "MaterialTextField";
const BLINK: Duration = Duration::from_millis(530);

/// Registers the keybindings used by [`TextField`]. Called by [`crate::init`].
pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("secondary-a", SelectAll, c),
        KeyBinding::new("secondary-v", Paste, c),
        KeyBinding::new("secondary-c", Copy, c),
        KeyBinding::new("secondary-x", Cut, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("secondary-home", DocStart, c),
        KeyBinding::new("secondary-end", DocEnd, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("secondary-enter", Submit, c),
        KeyBinding::new("secondary-z", Undo, c),
        KeyBinding::new("secondary-shift-z", Redo, c),
        KeyBinding::new("secondary-y", Redo, c),
    ]);
}

#[derive(Clone, Debug)]
pub enum TextFieldEvent {
    Change(SharedString),
    /// `Enter` in a single-line field, or `Ctrl/Cmd + Enter` in a multi-line one.
    Submit,
    /// The custom trailing icon (see [`TextField::trailing_icon`]) was clicked.
    TrailingClick,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextFieldVariant {
    #[default]
    Filled,
    Outlined,
    /// Pill-shaped search bar with a leading search icon and a clear button.
    Search,
}

pub struct TextField {
    focus_handle: FocusHandle,
    content: SharedString,
    label: Option<SharedString>,
    placeholder: SharedString,
    supporting: Option<SharedString>,
    variant: TextFieldVariant,
    error: bool,
    disabled: bool,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    is_selecting: bool,
    show_placeholder: bool,
    background: Option<crate::theme::Surface>,

    multiline: bool,
    rows: usize,
    max_rows: Option<usize>,
    password: bool,
    reveal: bool,
    leading: Option<IconName>,
    trailing: Option<IconName>,
    max_length: Option<usize>,

    history: History,

    // set by the element while painting
    layout: Option<TextLayout>,
    last_bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled (positive = content moved up / left).
    scroll: Point<Pixels>,
    max_scroll: Point<Pixels>,
    /// Scroll the caret into view on the next paint (set by anything that moves it).
    reveal_caret: bool,

    blink_on: bool,
    blink_gen: u64,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextField {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        cx.on_focus(&focus_handle, window, |this, _, cx| {
            this.reset_blink(cx);
            cx.notify();
        })
        .detach();
        cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.blink_gen = this.blink_gen.wrapping_add(1); // stops the blink loop
            this.blink_on = true;
            cx.notify();
        })
        .detach();
        Self {
            focus_handle,
            content: "".into(),
            label: None,
            placeholder: "".into(),
            supporting: None,
            variant: TextFieldVariant::Filled,
            error: false,
            disabled: false,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            is_selecting: false,
            show_placeholder: true,
            background: None,
            multiline: false,
            rows: 3,
            max_rows: None,
            password: false,
            reveal: false,
            leading: None,
            trailing: None,
            max_length: None,
            history: History::default(),
            layout: None,
            last_bounds: None,
            scroll: Point::default(),
            max_scroll: Point::default(),
            reveal_caret: false,
            blink_on: true,
            blink_gen: 0,
        }
    }

    // ---- builders ----------------------------------------------------------------------

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
    pub fn placeholder(mut self, p: impl Into<SharedString>) -> Self {
        self.placeholder = p.into();
        self
    }
    pub fn supporting_text(mut self, t: impl Into<SharedString>) -> Self {
        self.supporting = Some(t.into());
        self
    }
    pub fn variant(mut self, v: TextFieldVariant) -> Self {
        self.variant = v;
        self
    }
    pub fn filled(self) -> Self {
        self.variant(TextFieldVariant::Filled)
    }
    pub fn outlined(self) -> Self {
        self.variant(TextFieldVariant::Outlined)
    }
    /// Search bar style (use `.placeholder("Search")`, no label).
    pub fn search(self) -> Self {
        self.variant(TextFieldVariant::Search)
    }
    pub fn error(mut self, e: bool) -> Self {
        self.error = e;
        self
    }
    /// The surface level behind the field. The outlined variant's floating label cuts a notch
    /// in the outline by painting that surface's color under the label, so set it when the
    /// field is not on a plain `surface` (e.g. inside a filled card:
    /// `.placed_on(Surface::ContainerHighest)`). It follows theme changes.
    pub fn placed_on(mut self, surface: crate::theme::Surface) -> Self {
        self.background = Some(surface);
        self
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    pub fn value(mut self, text: impl Into<SharedString>) -> Self {
        let text = self.sanitize(&text.into());
        let n = text.len();
        self.content = text.into();
        self.selected_range = n..n;
        self
    }
    /// A multi-line text area: `Enter` inserts a newline (`Ctrl/Cmd + Enter` submits), long
    /// lines wrap, and the field is at least [`rows`](Self::rows) lines tall.
    pub fn multiline(mut self) -> Self {
        self.multiline = true;
        self.password = false;
        self
    }
    /// Minimum height in lines (implies [`multiline`](Self::multiline)). Default 3.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows.max(1);
        self.multiline()
    }
    /// Maximum height in lines; beyond it the text scrolls. By default the field keeps growing.
    pub fn max_rows(mut self, rows: usize) -> Self {
        self.max_rows = Some(rows.max(1));
        self
    }
    /// Masks the text with bullets and adds a show / hide button. Single-line only; copy and
    /// cut are disabled while masked.
    pub fn password(mut self) -> Self {
        self.password = true;
        self.multiline = false;
        self
    }
    /// Icon inside the field, before the text.
    pub fn leading_icon(mut self, icon: IconName) -> Self {
        self.leading = Some(icon);
        self
    }
    /// Icon button after the text; clicking it emits [`TextFieldEvent::TrailingClick`].
    pub fn trailing_icon(mut self, icon: IconName) -> Self {
        self.trailing = Some(icon);
        self
    }
    /// Limits the length (in characters) and shows a `n/max` counter under the field.
    pub fn max_length(mut self, max: usize) -> Self {
        self.max_length = Some(max);
        self
    }

    // ---- runtime API (for use via `entity.update(cx, ..)`) -------------------------------

    pub fn text(&self) -> SharedString {
        self.content.clone()
    }

    /// Replaces the text. This is not undoable and clears the undo history.
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = self.sanitize(&text.into());
        let n = text.len();
        self.content = text.into();
        self.selected_range = n..n;
        self.marked_range = None;
        self.history.clear();
        self.after_change(cx);
    }

    pub fn set_error(
        &mut self,
        error: bool,
        supporting: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.error = error;
        self.supporting = supporting;
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        cx.notify();
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    // ---- helpers used by the element ---------------------------------------------------

    /// Whether the text is currently drawn as bullets.
    fn is_masked(&self) -> bool {
        self.password && !self.reveal
    }

    /// The text that is shaped and painted (bullets for a masked password).
    fn shown_text(&self) -> SharedString {
        if self.is_masked() {
            masked(&self.content).into()
        } else {
            self.content.clone()
        }
    }

    /// content byte index -> shaped-text byte index
    fn to_shaped(&self, index: usize) -> usize {
        if self.is_masked() {
            to_display_index(&self.content, index)
        } else {
            index
        }
    }

    /// shaped-text byte index -> content byte index
    fn from_shaped(&self, index: usize) -> usize {
        if self.is_masked() {
            from_display_index(&self.content, index)
        } else {
            index
        }
    }

    fn sanitize(&self, text: &str) -> String {
        if self.multiline {
            normalize_newlines(text)
        } else {
            single_line(text)
        }
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.content.to_string(),
            selection: self.selected_range.clone(),
            reversed: self.selection_reversed,
        }
    }

    // ---- change / caret bookkeeping ------------------------------------------------------

    /// Anything that moved the caret or changed the text: follow the caret, restart the blink.
    fn after_move(&mut self, cx: &mut Context<Self>) {
        self.reveal_caret = true;
        self.reset_blink(cx);
        cx.notify();
    }

    fn after_change(&mut self, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Change(self.content.clone()));
        self.after_move(cx);
    }

    /// Show the caret now and blink it every 530ms until the next move, edit or blur.
    fn reset_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_on = true;
        self.blink_gen = self.blink_gen.wrapping_add(1);
        let generation = self.blink_gen;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let alive = this.update(cx, |this, cx| {
                    if this.blink_gen != generation {
                        return false; // superseded by a newer move / edit, or blurred
                    }
                    this.blink_on = !this.blink_on;
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    // ---- editing core ------------------------------------------------------------------

    /// Replaces `range` with `new_text`: normalises newlines, enforces the length limit, records
    /// undo history (unless `record` is false) and moves the caret after the inserted text.
    fn apply_edit(
        &mut self,
        range: Range<usize>,
        new_text: &str,
        kind: EditKind,
        record: bool,
        cx: &mut Context<Self>,
    ) {
        let cleaned = self.sanitize(new_text);
        let existing = char_count(&self.content) - char_count(&self.content[range.clone()]);
        let new_text = fit_to_limit(existing, &cleaned, self.max_length).to_string();
        if range.is_empty() && new_text.is_empty() {
            return;
        }
        if record {
            self.history.record(self.snapshot(), kind, Instant::now());
        }
        self.content =
            (self.content[..range.start].to_owned() + &new_text + &self.content[range.end..])
                .into();
        let at = range.start + new_text.len();
        self.selected_range = at..at;
        self.selection_reversed = false;
        self.marked_range = None;
        self.after_change(cx);
    }

    fn restore(&mut self, snap: Snapshot, cx: &mut Context<Self>) {
        self.content = snap.text.into();
        self.selected_range = snap.selection;
        self.selection_reversed = snap.reversed;
        self.marked_range = None;
        self.after_change(cx);
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.history.undo(self.snapshot()) {
            self.restore(prev, cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.history.redo(self.snapshot()) {
            self.restore(next, cx);
        }
    }

    // ---- caret movement ----------------------------------------------------------------

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.after_move(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.after_move(cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    /// Index one visual line up (`-1`) or down (`1`) from the caret, keeping its x position.
    /// Single-line fields jump to the start / end instead.
    fn vertical_target(&self, direction: i32) -> usize {
        let at_edge = if direction < 0 { 0 } else { self.content.len() };
        if !self.multiline {
            return at_edge;
        }
        let Some(layout) = &self.layout else {
            return at_edge;
        };
        let caret = layout.position_for_index(self.to_shaped(self.cursor_offset()));
        let lh = layout.line_height;
        let y = caret.y + lh * (direction as f32 + 0.5);
        if y < Pixels::ZERO {
            return 0;
        }
        if y >= layout.total_height {
            return self.content.len();
        }
        self.from_shaped(layout.index_for_point(point(caret.x, y)))
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical_target(-1), cx);
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical_target(1), cx);
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical_target(-1), cx);
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical_target(1), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx)
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(line_range(&self.content, self.cursor_offset()).start, cx);
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(line_range(&self.content, self.cursor_offset()).end, cx);
    }
    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(line_range(&self.content, self.cursor_offset()).start, cx);
    }
    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(line_range(&self.content, self.cursor_offset()).end, cx);
    }
    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }
    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    // ---- editing actions ---------------------------------------------------------------

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.apply_edit(self.selected_range.clone(), "\n", EditKind::Other, true, cx);
        } else {
            cx.emit(TextFieldEvent::Submit);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Submit);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.apply_edit(
                self.selected_range.clone(),
                &text,
                EditKind::Other,
                true,
                cx,
            );
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.is_masked() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.is_masked() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.apply_edit(self.selected_range.clone(), "", EditKind::Other, true, cx);
        }
    }

    // ---- mouse -------------------------------------------------------------------------

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(layout)) = (self.last_bounds.as_ref(), self.layout.as_ref()) else {
            return 0;
        };
        let local = point(
            position.x - bounds.left() + self.scroll.x,
            position.y - bounds.top() + self.scroll.y,
        );
        self.from_shaped(layout.index_for_point(local))
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        let idx = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(idx, cx);
        } else {
            self.move_to(idx, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (mut scroll, max) = (self.scroll, self.max_scroll);
        if self.multiline {
            scroll.y = (scroll.y - delta.y).max(Pixels::ZERO).min(max.y);
        } else {
            scroll.x = (scroll.x - delta.x).max(Pixels::ZERO).min(max.x);
        }
        if scroll != self.scroll {
            self.scroll = scroll;
            cx.stop_propagation(); // consumed: don't also scroll the page behind
            cx.notify();
        }
    }

    // ---- text geometry -----------------------------------------------------------------

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf16, mut utf8) = (0, 0);
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        // Committing an IME composition is part of the undo step opened when it began.
        let record = self.marked_range.is_none();
        let kind = if new_text.is_empty() {
            EditKind::Delete
        } else {
            EditKind::Insert
        };
        self.apply_edit(range, new_text, kind, record, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = self.sanitize(new_text);
        let existing = char_count(&self.content) - char_count(&self.content[range.clone()]);
        let new_text = fit_to_limit(existing, &new_text, self.max_length).to_string();

        // one undo step per composition: record only when it starts
        if self.marked_range.is_none() {
            self.history
                .record(self.snapshot(), EditKind::Other, Instant::now());
        }
        self.content =
            (self.content[..range.start].to_owned() + &new_text + &self.content[range.end..])
                .into();
        self.marked_range = if new_text.is_empty() {
            None
        } else {
            Some(range.start..range.start + new_text.len())
        };
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|r| r.start + range.start..r.end + range.end)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        self.after_change(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (a, b) = (
            layout.position_for_index(self.to_shaped(range.start)),
            layout.position_for_index(self.to_shaped(range.end)),
        );
        let origin = bounds.origin - self.scroll;
        Some(Bounds::from_corners(
            point(origin.x + a.x, origin.y + a.y),
            point(origin.x + b.x, origin.y + b.y + window.line_height()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?.localize(&pt)?;
        Some(self.offset_to_utf16(self.index_for_mouse_position(pt)))
    }
}
